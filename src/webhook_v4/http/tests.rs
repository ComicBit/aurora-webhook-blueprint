use super::*;
use crate::{
    config::Config,
    enterprise_auth::{EnterpriseConfig, TrustProfile},
    store::{Mode, Store},
    webhook_v4::{AuthMode, Features, Settings},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use hmac::{Hmac, Mac};
use ring::signature::{Ed25519KeyPair, KeyPair};
use serde_json::{Value, json};
use tower::ServiceExt;

const AT: i64 = 1_800_000_000;
const SESSION: &str = "12345678-1234-4234-8234-123456789abc";
const EVENT: &str = "22345678-1234-4234-8234-123456789abc";
struct Fixture {
    router: Router,
    background: Background,
    _owner: Store,
    _temp: tempfile::TempDir,
    runtime: Runtime,
    key: Ed25519KeyPair,
}
impl Fixture {
    fn new(mode: AuthMode) -> Self {
        Self::configured(mode, |_| {})
    }
    fn configured(mode: AuthMode, configure: impl FnOnce(&mut Config)) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[71; 32]).unwrap();
        let features = Features {
            transcript: true,
            title: true,
            summary: true,
            action_items: true,
            ..Features::default()
        };
        let mut config = Config {
            data_dir: temp.path().canonicalize().unwrap().join("data"),
            min_free_bytes: 0,
            webhook_v4: Some(Settings {
                auth_mode: mode,
                features,
                consumer_destinations: false,
                retention_seconds: None,
                upload_ttl_seconds: 300,
                max_artifact_bytes: 1 << 22,
                outbound_webhook: None,
            }),
            ..Config::default()
        };
        if mode == AuthMode::Operations {
            config.enterprise_local_v1 = Some(EnterpriseConfig {
                org_id: "test-org".into(),
                receiver_id: "test-receiver".into(),
                max_artifact_bytes: 1 << 22,
                max_storage_bytes: 1 << 24,
                max_records: 20,
                max_concurrent_requests: 2,
                upload_ttl_seconds: 300,
                retention_seconds: 300,
                metadata_retention_seconds: 300,
                public_keys: [("fixture".into(), URL_SAFE_NO_PAD.encode(key.public_key()))].into(),
            });
        }
        configure(&mut config);
        let owner = Store::open(&config, Mode::Apply).unwrap();
        let store = V4Store::open(&config).unwrap();
        let runtime = store.runtime().unwrap().clone();
        let secrets = (mode == AuthMode::Consumer).then(|| {
            Arc::new(Secrets::v4_test_credentials(
                [91; 32],
                Some("independent-bearer"),
            ))
        });
        let (router, background) = start(store, secrets, Clock::fixed(AT)).unwrap();
        Self {
            router,
            background,
            _owner: owner,
            _temp: temp,
            runtime,
            key,
        }
    }
    fn claims(&self, method: &str, path: &str, body: &[u8]) -> Value {
        let (_, iss, aud) = TrustProfile::Local.tuple();
        let mut value = json!({"v":2,"contract_version":4,"iss":iss,"aud":aud,"org_id":"test-org","receiver_id":"test-receiver","method":method,"path":path,"body_sha256":hex::encode(Sha256::digest(body)),"scopes":["check"],"jti":"32345678-1234-4234-8234-123456789abc","iat":AT,"nbf":AT,"exp":AT+200});
        if path != "/v4/check" {
            let object = value.as_object_mut().unwrap();
            object.insert("scopes".into(), json!(["manifest"]));
            object.insert(
                "user_id".into(),
                json!("42345678-1234-4234-8234-123456789abc"),
            );
            object.insert("user_email".into(), json!("employee@example.test"));
            object.insert("session_id".into(), json!(SESSION));
            object.insert("event_id".into(), json!(EVENT));
            object.insert(
                "features".into(),
                serde_json::to_value(self.runtime.settings().features).unwrap(),
            );
            object.insert("binding_sha256".into(), json!(self.runtime.binding_sha256));
        }
        value
    }
    fn operations(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        claims: &Value,
    ) -> HttpRequest<Body> {
        self.operations_raw(method, path, body, &serde_json::to_vec(claims).unwrap())
    }
    fn operations_raw(
        &self,
        method: &str,
        path: &str,
        body: &[u8],
        claims: &[u8],
    ) -> HttpRequest<Body> {
        let header = URL_SAFE_NO_PAD
            .encode(br#"{"alg":"EdDSA","typ":"aurora-upload-local+jwt","kid":"fixture"}"#);
        let payload = URL_SAFE_NO_PAD.encode(claims);
        let signed = format!("{header}.{payload}");
        let token = format!(
            "{signed}.{}",
            URL_SAFE_NO_PAD.encode(self.key.sign(signed.as_bytes()))
        );
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header("authorization", format!("Bearer {token}"));
        if !body.is_empty() {
            request = request.header("content-type", "application/json");
        }
        request.body(Body::from(body.to_vec())).unwrap()
    }
    fn consumer(&self, method: &str, path: &str, body: &[u8]) -> HttpRequest<Body> {
        let preimage = format!(
            "aurora-webhook-v4\n{method}\n{path}\n{}\n{EVENT}\n{AT}",
            hex::encode(Sha256::digest(body))
        );
        let mut mac = Hmac::<Sha256>::new_from_slice(&[91; 32]).unwrap();
        mac.update(preimage.as_bytes());
        let mut request = HttpRequest::builder()
            .method(method)
            .uri(path)
            .header("authorization", "Bearer independent-bearer")
            .header("webhook-id", EVENT)
            .header("webhook-timestamp", AT.to_string())
            .header(
                "webhook-signature",
                format!("v4,{}", STANDARD.encode(mac.finalize().into_bytes())),
            );
        if !body.is_empty() {
            request = request.header("content-type", "application/json");
        }
        request.body(Body::from(body.to_vec())).unwrap()
    }
    async fn send(&self, request: HttpRequest<Body>) -> (StatusCode, Value) {
        let response = self.router.clone().oneshot(request).await.unwrap();
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(
            response.headers()[header::X_CONTENT_TYPE_OPTIONS],
            "nosniff"
        );
        let status = response.status();
        let body = to_bytes(response.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&body).unwrap())
    }
}
fn initial() -> Vec<u8> {
    serde_json::to_vec(&json!({"version":4,"session_id":SESSION,"event_id":EVENT,"revision":1,"duration_seconds":0,"notes":{"title":"original"}})).unwrap()
}

