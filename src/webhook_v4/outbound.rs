//! Durable, customer-controlled HTTPS outbound webhook delivery for Operations V4 events.
use anyhow::{Context, Result, bail, ensure};
use hmac::{Hmac, Mac};
use reqwest::Url;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::Sha256;
use std::{
    fmt,
    net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr},
    time::Duration,
};

type HmacSha256 = Hmac<Sha256>;

const MAX_URL_LEN: usize = 1500;
const MAX_RESPONSE_BYTES: usize = 4096;
const MIN_SECRET_LEN: usize = 16;
const MAX_SECRET_LEN: usize = 512;

#[derive(Clone)]
pub(crate) struct OutboundSecret(Vec<u8>);

impl fmt::Debug for OutboundSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OutboundSecret([redacted])")
    }
}

impl OutboundSecret {
    pub(crate) fn load(env_name: &str) -> Result<Self> {
        let value = std::env::var(env_name).with_context(|| {
            format!("missing outbound webhook secret environment variable {env_name}")
        })?;
        Self::from_bytes(value.into_bytes())
    }

    pub(crate) fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        ensure!(
            (MIN_SECRET_LEN..=MAX_SECRET_LEN).contains(&bytes.len()),
            "outbound webhook secret must be between {MIN_SECRET_LEN} and {MAX_SECRET_LEN} bytes"
        );
        ensure!(
            !bytes.iter().any(|b| *b == b'\n' || *b == b'\r' || *b == 0),
            "outbound webhook secret contains invalid control characters"
        );
        Ok(Self(bytes))
    }

    pub(crate) fn sign(&self, timestamp: i64, body: &[u8]) -> String {
        let mut mac = HmacSha256::new_from_slice(&self.0).expect("HMAC accepts any key length");
        mac.update(timestamp.to_string().as_bytes());
        mac.update(b".");
        mac.update(body);
        format!("sha256={}", hex::encode(mac.finalize().into_bytes()))
    }
}

#[derive(Clone, Debug)]
pub(crate) struct OutboundJob {
    pub(crate) delivery_id: String,
    pub(crate) event_id: String,
    pub(crate) session_id: String,
    pub(crate) revision: u32,
    pub(crate) method: String,
    pub(crate) path: String,
    pub(crate) body_sha256: String,
    pub(crate) received_at: i64,
    pub(crate) verified_owner: Value,
    pub(crate) verified_user_email: Option<String>,
    pub(crate) raw_payload: Vec<u8>,
    pub(crate) target_url: String,
    pub(crate) attempts: u32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OutboundOutcome {
    Delivered { status: u16 },
    Retryable { status: Option<u16>, error: String },
    Permanent { status: Option<u16>, error: String },
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub(crate) struct OutboundCounts {
    pub(crate) pending: i64,
    pub(crate) in_flight: i64,
    pub(crate) delivered: i64,
    pub(crate) failed: i64,
    pub(crate) cancelled: i64,
}

pub(crate) fn backoff_seconds(attempts: u32) -> i64 {
    let shift = attempts.saturating_sub(1).min(8);
    (2i64 << shift).min(300)
}

pub(crate) fn is_public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_public_ipv4(v4),
        IpAddr::V6(v6) => is_public_ipv6(v6),
    }
}

fn is_public_ipv4(ip: Ipv4Addr) -> bool {
    let o = ip.octets();
    let cgnat = o[0] == 100 && (o[1] & 0b1100_0000) == 64;
    let this_net = o[0] == 0;
    let ietf_proto = o[0] == 192 && o[1] == 0 && o[2] == 0;
    let benchmark = o[0] == 198 && (o[1] == 18 || o[1] == 19);
    let reserved = o[0] >= 240;
    !(ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || ip.is_unspecified()
        || cgnat
        || this_net
        || ietf_proto
        || benchmark
        || reserved)
}

