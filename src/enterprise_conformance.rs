use crate::{
    config::{Config, OperationsConfig, OperationsEnvironment},
    enterprise_auth::{EnterpriseConfig, Verifier},
    enterprise_http::{self, Background, Clock},
    enterprise_store::EnterpriseStore,
    security,
    store::{Mode, Store},
};
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, StatusCode},
};
use base64::{
    Engine,
    engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD},
};
use ring::signature::{Ed25519KeyPair, KeyPair};
use rusqlite::Connection;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};
use tempfile::TempDir;
use tower::ServiceExt;

const VECTORS: &str = include_str!("../fixtures/enterprise-operations-trust-v1.json");
const EVENT: &str = "40000000-0000-4000-8000-000000000001";
const SESSION: &str = "30000000-0000-4000-8000-000000000001";
const OTHER_ID: &str = "30000000-0000-4000-8000-000000000099";
const PATH: &str = "/v1/enterprise/events/40000000-0000-4000-8000-000000000001";

#[derive(Deserialize)]
struct Pack {
    at: i64,
    configurations: BTreeMap<String, Snapshot>,
    public_keys: Vec<PublicKey>,
    manifests: BTreeMap<String, ManifestBytes>,
    proofs: BTreeMap<String, SignedProof>,
    cases: Vec<Vector>,
}

#[derive(Deserialize)]
struct Snapshot {
    environment: OperationsEnvironment,
    org_id: String,
    receiver_id: String,
    pins: Vec<String>,
}

#[derive(Deserialize)]
struct PublicKey {
    kid: String,
    raw_base64url: String,
}

#[derive(Deserialize)]
struct ManifestBytes {
    base64: String,
}

#[derive(Deserialize)]
struct SignedProof {
    token: String,
}

#[derive(Deserialize)]
struct Vector {
    id: String,
    configuration: String,
    proof: String,
    manifest: String,
    expected: String,
}

fn pack() -> Pack {
    serde_json::from_str(VECTORS).unwrap()
}

fn config(root: &Path, pack: &Pack, snapshot: &str) -> Config {
    let snapshot = &pack.configurations[snapshot];
    let public_keys = snapshot
        .pins
        .iter()
        .map(|kid| {
            let pin = pack.public_keys.iter().find(|key| key.kid == *kid).unwrap();
            (kid.clone(), pin.raw_base64url.clone())
        })
        .collect();
    Config {
        data_dir: root.join("inbox"),
        min_free_bytes: 0,
        enterprise_operations_v1: Some(OperationsConfig {
            environment: snapshot.environment,
            settings: EnterpriseConfig {
                org_id: snapshot.org_id.clone(),
                receiver_id: snapshot.receiver_id.clone(),
                max_artifact_bytes: 1 << 20,
                max_storage_bytes: 16 << 20,
                max_records: 64,
                max_concurrent_requests: 4,
                upload_ttl_seconds: 3600,
                retention_seconds: 3600,
                metadata_retention_seconds: 300,
                public_keys,
            },
        }),
        ..Config::default()
    }
}

fn scratch() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().canonicalize().unwrap();
    (dir, path)
}

fn apply(config: &Config) {
    drop(Store::open(config, Mode::Apply).unwrap());
}

struct Receiver {
    router: Router,
    background: Background,
    _owner: Store,
}

impl Receiver {
    fn open(config: &Config, at: i64) -> Self {
        let owner = Store::open(config, Mode::Serve).unwrap();
        let (profile, settings) = owner.config.enterprise().unwrap();
        let intake = Some((
            Verifier::new(profile, settings).unwrap(),
            settings.max_concurrent_requests,
        ));
        let (router, background) = enterprise_http::start(
            EnterpriseStore::open(&owner.config).unwrap(),
            intake,
            Clock::fixed(at),
        );
        Self {
            router,
            background,
            _owner: owner,
        }
    }