#[tokio::test]
async fn consumer_bound_requests_and_durable_retry() {
    let f = Fixture::new(AuthMode::Consumer);
    let body = initial();
    let (status, receipt) = f.send(f.consumer("POST", "/v4/sessions", &body)).await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, retry) = f.send(f.consumer("POST", "/v4/sessions", &body)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt, retry);
    let mut tampered = f.consumer("POST", "/v4/sessions", &body);
    *tampered.body_mut() = Body::from(
        String::from_utf8(body.clone())
            .unwrap()
            .replace("original", "changed"),
    );
    assert_eq!(f.send(tampered).await.0, StatusCode::UNAUTHORIZED);
    let mut wrong_bearer = f.consumer("POST", "/v4/check", b"");
    wrong_bearer.headers_mut().remove("authorization");
    assert_eq!(f.send(wrong_bearer).await.0, StatusCode::UNAUTHORIZED);
    let mut wrong_path = f.consumer("POST", "/v4/check", b"");
    *wrong_path.uri_mut() = format!("/v4/sessions/{SESSION}/audio/complete")
        .parse()
        .unwrap();
    assert_eq!(f.send(wrong_path).await.0, StatusCode::UNAUTHORIZED);
    let mut legacy = f.consumer("POST", "/v4/check", b"");
    let signature = legacy.headers()["webhook-signature"]
        .to_str()
        .unwrap()
        .replace("v4,", "v1,");
    legacy
        .headers_mut()
        .insert("webhook-signature", signature.parse().unwrap());
    assert_eq!(f.send(legacy).await.0, StatusCode::UNAUTHORIZED);
    let check = f.claims("POST", "/v4/check", b"");
    assert_eq!(
        f.send(f.operations("POST", "/v4/check", b"", &check))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn operations_strict_binding_permissions_and_check_separation() {
    let f = Fixture::new(AuthMode::Operations);
    let body = initial();
    let claims = f.claims("POST", "/v4/sessions", &body);
    for (field, value) in [
        ("v", json!(1)),
        ("contract_version", json!(3)),
        ("binding_sha256", json!("0".repeat(64))),
        ("session_id", json!(EVENT)),
        ("event_id", json!(SESSION)),
        ("iss", json!("https://wrong.test")),
        ("scopes", json!(["manifest", "manifest"])),
        ("extra", json!(true)),
        ("exp", json!(AT + 301)),
        ("method", json!("PUT")),
        ("path", json!("/v4/check")),
    ] {
        let mut invalid = claims.clone();
        invalid[field] = value;
        assert_eq!(
            f.send(f.operations("POST", "/v4/sessions", &body, &invalid))
                .await
                .0,
            StatusCode::UNAUTHORIZED,
            "{field}"
        );
    }
    let mut missing = claims.clone();
    missing["features"]
        .as_object_mut()
        .unwrap()
        .remove("notes.title");
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &missing))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut unknown = claims.clone();
    unknown["features"]["unknown"] = json!(true);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &unknown))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut positional = claims.clone();
    positional["features"] = json!([true, false, true, true, true, false]);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &positional))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut null = claims.clone();
    null["features"] = Value::Null;
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &null))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut stale = claims.clone();
    stale["iat"] = json!(AT - 301);
    stale["nbf"] = json!(AT - 301);
    stale["exp"] = json!(AT - 1);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &stale))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut mismatch = claims.clone();
    mismatch["body_sha256"] = json!("0".repeat(64));
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &mismatch))
            .await
            .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let encoded = serde_json::to_string(&claims).unwrap();
    for duplicate in [
        encoded.replacen("\"v\":2", "\"v\":2,\"v\":2", 1),
        encoded.replacen(
            "\"notes.title\":true",
            "\"notes.title\":true,\"notes.title\":true",
            1,
        ),
    ] {
        assert_eq!(
            f.send(f.operations_raw("POST", "/v4/sessions", &body, duplicate.as_bytes()))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    let mut forbidden = claims.clone();
    forbidden["features"]["notes.title"] = json!(false);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &forbidden))
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        f.send(f.consumer("POST", "/v4/check", b"")).await.0,
        StatusCode::UNAUTHORIZED
    );
    let rows_before = table_rows(&f.runtime.config);
    let check = f.claims("POST", "/v4/check", b"");
    for _ in 0..2 {
        let (status, ready) = f.send(f.operations("POST", "/v4/check", b"", &check)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(ready["binding_sha256"], f.runtime.binding_sha256);
        assert_eq!(ready["attribution_version"], 1);
        assert!(ready.get("user_email").is_none());
    }
    let mut invalid_check = check.clone();
    invalid_check["user_id"] = json!(SESSION);
    assert_eq!(
        f.send(f.operations("POST", "/v4/check", b"", &invalid_check))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut invalid_check = check.clone();
    invalid_check["user_email"] = json!("employee@example.test");
    assert_eq!(
        f.send(f.operations("POST", "/v4/check", b"", &invalid_check))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut bad_hash = check.clone();
    bad_hash["body_sha256"] = json!("0".repeat(64));
    assert_eq!(
        f.send(f.operations("POST", "/v4/check", b"", &bad_hash))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        f.send(f.operations("POST", "/v4/check", b"", &claims))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        table_rows(&f.runtime.config),
        rows_before,
        "CHECK must not create sessions, receipts, replay entries or reservations"
    );
    // The check JTI was not reserved: DATA with that same JTI must still create.
    let (status, receipt) = f
        .send(f.operations("POST", "/v4/sessions", &body, &claims))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let (status, retry) = f
        .send(f.operations("POST", "/v4/sessions", &body, &claims))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(receipt, retry);
    let mut changed = claims.clone();
    changed["features"]["notes.summary"] = json!(false);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &changed))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let update_event = "52345678-1234-4234-8234-123456789abc";
    let path = format!("/v4/sessions/{SESSION}/notes");
    let update = serde_json::to_vec(
        &json!({"event_id":update_event,"revision":2,"title":null,"summary":"new summary"}),
    )
    .unwrap();
    let mut update_claims = f.claims("PATCH", &path, &update);
    update_claims["event_id"] = json!(update_event);
    update_claims["jti"] = json!("62345678-1234-4234-8234-123456789abc");
    let (status, updated) = f
        .send(f.operations("PATCH", &path, &update, &update_claims))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(updated["revision"], 2);
    let (status, old_retry) = f
        .send(f.operations("POST", "/v4/sessions", &body, &claims))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(old_retry, receipt);
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

fn table_rows(config: &Config) -> std::collections::BTreeMap<String, i64> {
    let db = rusqlite::Connection::open_with_flags(
        config.data_dir.join("inbox.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let names = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    names
        .into_iter()
        .map(|name| {
            let count = db
                .query_row(
                    &format!("SELECT count(*) FROM \"{}\"", name.replace('\"', "\"\"")),
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            (name, count)
        })
        .collect()
}

#[tokio::test]
async fn bounded_router_rejects_transport_aliases_and_extraneous_bodies() {
    let f = Fixture::new(AuthMode::Consumer);
    assert_eq!(
        f.send(f.consumer("POST", "/v4/check", b"")).await.0,
        StatusCode::OK
    );
    for path in [
        "/v4/check?extra=1",
        "/v4/check/",
        "/v4/%63heck",
        "/v4//check",
    ] {
        let mut request = f.consumer("POST", "/v4/check", b"");
        *request.uri_mut() = path.parse().unwrap();
        assert_eq!(f.send(request).await.0, StatusCode::BAD_REQUEST, "{path}");
    }
    let mut encoded = f.consumer("POST", "/v4/check", b"");
    encoded
        .headers_mut()
        .insert(header::CONTENT_ENCODING, "identity".parse().unwrap());
    assert_eq!(f.send(encoded).await.0, StatusCode::UNSUPPORTED_MEDIA_TYPE);
    let mut duplicate = f.consumer("POST", "/v4/check", b"");
    duplicate
        .headers_mut()
        .append("webhook-id", EVENT.parse().unwrap());
    assert_eq!(f.send(duplicate).await.0, StatusCode::BAD_REQUEST);
    let mut extra = f.consumer("POST", "/v4/check", b"");
    *extra.body_mut() = Body::from("extra");
    assert_eq!(f.send(extra).await.0, StatusCode::BAD_REQUEST);
    let body = initial();
    let mut wrong_media = f.consumer("POST", "/v4/sessions", &body);
    wrong_media
        .headers_mut()
        .insert(header::CONTENT_TYPE, "text/plain".parse().unwrap());
    assert_eq!(
        f.send(wrong_media).await.0,
        StatusCode::UNSUPPORTED_MEDIA_TYPE
    );
    let oversized = vec![b' '; (1 << 20) + 1];
    assert_eq!(
        f.send(f.consumer("POST", "/v4/sessions", &oversized))
            .await
            .0,
        StatusCode::PAYLOAD_TOO_LARGE
    );
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn offline_approved_settings_change_invalidates_old_data_binding() {
    let old = Fixture::new(AuthMode::Operations);
    let body = initial();
    let old_claims = old.claims("POST", "/v4/sessions", &body);
    let old_binding = old.runtime.binding_sha256.clone();
    let mut config = old.runtime.config.clone();
    let Fixture {
        router,
        background,
        _owner: owner,
        _temp: temp,
        key,
        ..
    } = old;
    drop(router);
    background.shutdown().await.unwrap();
    drop(owner);
    config.webhook_v4.as_mut().unwrap().upload_ttl_seconds += 1;
    let owner = Store::open(&config, Mode::Apply).unwrap();
    let store = V4Store::open(&config).unwrap();
    let runtime = store.runtime().unwrap().clone();
    assert_ne!(runtime.binding_sha256, old_binding);
    let (router, background) = start(store, None, Clock::fixed(AT)).unwrap();
    let current = Fixture {
        router,
        background,
        _owner: owner,
        _temp: temp,
        runtime,
        key,
    };
    let before = table_rows(&config);
    assert_eq!(
        current
            .send(current.operations("POST", "/v4/sessions", &body, &old_claims))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(table_rows(&config), before);
    let fresh = current.claims("POST", "/v4/sessions", &body);
    assert_eq!(
        current
            .send(current.operations("POST", "/v4/sessions", &body, &fresh))
            .await
            .0,
        StatusCode::CREATED
    );
    drop(current.router);
    current.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn explicit_empty_initial_disclosures_require_signed_permission() {
    let f = Fixture::new(AuthMode::Operations);
    let before = table_rows(&f.runtime.config);
    for (field, value, permission) in [
        ("notes", json!({"action_items":[]}), "notes.action_items"),
        ("speakers", json!({}), "recording.transcript"),
        ("languages", json!([]), "recording.transcript"),
        ("speaker_count", json!(0), "recording.transcript"),
    ] {
        let mut initial = json!({"version":4,"session_id":SESSION,"event_id":EVENT,"revision":1,"duration_seconds":0});
        initial[field] = value;
        let body = serde_json::to_vec(&initial).unwrap();
        let mut claims = f.claims("POST", "/v4/sessions", &body);
        claims["features"][permission] = json!(false);
        assert_eq!(
            f.send(f.operations("POST", "/v4/sessions", &body, &claims))
                .await
                .0,
            StatusCode::FORBIDDEN,
            "explicit {field}"
        );
    }
    assert_eq!(table_rows(&f.runtime.config), before);
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn authenticated_audio_routes_resume_without_consuming_or_blocking_metadata_revisions() {
    let mut f = Fixture::new(AuthMode::Operations);
    let mut config = f.runtime.config.clone();
    config.webhook_v4.as_mut().unwrap().features.audio = true;
    config.webhook_v4.as_mut().unwrap().features.sales = true;
    drop(f.router);
    f.background.shutdown().await.unwrap();
    drop(f._owner);
    let owner = Store::open(&config, Mode::Apply).unwrap();
    let store = V4Store::open(&config).unwrap();
    f.runtime = store.runtime().unwrap().clone();
    (f.router, f.background) = start(store, None, Clock::fixed(AT)).unwrap();
    f._owner = owner;
    {
        let sequence = std::cell::Cell::new(1u64);
        let request = |method: &str,
                       path: &str,
                       body: &[u8],
                       event: &str,
                       audio: bool,
                       range: Option<&str>| {
            let mut claims = f.claims(method, path, body);
            claims["features"].as_object_mut().unwrap().remove("business.sales");
            claims["event_id"] = json!(event);
            claims["scopes"] = if audio {
                json!(["audio"])
            } else {
                json!(["manifest"])
            };
            let n = sequence.get();
            sequence.set(n + 1);
            claims["jti"] = json!(format!("82345678-1234-4234-8234-{n:012}"));
            let mut req = f.operations(method, path, body, &claims);
            if let Some(range) = range {
                req.headers_mut().insert(
                    header::CONTENT_TYPE,
                    "application/octet-stream".parse().unwrap(),
                );
                req.headers_mut()
                    .insert("content-range", range.parse().unwrap());
                req.headers_mut().insert(
                    "x-aurora-chunk-sha256",
                    hex::encode(Sha256::digest(body)).parse().unwrap(),
                );
            }
            req
        };
        let artifact = "72345678-1234-4234-8234-123456789abc";
        let wrong_artifact = "92345678-1234-4234-8234-123456789abc";
        let audio_path = format!("/v4/sessions/{SESSION}/audio");
        let chunk_path = format!("{audio_path}/chunks/0");
        let complete_path = format!("{audio_path}/complete");
        let descriptor=serde_json::to_vec(&json!({"artifact_id":artifact,"length":3,"sha256":hex::encode(Sha256::digest(b"\x00\xff\x80")),"media_type":"audio/wav"})).unwrap();
        let (status, init) = f
            .send(request(
                "POST",
                &audio_path,
                &descriptor,
                artifact,
                true,
                None,
            ))
            .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(init["received_bytes"], 0);
        assert_eq!(
            f.send(request("GET", &audio_path, b"", wrong_artifact, true, None))
                .await
                .0,
            StatusCode::CONFLICT
        );
        // Drain a signed prior-profile create, then continue with current grants.
        let mut legacy: Value = serde_json::from_slice(&initial()).unwrap();
        legacy["extensions"] = json!({"business.sales":{"completed":false}});
        let raw = serde_json::to_vec(&legacy).unwrap();
        let mut proof = f.claims("POST", "/v4/sessions", &raw);
        proof["scopes"] = json!(["manifest", "outcome"]);
        let send_legacy = |proof: &Value| f.operations("POST", "/v4/sessions", &raw, proof);
        let (status, receipt) = f.send(send_legacy(&proof)).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(receipt["body_sha256"], hex::encode(Sha256::digest(&raw)));
        assert!(receipt.get("extensions").is_none());
        proof["jti"] = json!("12345678-1234-4234-8234-123456789abc");
        let (status, duplicate) = f.send(send_legacy(&proof)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(receipt, duplicate);
        let patch_event = "b2345678-1234-4234-8234-123456789abc";
        let patch_path = format!("/v4/sessions/{SESSION}/extensions/business.sales");
        let patch = serde_json::to_vec(&json!({
            "event_id": patch_event, "revision": 2, "completed": true
        }))
        .unwrap();
        let mut grant = f.claims("PATCH", &patch_path, &patch);
        grant["event_id"] = json!(patch_event);
        let send_patch = |grant: &Value| f.operations("PATCH", &patch_path, &patch, grant);
        grant["jti"] = json!("c2345678-1234-4234-8234-123456789abc");
        assert_eq!(f.send(send_patch(&grant)).await.0, StatusCode::UNAUTHORIZED);
        grant["scopes"] = json!(["manifest", "outcome"]);
        grant["jti"] = json!("d2345678-1234-4234-8234-123456789abc");
        let (status, accepted) = f.send(send_patch(&grant)).await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(accepted["body_sha256"], hex::encode(Sha256::digest(&patch)));
        assert_eq!(accepted["revision"], 2);
        grant["jti"] = json!("e2345678-1234-4234-8234-123456789abc");
        let (status, replay) = f.send(send_patch(&grant)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(replay, accepted);

        let note_event = "a2345678-1234-4234-8234-123456789abc";
        let notes=serde_json::to_vec(&json!({"event_id":note_event,"revision":3,"summary":"Notes arrive while audio is uploading."})).unwrap();
        let note_path = format!("/v4/sessions/{SESSION}/notes");
        let (status, metadata) = f
            .send(request(
                "PATCH", &note_path, &notes, note_event, false, None,
            ))
            .await;
        assert_eq!(status, StatusCode::CREATED);
        assert_eq!(metadata["revision"], 3);
        assert_eq!(
            f.send(request(
                "PUT",
                &chunk_path,
                b"\x00\xff\x80",
                artifact,
                true,
                Some("bytes 0-1/3")
            ))
            .await
            .0,
            StatusCode::BAD_REQUEST
        );
        let (status, before) = f
            .send(request("GET", &audio_path, b"", artifact, true, None))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(before["received_bytes"], 0);
        assert_eq!(before["state"], "uploading");
        let (status, incomplete) = f
            .send(request("POST", &complete_path, b"", artifact, true, None))
            .await;
        assert_eq!(status, StatusCode::CONFLICT);
        assert_ne!(incomplete["state"], "complete");
        let mut rejected = request(
            "PUT",
            &chunk_path,
            b"\x00\xff\x80",
            artifact,
            true,
            Some("bytes 0-2/3"),
        );
        let token = rejected.headers()["authorization"].to_str().unwrap();
        let signed = token.rsplit_once('.').unwrap().0;
        let invalid = format!("{signed}.{}", URL_SAFE_NO_PAD.encode([0; 64]));
        rejected.headers_mut().insert("authorization", invalid.parse().unwrap());
        assert_eq!(f.send(rejected).await.0, StatusCode::UNAUTHORIZED);
        let (_, unchanged) = f.send(request("GET", &audio_path, b"", artifact, true, None)).await;
        assert_eq!(unchanged, before);
        let (status, chunk) = f
            .send(request(
                "PUT",
                &chunk_path,
                b"\x00\xff\x80",
                artifact,
                true,
                Some("bytes 0-2/3"),
            ))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(chunk["received_bytes"], 3);
        assert_eq!(chunk["state"], "uploading");
        assert_eq!(
            f.send(request(
                "PUT",
                &chunk_path,
                b"\x00\xff\x80",
                artifact,
                true,
                Some("bytes 0-2/3")
            ))
            .await
            .0,
            StatusCode::OK
        );
        let (status, complete) = f
            .send(request("POST", &complete_path, b"", artifact, true, None))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(complete["state"], "complete");
        assert_eq!(complete["sha256"], hex::encode(Sha256::digest(b"\x00\xff\x80")));
        assert!(complete["expires_at"].is_null());
        let (status, retry) = f
            .send(request("POST", &complete_path, b"", artifact, true, None))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(retry, complete);
        let db = rusqlite::Connection::open_with_flags(
            config.data_dir.join("inbox.sqlite3"),
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )
        .unwrap();
        assert_eq!(
            db.query_row(
                "SELECT latest_revision FROM webhook_v4_sessions WHERE session_id=?1",
                [SESSION],
                |r| r.get::<_, u32>(0)
            )
            .unwrap(),
            3
        );
    }
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn consumer_check_with_approved_destinations_has_no_durable_or_export_side_effects() {
    let fixture = Fixture::configured(AuthMode::Consumer, |config| {
        config.webhook_v4.as_mut().unwrap().consumer_destinations = true;
        config.destinations = vec![crate::config::Destination {
            id: "approved-folder".into(),
            enabled: true,
            kind: crate::config::DestinationKind::Folder {
                root: config
                    .data_dir
                    .parent()
                    .unwrap()
                    .join("check-must-not-export"),
                formats: vec![crate::config::FolderFormat::OriginalJson],
            },
        }];
    });
    let before = table_rows(&fixture.runtime.config);
    for _ in 0..2 {
        assert_eq!(
            fixture
                .send(fixture.consumer("POST", "/v4/check", b""))
                .await
                .0,
            StatusCode::OK
        );
    }
    assert_eq!(table_rows(&fixture.runtime.config), before);
    assert!(
        !fixture
            .runtime
            .config
            .data_dir
            .parent()
            .unwrap()
            .join("check-must-not-export")
            .exists()
    );
    fixture.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn operations_requires_canonical_verified_email_without_client_body_identity() {
    let f = Fixture::new(AuthMode::Operations);
    let body = initial();
    let original = f.claims("POST", "/v4/sessions", &body);
    let before = table_rows(&f.runtime.config);
    let invalid_emails = [
        Value::Null,
        json!(1),
        json!(false),
        json!([]),
        json!({}),
        json!(""),
        json!("Employee@example.test"),
        json!("employee@EXAMPLE.test"),
        json!(" employee@example.test"),
        json!("employee@example.test "),
        json!("employee@example.test\n"),
        json!("employee\0@example.test"),
        json!("élève@example.test"),
        json!("employee@example"),
        json!("employee@-example.test"),
        json!("employee@example..test"),
        json!("employee@@example.test"),
        json!(format!("{}@example.test", "a".repeat(242))),
    ];
    for email in invalid_emails {
        let mut claims = original.clone();
        claims["user_email"] = email;
        assert_eq!(
            f.send(f.operations("POST", "/v4/sessions", &body, &claims))
                .await
                .0,
            StatusCode::UNAUTHORIZED
        );
    }
    let mut missing = original.clone();
    missing.as_object_mut().unwrap().remove("user_email");
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &missing))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let duplicate = serde_json::to_string(&original).unwrap().replacen(
        "\"user_email\":\"employee@example.test\"",
        "\"user_email\":\"employee@example.test\",\"user_email\":\"other@example.test\"",
        1,
    );
    assert_eq!(
        f.send(f.operations_raw("POST", "/v4/sessions", &body, duplicate.as_bytes()))
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let mut injected: Value = serde_json::from_slice(&body).unwrap();
    injected["user_email"] = json!("caller@example.test");
    let injected = serde_json::to_vec(&injected).unwrap();
    let claims = f.claims("POST", "/v4/sessions", &injected);
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &injected, &claims))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(table_rows(&f.runtime.config), before);
    let mut boundary = original;
    boundary["user_email"] = json!(format!("{}@example.test", "a".repeat(241)));
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &boundary))
            .await
            .0,
        StatusCode::CREATED
    );
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn signed_email_change_keeps_owner_and_historical_attribution_but_not_replay_authority() {
    let f = Fixture::new(AuthMode::Operations);
    let body = initial();
    let original = f.claims("POST", "/v4/sessions", &body);
    let (status, first) = f
        .send(f.operations("POST", "/v4/sessions", &body, &original))
        .await;
    assert_eq!(status, StatusCode::CREATED);
    let mut current = original.clone();
    current["user_email"] = json!("employee+changed@example.test");
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &current))
            .await
            .0,
        StatusCode::CONFLICT
    );
    current["jti"] = json!("52345678-1234-4234-8234-123456789abc");
    let (status, retry) = f
        .send(f.operations("POST", "/v4/sessions", &body, &current))
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retry, first);
    let mut other = current.clone();
    other["user_id"] = json!("62345678-1234-4234-8234-123456789abc");
    other["jti"] = json!("72345678-1234-4234-8234-123456789abc");
    assert_eq!(
        f.send(f.operations("POST", "/v4/sessions", &body, &other))
            .await
            .0,
        StatusCode::CONFLICT
    );
    let event = "82345678-1234-4234-8234-123456789abc";
    let path = format!("/v4/sessions/{SESSION}/notes");
    let notes = serde_json::to_vec(&json!({"event_id":event,"revision":2,"title":"Updated notes"}))
        .unwrap();
    let mut claims = f.claims("PATCH", &path, &notes);
    claims["event_id"] = json!(event);
    claims["user_email"] = current["user_email"].clone();
    claims["jti"] = json!("92345678-1234-4234-8234-123456789abc");
    assert_eq!(
        f.send(f.operations("PATCH", &path, &notes, &claims))
            .await
            .0,
        StatusCode::CREATED
    );
    let db = rusqlite::Connection::open_with_flags(
        f.runtime.config.data_dir.join("inbox.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
    )
    .unwrap();
    let history: Vec<(String, String)> = db.prepare(
        "SELECT json_extract(owner,'$.user_id'),user_email FROM webhook_v4_events ORDER BY revision",
    ).unwrap().query_map([], |row| Ok((row.get(0)?, row.get(1)?))).unwrap()
        .collect::<Result<_, _>>().unwrap();
    assert_eq!(
        history,
        vec![
            (
                "42345678-1234-4234-8234-123456789abc".into(),
                "employee@example.test".into()
            ),
            (
                "42345678-1234-4234-8234-123456789abc".into(),
                "employee+changed@example.test".into()
            ),
        ]
    );
    drop(db);
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn consumer_readiness_keeps_the_person_free_five_field_contract() {
    let f = Fixture::new(AuthMode::Consumer);
    let (status, ready) = f.send(f.consumer("POST", "/v4/check", b"")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ready,
        json!({"version":4,"state":"ready","auth_mode":"consumer",
        "binding_sha256":f.runtime.binding_sha256,"chunk_size":1048576})
    );
    drop(f.router);
    f.background.shutdown().await.unwrap();
}

#[tokio::test]
async fn admission_modes_and_early_auth_rejection_work_as_configured() {
    use crate::config::AdmissionMode;
    // QualificationOnly allows authenticated POST /v4/check but holds DATA with 503.
    let f = Fixture::configured(AuthMode::Operations, |cfg| {
        cfg.admission_mode = AdmissionMode::QualificationOnly;
    });
    let check_claims = f.claims("POST", "/v4/check", b"");
    let (check_status, check_body) = f
        .send(f.operations("POST", "/v4/check", b"", &check_claims))
        .await;
    assert_eq!(check_status, StatusCode::OK);
    assert_eq!(check_body["attribution_version"], 1);

    let session_body = serde_json::to_vec(&json!({
        "version": 4,
        "event_id": EVENT,
        "session_id": SESSION,
        "revision": 1,
        "duration_seconds": 5
    }))
    .unwrap();
    let data_claims = f.claims("POST", "/v4/sessions", &session_body);
    let (data_status, data_body) = f
        .send(f.operations("POST", "/v4/sessions", &session_body, &data_claims))
        .await;
    assert_eq!(data_status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(data_body["error"], "maintenance");
    drop(f.router);
    f.background.shutdown().await.unwrap();

    // HealthOnly holds even POST /v4/check with 503.
    let f = Fixture::configured(AuthMode::Operations, |cfg| {
        cfg.admission_mode = AdmissionMode::HealthOnly;
    });
    let check_claims = f.claims("POST", "/v4/check", b"");
    let (status, body) = f
        .send(f.operations("POST", "/v4/check", b"", &check_claims))
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"], "maintenance");
    drop(f.router);
    f.background.shutdown().await.unwrap();

    // Missing Authorization header is rejected early with 401 before body processing.
    let f = Fixture::new(AuthMode::Operations);
    let unauth_req = HttpRequest::builder()
        .method("POST")
        .uri("/v4/sessions")
        .header("content-type", "application/json")
        .body(Body::from(session_body))
        .unwrap();
    let (unauth_status, unauth_body) = f.send(unauth_req).await;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);
    assert_eq!(unauth_body["error"], "unauthorized");
    drop(f.router);
    f.background.shutdown().await.unwrap();
}