fn is_public_ipv6(ip: Ipv6Addr) -> bool {
    if let Some(v4) = ip.to_ipv4_mapped() {
        return is_public_ipv4(v4);
    }
    let s = ip.segments();
    let ula = (s[0] & 0xfe00) == 0xfc00;
    let link_local = (s[0] & 0xffc0) == 0xfe80;
    let documentation = s[0] == 0x2001 && s[1] == 0x0db8;
    let discard = s[0] == 0x0100 && s[1] == 0 && s[2] == 0 && s[3] == 0;
    !(ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ula
        || link_local
        || documentation
        || discard)
}

pub(crate) fn validate_target_url(raw: &str) -> Result<Url> {
    ensure!(
        !raw.is_empty()
            && raw.len() <= MAX_URL_LEN
            && !raw
                .bytes()
                .any(|b| b.is_ascii_control() || b.is_ascii_whitespace()),
        "outbound_webhook.url must be a valid HTTPS URL"
    );
    let url = Url::parse(raw).context("outbound_webhook.url is not a valid URL")?;
    ensure!(
        url.scheme() == "https",
        "outbound_webhook.url must use https"
    );
    ensure!(
        url.username().is_empty() && url.password().is_none(),
        "outbound_webhook.url must not contain credentials"
    );
    ensure!(
        url.fragment().is_none(),
        "outbound_webhook.url must not contain a fragment"
    );
    let host = url
        .host_str()
        .context("outbound_webhook.url must include a host")?;
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    ensure!(
        !lower.is_empty()
            && lower != "localhost"
            && !lower.ends_with(".localhost")
            && !lower.ends_with(".local")
            && !lower.ends_with(".internal")
            && !lower.ends_with(".home.arpa"),
        "outbound_webhook.url must not target local or internal hosts"
    );
    if let Ok(ip) = lower
        .trim_matches(|c| c == '[' || c == ']')
        .parse::<IpAddr>()
    {
        ensure!(
            is_public_ip(ip),
            "outbound_webhook.url must not target private, loopback, or link-local IP addresses"
        );
    }
    Ok(url)
}

pub(crate) fn build_envelope(job: &OutboundJob) -> Result<Vec<u8>> {
    let payload: Value = serde_json::from_slice(&job.raw_payload)
        .context("retained V4 payload is not valid JSON")?;
    // A previous receiver may already have queued the exact legacy event.
    // Never sign a redacted substitute under the original delivery identity.
    anyhow::ensure!(
        !job.path.ends_with("/extensions/business.sales")
            && payload.pointer("/extensions/business.sales").is_none(),
        "retired V4 extension cannot be forwarded"
    );
    serde_json::to_vec(&json!({
        "schema_version": 1,
        "delivery_id": job.delivery_id,
        "event_id": job.event_id,
        "session_id": job.session_id,
        "revision": job.revision,
        "method": job.method,
        "path": job.path,
        "body_sha256": job.body_sha256,
        "received_at": job.received_at,
        "verified_owner": job.verified_owner,
        "verified_user_email": job.verified_user_email,
        "payload": payload,
    }))
    .context("cannot serialize outbound webhook envelope")
}

async fn resolve_public_target(url: &Url) -> Result<(String, SocketAddr)> {
    let host = url
        .host_str()
        .context("missing outbound target host")?
        .to_owned();
    let port = url
        .port_or_known_default()
        .context("missing outbound port")?;
    let addrs: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), port))
        .await
        .context("outbound DNS resolution failed")?
        .collect();
    ensure!(!addrs.is_empty(), "outbound DNS returned no addresses");
    for addr in &addrs {
        if !is_public_ip(addr.ip()) {
            bail!("outbound target resolved to non-public address");
        }
    }
    Ok((host, addrs[0]))
}