    async fn submit(&self, path: &str, token: &str, body: Vec<u8>) -> (StatusCode, Vec<u8>) {
        let response = self
            .router
            .clone()
            .oneshot(
                Request::post(path)
                    .header("authorization", format!("Bearer {token}"))
                    .header("content-type", "application/json")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        (
            response.status(),
            to_bytes(response.into_body(), 4096).await.unwrap().to_vec(),
        )
    }

    async fn close(self) {
        drop(self.router);
        self.background.shutdown().await.unwrap();
    }
}

#[tokio::test]
async fn operations_conformance_signed_public_pack_on_receiver_routes() {
    let pack = pack();
    assert_eq!(pack.cases.len(), 58);
    for vector in &pack.cases {
        let (_scratch, root) = scratch();
        let config = config(&root, &pack, &vector.configuration);
        apply(&config);
        let receiver = Receiver::open(&config, pack.at);
        let (status, body) = receiver
            .submit(
                PATH,
                &pack.proofs[&vector.proof].token,
                STANDARD
                    .decode(&pack.manifests[&vector.manifest].base64)
                    .unwrap(),
            )
            .await;
        match vector.expected.as_str() {
            "accept" => {
                assert_eq!(status, 201, "{}", vector.id);
                let receipt: Value = serde_json::from_slice(&body).unwrap();
                assert_eq!(receipt["event_id"], EVENT, "{}", vector.id);
                assert_eq!(receipt["state"], "complete", "{}", vector.id);
            }
            "422:manifest" => assert_eq!(
                (status.as_u16(), body.as_slice()),
                (422, b"hash_mismatch".as_slice()),
                "{}",
                vector.id
            ),
            value if value.starts_with("401:") => assert_eq!(
                (status.as_u16(), body.as_slice()),
                (401, b"unauthorized".as_slice()),
                "{}",
                vector.id
            ),
            other => panic!("unsupported expectation {other}"),
        }
        receiver.close().await;
    }
}

#[tokio::test]
async fn operations_conformance_isolates_profiles_pins_and_tenants_with_the_same_test_key() {
    // Deterministic synthetic signer, fixed clock and fresh inboxes; no live trust or grants.
    let pack = pack();
    let key = Ed25519KeyPair::from_seed_unchecked(&[92; 32]).unwrap();
    let wrong_key = Ed25519KeyPair::from_seed_unchecked(&[93; 32]).unwrap();
    let header = r#"{"alg":"EdDSA","typ":"aurora-upload+jwt","kid":"isolation-only"}"#;
    let raw = STANDARD.decode(&pack.manifests["original"].base64).unwrap();
    for (snapshot, proof, other_issuer, other_audience) in [
        (
            "staging_overlap",
            "staging-old",
            "https://hub.auroraisyours.com/api/business/v1",
            "aurora-company-sync-production",
        ),
        (
            "production_overlap",
            "production-old",
            "https://hub-stage.auroraisyours.com/api/business/v1",
            "aurora-company-sync-staging",
        ),
    ] {
        let (_scratch, root) = scratch();
        let mut cfg = config(&root, &pack, snapshot);
        cfg.consumer_enabled = false;
        cfg.enterprise_operations_v1
            .as_mut()
            .unwrap()
            .settings
            .public_keys = [(
            "isolation-only".into(),
            URL_SAFE_NO_PAD.encode(key.public_key()),
        )]
        .into();
        let claims: Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(pack.proofs[proof].token.split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        apply(&cfg);
        let receiver = Receiver::open(&cfg, pack.at);
        for (field, value) in [
            ("iss", other_issuer),
            ("aud", other_audience),
            ("org_id", "different-org"),
            ("receiver_id", "different-receiver"),
        ] {
            let mut wrong = claims.clone();
            wrong[field] = json!(value);
            assert_eq!(
                receiver
                    .submit(PATH, &signed(&key, header, &wrong.to_string()), raw.clone())
                    .await
                    .0,
                401,
                "{snapshot}: {field}"
            );
        }
        assert_eq!(
            receiver
                .submit(
                    PATH,
                    &signed(&wrong_key, header, &claims.to_string()),
                    raw.clone()
                )
                .await
                .0,
            401
        );
        let local_header =
            r#"{"alg":"EdDSA","typ":"aurora-upload-local+jwt","kid":"isolation-only"}"#;
        let mut local_claims = claims.clone();
        local_claims["iss"] = json!("https://issuer.example.test/aurora");
        local_claims["aud"] = json!("aurora-company-sync-local");
        let local_token = signed(&key, local_header, &local_claims.to_string());
        assert_eq!(
            receiver.submit(PATH, &local_token, raw.clone()).await.0,
            401
        );
        let token = signed(&key, header, &claims.to_string());
        let accepted = receiver.submit(PATH, &token, raw.clone()).await;
        assert_eq!(accepted.0, 201);
        assert_eq!(
            receiver.submit(PATH, &token, raw.clone()).await,
            (StatusCode::OK, accepted.1)
        );
        receiver.close().await;

        let (_local_scratch, local_root) = scratch();
        let mut local = cfg.clone();
        local.data_dir = local_root.join("inbox");
        local.enterprise_local_v1 = local
            .enterprise_operations_v1
            .take()
            .map(|section| section.settings);
        apply(&local);
        let receiver = Receiver::open(&local, pack.at);
        assert_eq!(receiver.submit(PATH, &token, raw.clone()).await.0, 401);
        assert_eq!(
            receiver.submit(PATH, &local_token, raw.clone()).await.0,
            201
        );
        receiver.close().await;
    }
}

fn signed(key: &Ed25519KeyPair, header: &str, claims: &str) -> String {
    let message = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header),
        URL_SAFE_NO_PAD.encode(claims)
    );
    let signature = key.sign(message.as_bytes());
    format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature))
}

