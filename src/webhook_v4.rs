//! Unified recording protocol. Authentication varies; payloads and durable state do not.
pub(crate) mod auth;
pub(crate) mod http;
pub(crate) mod outbound;
pub(crate) mod wire;

pub(crate) const ATTRIBUTION_VERSION: u8 = 1;

use crate::{config::Config, enterprise_auth::TrustProfile};
use anyhow::{Result, ensure};
use bytes::Bytes;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub(crate) enum AuthMode {
    Consumer,
    Operations,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct Features {
    #[serde(rename = "recording.transcript")]
    pub(crate) transcript: bool,
    #[serde(rename = "recording.audio")]
    pub(crate) audio: bool,
    #[serde(rename = "notes.title")]
    pub(crate) title: bool,
    #[serde(rename = "notes.summary")]
    pub(crate) summary: bool,
    #[serde(rename = "notes.action_items")]
    pub(crate) action_items: bool,
    // Keep the historical serialized setting stable for approved binding digests.
    #[serde(default, rename = "business.sales")]
    pub(crate) sales: bool,
}

impl Features {
    pub(crate) fn permits(self, required: Self) -> bool {
        (!required.transcript || self.transcript)
            && (!required.audio || self.audio)
            && (!required.title || self.title)
            && (!required.summary || self.summary)
            && (!required.action_items || self.action_items)
            && (!required.sales || self.sales)
    }
}

fn default_outbound_timeout() -> u64 {
    15
}

fn default_outbound_max_attempts() -> u32 {
    8
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct OutboundWebhook {
    #[serde(default)]
    pub(crate) enabled: bool,
    pub(crate) url: String,
    pub(crate) secret_env: String,
    #[serde(default = "default_outbound_timeout")]
    pub(crate) timeout_seconds: u64,
    #[serde(default = "default_outbound_max_attempts")]
    pub(crate) max_attempts: u32,
}

impl OutboundWebhook {
    pub(crate) fn validate(&self) -> Result<()> {
        outbound::validate_target_url(&self.url)?;
        ensure!(
            crate::config::env_name(&self.secret_env),
            "outbound_webhook.secret_env must be a non-AURORA uppercase environment variable name"
        );
        ensure!(
            (1..=60).contains(&self.timeout_seconds),
            "outbound_webhook.timeout_seconds must be 1..=60"
        );
        ensure!(
            (1..=20).contains(&self.max_attempts),
            "outbound_webhook.max_attempts must be 1..=20"
        );
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Settings {
    pub(crate) auth_mode: AuthMode,
    #[serde(deserialize_with = "wire::features_object")]
    pub(crate) features: Features,
    #[serde(default, skip_serializing_if = "is_false")]
    pub(crate) consumer_destinations: bool,
    #[serde(default)]
    pub(crate) retention_seconds: Option<i64>,
    #[serde(default = "upload_ttl")]
    pub(crate) upload_ttl_seconds: i64,
    #[serde(default = "artifact_limit")]
    pub(crate) max_artifact_bytes: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) outbound_webhook: Option<OutboundWebhook>,
}

fn is_false(value: &bool) -> bool {
    !value
}

fn upload_ttl() -> i64 {
    86_400
}
fn artifact_limit() -> u64 {
    256 << 20
}

impl Settings {
    pub(crate) fn validate(&self, config: &Config) -> Result<()> {
        ensure!(
            self.retention_seconds
                .is_none_or(|ttl| (1..=315_360_000).contains(&ttl))
                && (1..=315_360_000).contains(&self.upload_ttl_seconds),
            "invalid V4 retention or upload duration"
        );
        ensure!(
            (1..=(1 << 40)).contains(&self.max_artifact_bytes),
            "invalid V4 artifact limit"
        );
        match self.auth_mode {
            AuthMode::Consumer => ensure!(
                config.enterprise().is_none()
                    && !self.features.audio
                    && !self.features.sales
                    && self.outbound_webhook.is_none(),
                "Consumer V4 requires its own inbox and cannot enable audio, business sales or company outbound webhooks"
            ),
            AuthMode::Operations => {
                ensure!(
                    config.enterprise().is_some()
                        && !self.consumer_destinations
                        && !config
                            .destinations
                            .iter()
                            .any(|destination| destination.enabled),
                    "Operations V4 requires pinned Enterprise identity and forbids destination routing"
                );
                if let Some(hook) = &self.outbound_webhook {
                    hook.validate()?;
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone)]
pub(crate) struct Runtime {
    pub(crate) config: Config,
    pub(crate) receiver_id: String,
    pub(crate) binding_sha256: String,
}

impl Runtime {
    pub(crate) fn new(config: &Config, local_receiver_id: String) -> Result<Self> {
        let settings = config
            .webhook_v4
            .as_ref()
            .expect("V4 runtime requires settings");
        settings.validate(config)?;
        let (receiver_id, trust) = match settings.auth_mode {
            AuthMode::Consumer => (local_receiver_id, Value::Null),
            AuthMode::Operations => {
                let (profile, enterprise) =
                    config.enterprise().expect("validated Operations identity");
                let (typ, iss, aud) = TrustProfile::tuple(profile);
                (
                    enterprise.receiver_id.clone(),
                    json!({
                        "typ": typ, "iss": iss, "aud": aud,
                        "org_id": enterprise.org_id,
                        "receiver_id": enterprise.receiver_id,
                        "public_keys": enterprise.public_keys,
                    }),
                )
            }
        };
        // serde_json::Map is key-sorted (preserve_order is not enabled).
        let mut value = json!({
            "version": 4, "auth_mode": settings.auth_mode, "receiver_id": receiver_id,
            "settings": {
                "features": settings.features,
                "retention_seconds": settings.retention_seconds,
                "upload_ttl_seconds": settings.upload_ttl_seconds,
                "max_artifact_bytes": settings.max_artifact_bytes,
                "max_storage_bytes": config.max_storage_bytes,
                "max_records": config.max_records,
                "max_concurrent_requests": config.max_concurrent_requests,
                "min_free_bytes": config.min_free_bytes,
            },
            "trust": trust,
        });
        if settings.auth_mode == AuthMode::Operations {
            value["attribution_version"] = json!(ATTRIBUTION_VERSION);
        }
        let mut digest = Sha256::new();
        digest.update(b"aurora-webhook-v4-binding\0");
        serde_json::to_writer(&mut DigestWriter(&mut digest), &value)?;
        Ok(Self {
            config: config.clone(),
            receiver_id,
            binding_sha256: hex::encode(digest.finalize()),
        })
    }

    pub(crate) fn settings(&self) -> &Settings {
        self.config
            .webhook_v4
            .as_ref()
            .expect("V4 runtime requires settings")
    }
}

struct DigestWriter<'a>(&'a mut Sha256);
impl std::io::Write for DigestWriter<'_> {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct Owner {
    pub(crate) auth_mode: AuthMode,
    pub(crate) receiver_id: String,
    pub(crate) org_id: Option<String>,
    pub(crate) user_id: Option<String>,
}

pub(crate) struct Replay {
    pub(crate) jti: String,
    pub(crate) binding: [u8; 32],
    pub(crate) expires_at: i64,
}

pub(crate) struct Principal {
    pub(crate) owner: Owner,
    pub(crate) user_email: Option<String>,
    pub(crate) session_id: String,
    pub(crate) event_id: String,
    pub(crate) features: Features,
    pub(crate) body_sha256: String,
    pub(crate) exp: i64,
    pub(crate) replay: Option<Replay>,
}

pub(crate) struct Request {
    pub(crate) operation: wire::Operation,
    pub(crate) payload: wire::Payload,
    pub(crate) raw: Bytes,
    pub(crate) content_range: Option<String>,
}

pub(crate) struct Reply {
    pub(crate) created: bool,
    pub(crate) body: Value,
}

#[derive(Debug)]
pub(crate) enum Failure {
    Unauthorized,
    Forbidden,
    Invalid,
    NotFound,
    Conflict,
    Gone,
    HashMismatch,
    TooLarge,
    Full,
    Unavailable(anyhow::Error),
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        match crate::enterprise_store::Failure::from(error) {
            crate::enterprise_store::Failure::Full => Self::Full,
            crate::enterprise_store::Failure::Unavailable(cause) => Self::Unavailable(cause),
            _ => unreachable!("error conversion only classifies storage failures"),
        }
    }
}
impl From<rusqlite::Error> for Failure {
    fn from(error: rusqlite::Error) -> Self {
        anyhow::Error::from(error).into()
    }
}