pub(crate) async fn deliver(
    job: &OutboundJob,
    secret: &OutboundSecret,
    timeout_seconds: u64,
    now: i64,
) -> OutboundOutcome {
    let url = match validate_target_url(&job.target_url) {
        Ok(url) => url,
        Err(_) => {
            return OutboundOutcome::Permanent {
                status: None,
                error: "invalid_target_url".into(),
            };
        }
    };
    let (host, pinned) = match resolve_public_target(&url).await {
        Ok(resolved) => resolved,
        Err(_) => {
            return OutboundOutcome::Retryable {
                status: None,
                error: "dns_or_ssrf_blocked".into(),
            };
        }
    };
    let client = match reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .timeout(Duration::from_secs(timeout_seconds))
        .resolve(&host, pinned)
        .build()
    {
        Ok(client) => client,
        Err(_) => {
            return OutboundOutcome::Retryable {
                status: None,
                error: "client_unavailable".into(),
            };
        }
    };
    send_signed(&client, &url, job, secret, now).await
}

pub(crate) async fn send_signed(
    client: &reqwest::Client,
    url: &Url,
    job: &OutboundJob,
    secret: &OutboundSecret,
    now: i64,
) -> OutboundOutcome {
    let body = match build_envelope(job) {
        Ok(body) => body,
        Err(_) => {
            return OutboundOutcome::Permanent {
                status: None,
                error: "envelope_serialization_failed".into(),
            };
        }
    };
    let signature = secret.sign(now, &body);
    let response = match client
        .post(url.clone())
        .header("content-type", "application/json")
        .header("user-agent", "aurora-webhook/0.4")
        .header("x-aurora-delivery-id", &job.delivery_id)
        .header("x-aurora-event-id", &job.event_id)
        .header("x-aurora-session-id", &job.session_id)
        .header("x-aurora-revision", job.revision.to_string())
        .header("x-aurora-attempt", job.attempts.to_string())
        .header("x-aurora-timestamp", now.to_string())
        .header("x-aurora-signature", signature)
        .body(body)
        .send()
        .await
    {
        Ok(response) => response,
        Err(error) => {
            let code = if error.is_timeout() {
                "timeout"
            } else {
                "transport_error"
            };
            return OutboundOutcome::Retryable {
                status: None,
                error: code.into(),
            };
        }
    };
    let status = response.status().as_u16();
    // Bound response body consumption so a misbehaving target cannot exhaust memory.
    let mut consumed = 0usize;
    let mut response = response;
    while let Ok(Some(chunk)) = response.chunk().await {
        consumed = consumed.saturating_add(chunk.len());
        if consumed >= MAX_RESPONSE_BYTES {
            break;
        }
    }
    match status {
        200..=299 => OutboundOutcome::Delivered { status },
        300..=399 => OutboundOutcome::Permanent {
            status: Some(status),
            error: "redirect_refused".into(),
        },
        408 | 429 | 500..=599 => OutboundOutcome::Retryable {
            status: Some(status),
            error: format!("http_{status}"),
        },
        _ => OutboundOutcome::Permanent {
            status: Some(status),
            error: format!("http_{status}"),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{Router, body::Bytes, extract::State, http::HeaderMap, routing::post};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use tokio::sync::Mutex;

    #[test]
    fn validates_https_and_rejects_ssrf_targets() {
        assert!(validate_target_url("https://n8n.example.com/webhook/aurora").is_ok());
        assert!(validate_target_url("http://n8n.example.com/webhook/aurora").is_err());
        assert!(validate_target_url("https://localhost/webhook").is_err());
        assert!(validate_target_url("https://127.0.0.1/webhook").is_err());
        assert!(validate_target_url("https://169.254.169.254/latest/meta-data").is_err());
        assert!(validate_target_url("https://10.0.0.5/webhook").is_err());
        assert!(validate_target_url("https://192.168.1.2/webhook").is_err());
        assert!(validate_target_url("https://[::1]/webhook").is_err());
        assert!(validate_target_url("https://user:pass@n8n.example.com/webhook").is_err());
        assert!(validate_target_url("https://n8n.example.com/webhook#frag").is_err());
        assert!(validate_target_url("https://service.internal/webhook").is_err());

        assert!(is_public_ip("93.184.216.34".parse().unwrap()));
        assert!(!is_public_ip("100.64.0.1".parse().unwrap()));
        assert!(!is_public_ip("169.254.169.254".parse().unwrap()));
        assert!(!is_public_ip("::ffff:127.0.0.1".parse().unwrap()));
        assert!(!is_public_ip("fe80::1".parse().unwrap()));
        assert!(!is_public_ip("fc00::1".parse().unwrap()));
    }

    #[test]
    fn secret_validation_and_hmac_signing() {
        assert!(OutboundSecret::from_bytes(b"short".to_vec()).is_err());
        assert!(OutboundSecret::from_bytes(b"valid-secret-with\nnewline".to_vec()).is_err());
        let secret =
            OutboundSecret::from_bytes(b"customer-n8n-webhook-secret-1234".to_vec()).unwrap();
        assert_eq!(format!("{secret:?}"), "OutboundSecret([redacted])");
        let sig = secret.sign(1700000000, br#"{"hello":"world"}"#);
        assert!(sig.starts_with("sha256="));
        assert_eq!(sig.len(), 7 + 64);
        assert_eq!(sig, secret.sign(1700000000, br#"{"hello":"world"}"#));
        assert_ne!(sig, secret.sign(1700000001, br#"{"hello":"world"}"#));
    }

    #[tokio::test]
    async fn signed_envelope_delivery_and_redirect_and_retry_classification() {
        const TEST_KEY: &[u8] = &[b'a'; 32];
        let secret = OutboundSecret::from_bytes(TEST_KEY.to_vec()).unwrap();
        let captured: Arc<Mutex<Vec<(HeaderMap, Bytes)>>> = Arc::new(Mutex::new(Vec::new()));
        let attempts = Arc::new(AtomicUsize::new(0));
        let app = Router::new()
            .route(
                "/ok",
                post({
                    let captured = captured.clone();
                    move |headers: HeaderMap, body: Bytes| async move {
                        let mut mac = HmacSha256::new_from_slice(TEST_KEY).unwrap();
                        mac.update(headers["x-aurora-timestamp"].as_bytes());
                        mac.update(b".");
                        mac.update(&body);
                        let signature = headers["x-aurora-signature"].to_str().unwrap();
                        let tag = hex::decode(signature.strip_prefix("sha256=").unwrap()).unwrap();
                        if mac.verify_slice(&tag).is_err() {
                            return axum::http::StatusCode::UNAUTHORIZED;
                        }
                        captured.lock().await.push((headers, body));
                        axum::http::StatusCode::OK
                    }
                }),
            )
            .route(
                "/timeout",
                post(|| async { std::future::pending::<axum::http::StatusCode>().await }),
            )
            .route(
                "/empty",
                post(|| async { axum::http::StatusCode::NO_CONTENT }),
            )
            .route(
                "/flaky",
                post(|State(counter): State<Arc<AtomicUsize>>| async move {
                    if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                        axum::http::StatusCode::BAD_GATEWAY
                    } else {
                        axum::http::StatusCode::ACCEPTED
                    }
                })
                .with_state(attempts.clone()),
            )
            .route(
                "/redirect",
                post(|| async {
                    (
                        axum::http::StatusCode::FOUND,
                        [("location", "https://example.com/")],
                    )
                }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            axum::serve(listener, app).await.unwrap();
        });
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .timeout(Duration::from_secs(5))
            .build()
            .unwrap();
        let job = OutboundJob {
            delivery_id: "50000000-0000-4000-8000-000000000001".into(),
            event_id: "40000000-0000-4000-8000-000000000001".into(),
            session_id: "30000000-0000-4000-8000-000000000001".into(),
            revision: 1,
            method: "POST".into(),
            path: "/v4/sessions".into(),
            body_sha256: "a".repeat(64),
            received_at: 1700000000,
            verified_owner: json!({
                "auth_mode": "operations",
                "receiver_id": "271e24ffd195adf9817ecc1f42f15615",
                "org_id": "10000000-0000-4000-8000-000000000001",
                "user_id": "20000000-0000-4000-8000-000000000001",
            }),
            verified_user_email: Some("alice@company.example".into()),
            raw_payload: br#"{"version":4,"duration_seconds":12}"#.to_vec(),
            target_url: format!("http://{addr}/ok"),
            attempts: 1,
        };

        let ok = send_signed(
            &client,
            &Url::parse(&format!("http://{addr}/ok")).unwrap(),
            &job,
            &secret,
            1700000010,
        )
        .await;
        assert_eq!(ok, OutboundOutcome::Delivered { status: 200 });
        let received = captured.lock().await;
        assert_eq!(received.len(), 1);
        let (headers, body) = &received[0];
        assert_eq!(
            headers.get("x-aurora-signature").unwrap().to_str().unwrap(),
            secret.sign(1700000010, body)
        );
        assert_eq!(
            headers
                .get("x-aurora-delivery-id")
                .unwrap()
                .to_str()
                .unwrap(),
            job.delivery_id
        );
        let parsed: Value = serde_json::from_slice(body).unwrap();
        assert_eq!(parsed["verified_user_email"], "alice@company.example");
        assert_eq!(
            parsed["verified_owner"]["user_id"],
            "20000000-0000-4000-8000-000000000001"
        );
        assert_eq!(parsed["payload"]["duration_seconds"], 12);

        drop(received);
        let bounded = reqwest::Client::builder()
            .no_proxy()
            .timeout(Duration::from_millis(100))
            .build()
            .unwrap();
        let stalled = Url::parse(&format!("http://{addr}/timeout")).unwrap();
        assert_eq!(
            send_signed(&bounded, &stalled, &job, &secret, 1700000011).await,
            OutboundOutcome::Retryable {
                status: None,
                error: "timeout".into(),
            }
        );
        let empty = Url::parse(&format!("http://{addr}/empty")).unwrap();
        assert_eq!(
            send_signed(&client, &empty, &job, &secret, 1700000012).await,
            OutboundOutcome::Delivered { status: 204 }
        );

        let flaky1 = send_signed(
            &client,
            &Url::parse(&format!("http://{addr}/flaky")).unwrap(),
            &job,
            &secret,
            1700000011,
        )
        .await;
        assert!(matches!(
            flaky1,
            OutboundOutcome::Retryable {
                status: Some(502),
                ..
            }
        ));
        let flaky2 = send_signed(
            &client,
            &Url::parse(&format!("http://{addr}/flaky")).unwrap(),
            &job,
            &secret,
            1700000012,
        )
        .await;
        assert_eq!(flaky2, OutboundOutcome::Delivered { status: 202 });

        let redir = send_signed(
            &client,
            &Url::parse(&format!("http://{addr}/redirect")).unwrap(),
            &job,
            &secret,
            1700000013,
        )
        .await;
        assert_eq!(
            redir,
            OutboundOutcome::Permanent {
                status: Some(302),
                error: "redirect_refused".into()
            }
        );

        let wrong_key = OutboundSecret::from_bytes(vec![b'b'; 32]).unwrap();
        let unauth = send_signed(
            &client,
            &Url::parse(&job.target_url).unwrap(),
            &job,
            &wrong_key,
            1700000014,
        )
        .await;
        assert_eq!(
            unauth,
            OutboundOutcome::Permanent {
                status: Some(401),
                error: "http_401".into()
            }
        );

        assert_eq!(captured.lock().await.len(), 1);
        let mut legacy = job;
        legacy.raw_payload = br#"{"extensions":{"business.sales":{"completed":true}}}"#.to_vec();
        assert!(build_envelope(&legacy).is_err());
        legacy.path.push_str("/extensions/business.sales");
        legacy.raw_payload = br#"{"completed":false}"#.to_vec();
        assert!(build_envelope(&legacy).is_err());
        server.abort();
    }
}