#[tokio::test]
async fn operations_conformance_compares_signed_ids_and_scopes_and_rejects_duplicate_fields() {
    let pack = pack();
    let (_scratch, root) = scratch();
    let mut cfg = config(&root, &pack, "staging_overlap");
    let key = Ed25519KeyPair::from_seed_unchecked(&[91; 32]).unwrap();
    cfg.enterprise_operations_v1
        .as_mut()
        .unwrap()
        .settings
        .public_keys = [(
        "route-test-only".into(),
        URL_SAFE_NO_PAD.encode(key.public_key()),
    )]
    .into();
    apply(&cfg);
    let receiver = Receiver::open(&cfg, pack.at);
    let header = r#"{"alg":"EdDSA","typ":"aurora-upload+jwt","kid":"route-test-only"}"#;
    let mut claims: Value = serde_json::from_slice(
        &URL_SAFE_NO_PAD
            .decode(pack.proofs["staging-old"].token.split('.').nth(1).unwrap())
            .unwrap(),
    )
    .unwrap();
    let original = STANDARD.decode(&pack.manifests["original"].base64).unwrap();
    let different_path = format!("/v1/enterprise/events/{OTHER_ID}");
    assert_eq!(
        receiver
            .submit(
                &different_path,
                &signed(&key, header, &claims.to_string()),
                original.clone()
            )
            .await
            .0,
        401
    );
    assert_eq!(
        receiver
            .submit(
                "/v1/enterprise/events/not-a-uuid",
                &signed(&key, header, &claims.to_string()),
                original.clone()
            )
            .await
            .0,
        400
    );
    for field in ["session_id", "event_id"] {
        let mut manifest: Value = serde_json::from_slice(&original).unwrap();
        manifest[field] = json!(OTHER_ID);
        let bytes = serde_json::to_vec(&manifest).unwrap();
        let mut proof = claims.clone();
        proof["manifest_sha256"] = json!(hex::encode(Sha256::digest(&bytes)));
        assert_eq!(
            receiver
                .submit(PATH, &signed(&key, header, &proof.to_string()), bytes)
                .await
                .0,
            401,
            "{field}"
        );
    }
    for scopes in [json!(["outcome"]), json!(["manifest"])] {
        let mut proof = claims.clone();
        proof["scopes"] = scopes;
        assert_eq!(
            receiver
                .submit(
                    PATH,
                    &signed(&key, header, &proof.to_string()),
                    original.clone()
                )
                .await
                .0,
            401
        );
    }
    let mut manifest: Value = serde_json::from_slice(&original).unwrap();
    manifest["audio"] = json!({"artifact_id": OTHER_ID, "length": 1, "sha256": "a".repeat(64), "media_type": "audio/wav"});
    let with_audio = serde_json::to_vec(&manifest).unwrap();
    let mut no_audio_scope = claims.clone();
    no_audio_scope["manifest_sha256"] = json!(hex::encode(Sha256::digest(&with_audio)));
    assert_eq!(
        receiver
            .submit(
                PATH,
                &signed(&key, header, &no_audio_scope.to_string()),
                with_audio
            )
            .await
            .0,
        401
    );

    // Signed over the original duplicate-bearing bytes, not reserialized JSON.
    let duplicate_header = header.replacen("{", r#"{"kid":"route-test-only","#, 1);
    let duplicate_claim =
        claims
            .to_string()
            .replacen("{", &format!(r#"{{"session_id":"{SESSION}","#), 1);
    for token in [
        signed(&key, &duplicate_header, &claims.to_string()),
        signed(&key, header, &duplicate_claim),
    ] {
        assert_eq!(receiver.submit(PATH, &token, original.clone()).await.0, 401);
    }
    let accepted = receiver
        .submit(
            PATH,
            &signed(&key, header, &claims.to_string()),
            original.clone(),
        )
        .await;
    assert_eq!(accepted.0, 201);
    // Same jti, same upload and key, but different validity binding: not a retry.
    claims["exp"] = json!(claims["exp"].as_i64().unwrap() - 1);
    assert_eq!(
        receiver
            .submit(PATH, &signed(&key, header, &claims.to_string()), original)
            .await
            .0,
        409
    );
    receiver.close().await;
}

fn assert_apply_refused(config: &Config, fragment: &str) {
    let error = Store::open(config, Mode::Apply)
        .err()
        .expect("reassignment admitted");
    assert!(format!("{error:#}").contains(fragment), "{error:#}");
}

#[tokio::test]
async fn operations_conformance_pin_rotation_survives_disable_and_backup_but_profile_reassignment_does_not()
 {
    let pack = pack();
    let (_scratch, root) = scratch();
    let overlap = config(&root, &pack, "staging_overlap");
    let next_only = config(&root, &pack, "staging_next_only");
    let production = config(&root, &pack, "production_overlap");
    let raw = STANDARD.decode(&pack.manifests["original"].base64).unwrap();
    let old = &pack.proofs["staging-old"].token;
    let next = &pack.proofs["staging-next"].token;
    apply(&overlap);
    let receiver = Receiver::open(&overlap, pack.at);
    let admitted = receiver.submit(PATH, old, raw.clone()).await;
    assert_eq!(admitted.0, 201);
    assert_eq!(
        receiver.submit(PATH, next, raw.clone()).await,
        (StatusCode::OK, admitted.1.clone())
    );
    receiver.close().await;

    let mut disabled = overlap.clone();
    disabled.enterprise_operations_v1 = None;
    apply(&disabled);
    assert_apply_refused(&production, "identity mismatch");
    for field in ["org", "receiver"] {
        let mut reassigned = overlap.clone();
        let settings = &mut reassigned
            .enterprise_operations_v1
            .as_mut()
            .unwrap()
            .settings;
        if field == "org" {
            settings.org_id = "different-org".into();
        } else {
            settings.receiver_id = "different-receiver".into();
        }
        assert_apply_refused(&reassigned, "identity mismatch");
    }
    let backup_dir = root.join("backup");
    security::private_directory(&backup_dir).unwrap();
    let backup_path = backup_dir.join("staging.sqlite3");
    Store::open(&disabled, Mode::Admin)
        .unwrap()
        .backup(&backup_path)
        .unwrap();
    apply(&next_only);
    let receiver = Receiver::open(&next_only, pack.at);
    assert_eq!(receiver.submit(PATH, old, raw.clone()).await.0, 401);
    assert_eq!(
        receiver.submit(PATH, next, raw.clone()).await,
        (StatusCode::OK, admitted.1.clone())
    );
    receiver.close().await;

    // Offline restore at the same configured path, with its original disabled snapshot.
    std::fs::copy(backup_path, overlap.data_dir.join("inbox.sqlite3")).unwrap();
    assert_apply_refused(&production, "identity mismatch");
    apply(&next_only);
    let receiver = Receiver::open(&next_only, pack.at);
    assert_eq!(
        receiver.submit(PATH, next, raw).await,
        (StatusCode::OK, admitted.1)
    );
    receiver.close().await;
}

#[test]
fn operations_conformance_refuses_local_legacy_consumer_and_orphan_store_adoption() {
    let pack = pack();
    let (_scratch, root) = scratch();
    let operations = config(&root, &pack, "staging_overlap");
    let mut local = operations.clone();
    local.enterprise_local_v1 = local
        .enterprise_operations_v1
        .take()
        .map(|section| section.settings);
    apply(&local);
    assert_apply_refused(&operations, "identity mismatch");

    // Recreate the v0.3.0 schema for its offline migration, using its approved local snapshot.
    let db = Connection::open(local.data_dir.join("inbox.sqlite3")).unwrap();
    db.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
    let v4_tables: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name GLOB 'webhook_v4_*'")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for table in v4_tables {
        db.execute_batch(&format!("DROP TABLE \"{table}\";"))
            .unwrap();
    }
    db.execute_batch("DROP TABLE enterprise_identity; PRAGMA user_version=2;")
        .unwrap();
    drop(db);
    assert_apply_refused(&operations, "identity mismatch");
    let mut disabled = local.clone();
    disabled.enterprise_local_v1 = None;
    apply(&disabled);
    assert_apply_refused(&operations, "identity mismatch");
    apply(&local);

    let (_scratch, root) = scratch();
    let operations = config(&root, &pack, "staging_overlap");
    let mut consumer = operations.clone();
    consumer.enterprise_operations_v1 = None;
    apply(&consumer);
    assert_apply_refused(&operations, "fresh separate inbox");

    let (_scratch, root) = scratch();
    let operations = config(&root, &pack, "staging_overlap");
    security::private_directory(
        &operations
            .data_dir
            .join(crate::enterprise_store::MEDIA_DIRECTORY),
    )
    .unwrap();
    assert_apply_refused(&operations, "cannot adopt an existing media directory");
}

#[tokio::test]
async fn operations_conformance_v2_keeps_digest_scope_tenant_and_identity_binding() {
    versioned_manifest_conformance(include_bytes!(
        "../fixtures/enterprise-local/manifest-v2.json"
    ))
    .await;
}

#[tokio::test]
async fn operations_conformance_v3_keeps_digest_scope_tenant_and_identity_binding() {
    versioned_manifest_conformance(include_bytes!(
        "../fixtures/enterprise-local/manifest-v3.json"
    ))
    .await;
}

async fn versioned_manifest_conformance(raw: &[u8]) {
    let pack = pack();
    let key = Ed25519KeyPair::from_seed_unchecked(&[95; 32]).unwrap();
    let header = r#"{"alg":"EdDSA","typ":"aurora-upload+jwt","kid":"v2-test-only"}"#;
    let raw = raw.to_vec();
    for (snapshot, proof) in [
        ("staging_overlap", "staging-old"),
        ("production_overlap", "production-old"),
    ] {
        let (_scratch, root) = scratch();
        let mut cfg = config(&root, &pack, snapshot);
        cfg.enterprise_operations_v1
            .as_mut()
            .unwrap()
            .settings
            .public_keys = [(
            "v2-test-only".into(),
            URL_SAFE_NO_PAD.encode(key.public_key()),
        )]
        .into();
        apply(&cfg);
        let receiver = Receiver::open(&cfg, pack.at);
        let mut claims: Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(pack.proofs[proof].token.split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        claims["manifest_sha256"] = json!(hex::encode(Sha256::digest(&raw)));
        let mut wrong = claims.clone();
        wrong["scopes"] = json!(["manifest"]);
        assert_eq!(
            receiver
                .submit(PATH, &signed(&key, header, &wrong.to_string()), raw.clone())
                .await
                .0,
            401
        );
        wrong = claims.clone();
        wrong["org_id"] = json!("foreign-org");
        assert_eq!(
            receiver
                .submit(PATH, &signed(&key, header, &wrong.to_string()), raw.clone())
                .await
                .0,
            401
        );
        let mut spoofed: Value = serde_json::from_slice(&raw).unwrap();
        spoofed["user_id"] = json!(OTHER_ID);
        let spoofed = serde_json::to_vec(&spoofed).unwrap();
        wrong = claims.clone();
        wrong["manifest_sha256"] = json!(hex::encode(Sha256::digest(&spoofed)));
        assert_eq!(
            receiver
                .submit(PATH, &signed(&key, header, &wrong.to_string()), spoofed)
                .await
                .0,
            400
        );
        let token = signed(&key, header, &claims.to_string());
        let accepted = receiver.submit(PATH, &token, raw.clone()).await;
        assert_eq!(accepted.0, 201);
        assert_eq!(
            receiver.submit(PATH, &token, raw.clone()).await,
            (StatusCode::OK, accepted.1)
        );
        let mut changed = raw.clone();
        changed.push(b' ');
        assert_eq!(receiver.submit(PATH, &token, changed).await.0, 422);
        wrong = claims.clone();
        wrong["user_id"] = json!(OTHER_ID);
        assert_eq!(
            receiver
                .submit(PATH, &signed(&key, header, &wrong.to_string()), raw.clone())
                .await
                .0,
            409
        );
        receiver.close().await;
    }
}
