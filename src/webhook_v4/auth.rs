use super::{
    AuthMode, Failure, Features, Owner, Principal, Replay, Request, Runtime,
    wire::{Kind, Payload},
};
use crate::{
    enterprise_auth::{Verifier, valid_uuid},
    intake::Secrets,
};
use axum::http::HeaderMap;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::sync::Arc;

pub(crate) fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    (!value.is_empty() && values.next().is_none()).then_some(value)
}

pub(crate) struct Auth {
    runtime: Runtime,
    secrets: Option<Arc<Secrets>>,
    verifier: Option<Verifier>,
}
pub(crate) enum Verified {
    Check,
    Data(Principal),
}

fn object<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    struct Visitor<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visitor<T> {
        type Value = T;
        fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("an object")
        }
        fn visit_map<M: serde::de::MapAccess<'de>>(self, map: M) -> Result<T, M::Error> {
            T::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    d.deserialize_map(Visitor(std::marker::PhantomData))
}
#[derive(Deserialize)]
#[serde(transparent, bound(deserialize = "T: Deserialize<'de>"))]
struct Object<T>(#[serde(deserialize_with = "object")] T);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Data {
    v: u8,
    contract_version: u8,
    iss: String,
    aud: String,
    org_id: String,
    receiver_id: String,
    user_id: String,
    user_email: String,
    session_id: String,
    event_id: String,
    method: String,
    path: String,
    body_sha256: String,
    #[serde(deserialize_with = "object")]
    features: Features,
    binding_sha256: String,
    scopes: Vec<String>,
    jti: String,
    iat: i64,
    nbf: i64,
    exp: i64,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Check {
    v: u8,
    contract_version: u8,
    iss: String,
    aud: String,
    org_id: String,
    receiver_id: String,
    method: String,
    path: String,
    body_sha256: String,
    scopes: Vec<String>,
    jti: String,
    iat: i64,
    nbf: i64,
    exp: i64,
}
fn times(iat: i64, nbf: i64, exp: i64, at: i64) -> bool {
    iat >= 0
        && iat <= nbf
        && nbf < exp
        && exp.checked_sub(iat).is_some_and(|v| v <= 300)
        && nbf <= at.saturating_add(30)
        && exp > at
}

pub(crate) fn valid_user_email(value: &str) -> bool {
    if value.len() > 254 {
        return false;
    }
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    let alphanumeric = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    !local.is_empty()
        && local
            .bytes()
            .all(|b| alphanumeric(b) || b".!#$%&'*+/=?^_`{|}~-".contains(&b))
        && domain.contains('.')
        && domain.split('.').all(|label| {
            let bytes = label.as_bytes();
            !bytes.is_empty()
                && alphanumeric(bytes[0])
                && alphanumeric(bytes[bytes.len() - 1])
                && bytes.iter().all(|b| alphanumeric(*b) || *b == b'-')
        })
}
impl Auth {
    pub(crate) fn new(runtime: Runtime, secrets: Option<Arc<Secrets>>) -> anyhow::Result<Self> {
        let verifier = match runtime.settings().auth_mode {
            AuthMode::Consumer => {
                anyhow::ensure!(secrets.is_some(), "V4 Consumer credentials unavailable");
                None
            }
            AuthMode::Operations => {
                let (profile, config) = runtime
                    .config
                    .enterprise()
                    .ok_or_else(|| anyhow::anyhow!("V4 trust unavailable"))?;
                Some(Verifier::new(profile, config)?)
            }
        };
        Ok(Self {
            runtime,
            secrets,
            verifier,
        })
    }
    pub(crate) fn verify(
        &self,
        headers: &HeaderMap,
        request: &Request,
        at: i64,
    ) -> Result<Verified, Failure> {
        let op = &request.operation;
        let digest = hex::encode(Sha256::digest(&request.raw));
        let check = op.kind == Kind::Check;
        let mut principal = match self.runtime.settings().auth_mode {
            AuthMode::Consumer => {
                let id = single(headers, "webhook-id")
                    .filter(|v| valid_uuid(v))
                    .ok_or(Failure::Unauthorized)?;
                let timestamp =
                    single(headers, "webhook-timestamp").ok_or(Failure::Unauthorized)?;
                let seconds = timestamp
                    .parse::<i64>()
                    .map_err(|_| Failure::Unauthorized)?;
                if seconds < 0 || seconds.to_string() != timestamp || seconds.abs_diff(at) > 300 {
                    return Err(Failure::Unauthorized);
                }
                let preimage = format!(
                    "aurora-webhook-v4\n{}\n{}\n{}\n{}\n{}",
                    op.method, op.path, digest, id, timestamp
                );
                if !self
                    .secrets
                    .as_ref()
                    .is_some_and(|s| s.verify_v4(headers, preimage.as_bytes()))
                {
                    return Err(Failure::Unauthorized);
                }
                if check {
                    return Ok(Verified::Check);
                }
                Principal {
                    owner: Owner {
                        auth_mode: AuthMode::Consumer,
                        receiver_id: self.runtime.receiver_id.clone(),
                        org_id: None,
                        user_id: None,
                    },
                    user_email: None,
                    session_id: op.session_id.clone().unwrap_or_default(),
                    event_id: id.into(),
                    features: self.runtime.settings().features,
                    body_sha256: digest.clone(),
                    exp: seconds.saturating_add(301),
                    replay: None,
                }
            }
            AuthMode::Operations => {
                let bytes = self
                    .verifier
                    .as_ref()
                    .and_then(|v| v.v4_payload(headers))
                    .ok_or(Failure::Unauthorized)?;
                let (profile, config) = self
                    .runtime
                    .config
                    .enterprise()
                    .ok_or(Failure::Unauthorized)?;
                let (_, issuer, audience) = profile.tuple();
                if check {
                    let Object(c): Object<Check> =
                        serde_json::from_slice(&bytes).map_err(|_| Failure::Unauthorized)?;
                    if c.v != 2
                        || c.contract_version != 4
                        || c.iss != issuer
                        || c.aud != audience
                        || c.org_id != config.org_id
                        || c.receiver_id != config.receiver_id
                        || c.method != op.method
                        || c.path != op.path
                        || c.body_sha256 != digest
                        || c.scopes != ["check"]
                        || !valid_uuid(&c.jti)
                        || !times(c.iat, c.nbf, c.exp, at)
                    {
                        return Err(Failure::Unauthorized);
                    }
                    return Ok(Verified::Check);
                } else {
                    let Object(c): Object<Data> =
                        serde_json::from_slice(&bytes).map_err(|_| Failure::Unauthorized)?;
                    let scopes: &[&str] = if op.audio() {
                        &["audio"]
                    } else if c.features.sales || op.kind == Kind::Sale {
                        &["manifest", "outcome"]
                    } else {
                        &["manifest"]
                    };
                    if c.v != 2
                        || c.contract_version != 4
                        || c.iss != issuer
                        || c.aud != audience
                        || c.org_id != config.org_id
                        || c.receiver_id != config.receiver_id
                        || c.method != op.method
                        || c.path != op.path
                        || !crate::enterprise_auth::valid_hash(&c.body_sha256)
                        || c.binding_sha256 != self.runtime.binding_sha256
                        || c.scopes
                            .iter()
                            .map(String::as_str)
                            .ne(scopes.iter().copied())
                        || !valid_uuid(&c.user_id)
                        || !valid_user_email(&c.user_email)
                        || !valid_uuid(&c.session_id)
                        || !valid_uuid(&c.event_id)
                        || !valid_uuid(&c.jti)
                        || !times(c.iat, c.nbf, c.exp, at)
                        || op.session_id.as_ref().is_some_and(|s| s != &c.session_id)
                    {
                        return Err(Failure::Unauthorized);
                    }
                    if c.body_sha256 != digest {
                        return Err(Failure::HashMismatch);
                    }
                    // Hash every authenticated claim byte, including permission and request bindings.
                    let binding = Sha256::digest(&bytes).into();
                    Principal {
                        owner: Owner {
                            auth_mode: AuthMode::Operations,
                            receiver_id: c.receiver_id,
                            org_id: Some(c.org_id),
                            user_id: Some(c.user_id),
                        },
                        user_email: Some(c.user_email),
                        session_id: c.session_id,
                        event_id: c.event_id,
                        features: c.features,
                        body_sha256: digest.clone(),
                        exp: c.exp,
                        replay: Some(Replay {
                            jti: c.jti,
                            binding,
                            expires_at: c.exp,
                        }),
                    }
                }
            }
        };
        if let Some((session, event)) = request.payload.identity(op) {
            if event != principal.event_id
                || (!principal.session_id.is_empty() && session != principal.session_id)
            {
                return Err(Failure::Unauthorized);
            }
            principal.session_id = session.into();
        }
        if !check {
            let required = match &request.payload {
                Payload::Metadata(m) => m.required_features(),
                _ => Features {
                    audio: true,
                    ..Features::default()
                },
            };
            if !principal.features.permits(required)
                || !self.runtime.settings().features.permits(required)
            {
                return Err(Failure::Forbidden);
            }
        }
        Ok(Verified::Data(principal))
    }
}
