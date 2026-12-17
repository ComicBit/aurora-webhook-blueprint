use super::*;
use crate::{
    store::{Mode as StoreMode, Store},
    webhook_v4::{Owner, wire::Operation},
};
use axum::http::{HeaderMap, header::AUTHORIZATION};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use ring::signature::{Ed25519KeyPair, KeyPair};

const SESSION: &str = "00000000-0000-0000-0000-000000000101";
const ARTIFACT: &str = "00000000-0000-0000-0000-000000000201";
const OTHER_ARTIFACT: &str = "00000000-0000-0000-0000-000000000202";

fn id(n: u128) -> String {
    Uuid::from_u128(n).to_string()
}
fn all() -> Features {
    Features {
        transcript: true,
        audio: true,
        title: true,
        summary: true,
        action_items: true,
        sales: true,
    }
}

struct Fixture {
    config: Config,
    _owner: Store,
    _temp: tempfile::TempDir,
}

impl Fixture {
    fn new(retention: Option<i64>) -> Self {
        Self::configured(retention, |_| {})
    }

    fn configured(retention: Option<i64>, configure: impl FnOnce(&mut Config)) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let key = Ed25519KeyPair::from_seed_unchecked(&[37; 32]).unwrap();
        let mut config = Config {
            data_dir: temp.path().canonicalize().unwrap().join("data"),
            min_free_bytes: 0,
            consumer_enabled: false,
            max_storage_bytes: 16 << 20,
            max_records: 1000,
            metadata_retention_seconds: 300,
            webhook_v4: Some(webhook_v4::Settings {
                auth_mode: AuthMode::Operations,
                features: all(),
                consumer_destinations: false,
                retention_seconds: retention,
                upload_ttl_seconds: 10,
                max_artifact_bytes: 8 << 20,
                outbound_webhook: None,
            }),
            enterprise_local_v1: Some(EnterpriseConfig {
                org_id: "test-org".into(),
                receiver_id: "test-receiver".into(),
                max_artifact_bytes: 8 << 20,
                max_storage_bytes: 16 << 20,
                max_records: 1000,
                max_concurrent_requests: 1,
                upload_ttl_seconds: 30,
                retention_seconds: 120,
                metadata_retention_seconds: 300,
                public_keys: [("fixture".into(), URL_SAFE_NO_PAD.encode(key.public_key()))].into(),
            }),
            ..Config::default()
        };
        configure(&mut config);
        let owner = Store::open(&config, StoreMode::Apply).unwrap();
        Self {
            config,
            _owner: owner,
            _temp: temp,
        }
    }
    fn consumer(retention: Option<i64>, routing: bool) -> Self {
        Self::configured(retention, |config| {
            config.enterprise_local_v1 = None;
            let settings = config.webhook_v4.as_mut().unwrap();
            settings.auth_mode = AuthMode::Consumer;
            settings.features.audio = false;
            settings.features.sales = false;
            settings.consumer_destinations = routing;
            config.destinations = vec![crate::config::Destination {
                id: "approved-folder".into(),
                enabled: true,
                kind: crate::config::DestinationKind::Folder {
                    root: config.data_dir.parent().unwrap().join("notes"),
                    formats: vec![
                        crate::config::FolderFormat::OriginalJson,
                        crate::config::FolderFormat::Markdown,
                    ],
                },
            }];
        })
    }
    fn reconfigure(self, configure: impl FnOnce(&mut Config)) -> Self {
        let Self {
            mut config,
            _owner,
            _temp,
        } = self;
        drop(_owner);
        configure(&mut config);
        let _owner = Store::open(&config, StoreMode::Apply).unwrap();
        Self {
            config,
            _owner,
            _temp,
        }
    }
    fn store(&self) -> V4Store {
        V4Store::open(&self.config).unwrap()
    }
}

fn raw_request(method: &str, path: &str, raw: Bytes) -> webhook_v4::Request {
    let operation = Operation::parse(method, path).unwrap();
    let payload = Payload::parse(&operation, &raw).unwrap();
    webhook_v4::Request {
        operation,
        payload,
        raw,
        content_range: None,
    }
}
fn request(method: &str, path: &str, body: Value) -> webhook_v4::Request {
    raw_request(
        method,
        path,
        Bytes::from(serde_json::to_vec(&body).unwrap()),
    )
}
fn principal(store: &V4Store, request: &webhook_v4::Request, event: &str, at: i64) -> Principal {
    let runtime = store.runtime().unwrap();
    let digest = Sha256::digest(&request.raw);
    Principal {
        owner: Owner {
            auth_mode: runtime.settings().auth_mode,
            receiver_id: runtime.receiver_id.clone(),
            org_id: (runtime.settings().auth_mode == AuthMode::Operations)
                .then(|| "test-org".into()),
            user_id: (runtime.settings().auth_mode == AuthMode::Operations).then(|| id(300)),
        },
        user_email: (runtime.settings().auth_mode == AuthMode::Operations)
            .then(|| "employee@example.test".into()),
        session_id: SESSION.into(),
        event_id: event.into(),
        features: all(),
        body_sha256: hex::encode(digest),
        exp: at + 90,
        replay: (runtime.settings().auth_mode == AuthMode::Operations).then(|| {
            webhook_v4::Replay {
                jti: Uuid::new_v4().to_string(),
                binding: digest.into(),
                expires_at: at + 90,
            }
        }),
    }
}
fn run(
    store: &mut V4Store,
    request: webhook_v4::Request,
    event: &str,
    at: i64,
) -> Result<Reply, V4Failure> {
    let p = principal(store, &request, event, at);
    store.execute(request, p, at)
}
fn initial(event: u128) -> Value {
    json!({"version":4,"event_id":id(event),"session_id":SESSION,"revision":1,"duration_seconds":10})
}
fn create(store: &mut V4Store, at: i64) -> Reply {
    run(
        store,
        request("POST", "/v4/sessions", initial(1)),
        &id(1),
        at,
    )
    .unwrap()
}
fn notes(
    store: &mut V4Store,
    event: u128,
    revision: u32,
    title: &str,
    at: i64,
) -> Result<Reply, V4Failure> {
    run(
        store,
        request(
            "PATCH",
            &format!("/v4/sessions/{SESSION}/notes"),
            json!({"event_id":id(event),"revision":revision,"title":title}),
        ),
        &id(event),
        at,
    )
}
fn snapshot(store: &V4Store) -> Snapshot {
    serde_json::from_slice(
        session(&store.inner.db, SESSION)
            .unwrap()
            .unwrap()
            .snapshot
            .as_ref()
            .unwrap(),
    )
    .unwrap()
}
fn init(store: &mut V4Store, bytes: &[u8], at: i64) -> Reply {
    run(store,request("POST",&format!("/v4/sessions/{SESSION}/audio"),json!({"artifact_id":ARTIFACT,"length":bytes.len(),"sha256":hex::encode(Sha256::digest(bytes)),"media_type":"audio/wav"})),ARTIFACT,at).unwrap()
}
fn chunk(index: u64, bytes: &[u8], total: u64) -> webhook_v4::Request {
    let mut request = raw_request(
        "PUT",
        &format!("/v4/sessions/{SESSION}/audio/chunks/{index}"),
        Bytes::copy_from_slice(bytes),
    );
    let start = index * CHUNK_SIZE as u64;
    request.content_range = Some(format!(
        "bytes {start}-{}/{total}",
        start + bytes.len() as u64 - 1
    ));
    request
}
fn empty(method: &str, suffix: &str) -> webhook_v4::Request {
    raw_request(
        method,
        &format!("/v4/sessions/{SESSION}/audio{suffix}"),
        Bytes::new(),
    )
}

#[test]
fn exact_raw_retry_survives_later_revisions_and_restart() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let first = create(&mut store, 100);
    notes(&mut store, 2, 2, "new\nUnicode: è", 101).unwrap();
    drop(store);
    let mut store = fixture.store();
    let retry = create(&mut store, 102);
    assert!(!retry.created);
    assert_eq!(first.body, retry.body);
    assert_eq!(snapshot(&store).revision, 2);
    let changed = Bytes::from(format!(" {}", initial(1)));
    assert!(matches!(
        run(
            &mut store,
            raw_request("POST", "/v4/sessions", changed),
            &id(1),
            103
        ),
        Err(V4Failure::Conflict)
    ));
    let body = json!({"event_id":id(1),"revision":3,"title":"x"});
    assert!(matches!(
        run(
            &mut store,
            request("PATCH", &format!("/v4/sessions/{SESSION}/notes"), body),
            &id(1),
            103
        ),
        Err(V4Failure::Conflict)
    ));
    assert_eq!(snapshot(&store).revision, 2);
}

#[test]
fn same_event_method_path_and_owner_are_part_of_identity() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    create(&mut store, 100);
    let body = json!({"event_id":id(2),"revision":2,"id":1,"text":"a","completed":false});
    let add = format!("/v4/sessions/{SESSION}/notes/action-items");
    run(&mut store, request("POST", &add, body), &id(2), 101).unwrap();
    let edit = format!("{add}/1");
    let req = request(
        "PATCH",
        &edit,
        json!({"event_id":id(2),"revision":3,"text":"a"}),
    );
    assert!(matches!(
        run(&mut store, req, &id(2), 102),
        Err(V4Failure::Conflict)
    ));
    let req = request("POST", "/v4/sessions", initial(1));
    let mut p = principal(&store, &req, &id(1), 102);
    p.owner.user_id = Some(id(301));
    assert!(matches!(
        store.execute(req, p, 102),
        Err(V4Failure::Conflict)
    ));
    let req = request(
        "PATCH",
        &format!("/v4/sessions/{SESSION}/notes"),
        json!({"event_id":id(3),"revision":3,"title":"other owner"}),
    );
    let mut p = principal(&store, &req, &id(3), 102);
    p.owner.user_id = Some(id(301));
    assert!(matches!(
        store.execute(req, p, 102),
        Err(V4Failure::Conflict)
    ));
    assert_eq!(snapshot(&store).revision, 2);
}

#[test]
fn sequential_revisions_and_atomic_effective_transcript_validation() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let mut body = initial(1);
    body["speaker_count"] = json!(1);
    body["speakers"] = json!({"1":"A"});
    run(
        &mut store,
        request("POST", "/v4/sessions", body),
        &id(1),
        100,
    )
    .unwrap();
    assert!(matches!(
        notes(&mut store, 2, 1, "stale", 101),
        Err(V4Failure::Conflict)
    ));
    assert!(matches!(
        notes(&mut store, 3, 3, "skip", 101),
        Err(V4Failure::Conflict)
    ));
    let path = format!("/v4/sessions/{SESSION}/transcript");
    let invalid = json!({"event_id":id(4),"revision":2,"speakers":{"2":"B"},"transcript":[{"start":0,"end":1,"speaker":1,"text":"exact"}]});
    assert!(matches!(
        run(&mut store, request("PUT", &path, invalid), &id(4), 101),
        Err(V4Failure::Invalid)
    ));
    let unchanged = snapshot(&store);
    assert_eq!(unchanged.revision, 1);
    assert_eq!(unchanged.speakers.unwrap()["1"], "A");
    let valid = json!({"event_id":id(5),"revision":2,"speaker_count":2,"speakers":{"2":"B"},"transcript":[{"start":0,"end":1,"speaker":1,"text":"exact"}]});
    run(&mut store, request("PUT", &path, valid), &id(5), 102).unwrap();
    assert_eq!(snapshot(&store).speaker_count, Some(2));
}

#[test]
fn deleted_action_ids_never_recycle_even_after_restart() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let mut body = initial(1);
    body["notes"] = json!({"action_items":[{"id":9,"text":"old","completed":false}]});
    run(
        &mut store,
        request("POST", "/v4/sessions", body),
        &id(1),
        100,
    )
    .unwrap();
    let path = format!("/v4/sessions/{SESSION}/notes/action-items");
    run(
        &mut store,
        request(
            "DELETE",
            &format!("{path}/9"),
            json!({"event_id":id(2),"revision":2}),
        ),
        &id(2),
        101,
    )
    .unwrap();
    drop(store);
    let mut store = fixture.store();
    let add = |event, n| {
        request(
            "POST",
            &path,
            json!({"event_id":id(event),"revision":3,"id":n,"text":"new","completed":true}),
        )
    };
    assert!(matches!(
        run(&mut store, add(3, 9), &id(3), 102),
        Err(V4Failure::Conflict)
    ));
    run(&mut store, add(4, 10), &id(4), 102).unwrap();
    assert_eq!(
        session(&store.inner.db, SESSION)
            .unwrap()
            .unwrap()
            .high_water,
        10
    );
}

#[test]
fn supplied_and_cleared_fields_require_local_and_signed_features() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    create(&mut store, 100);
    let path = format!("/v4/sessions/{SESSION}/notes");
    let req = request(
        "PATCH",
        &path,
        json!({"event_id":id(2),"revision":2,"summary":null}),
    );
    let mut p = principal(&store, &req, &id(2), 101);
    p.features.summary = false;
    assert!(matches!(
        store.execute(req, p, 101),
        Err(V4Failure::Forbidden)
    ));
    store
        .runtime
        .as_mut()
        .unwrap()
        .config
        .webhook_v4
        .as_mut()
        .unwrap()
        .features
        .title = false;
    assert!(matches!(
        notes(&mut store, 3, 2, "denied", 101),
        Err(V4Failure::Forbidden)
    ));
    let count: i64 = store
        .inner
        .db
        .query_row("SELECT count(*) FROM webhook_v4_events", [], |r| r.get(0))
        .unwrap();
    assert_eq!(count, 1);
    let mut another = initial(4);
    another["session_id"] = json!(id(400));
    another["notes"] = json!({"action_items":[]});
    let req = request("POST", "/v4/sessions", another);
    let mut p = principal(&store, &req, &id(4), 101);
    p.session_id = id(400);
    p.features.action_items = false;
    assert!(matches!(
        store.execute(req, p, 101),
        Err(V4Failure::Forbidden)
    ));
}

#[test]
fn replay_binding_survives_semantic_failure_and_restart_without_live_eviction() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let req = empty("GET", "");
    let mut p = principal(&store, &req, ARTIFACT, 100);
    p.replay.as_mut().unwrap().jti = id(999);
    let binding = p.replay.as_ref().unwrap().binding;
    assert!(matches!(
        store.execute(req, p, 100),
        Err(V4Failure::NotFound)
    ));
    drop(store);
    let mut store = fixture.store();
    let req = empty("GET", "");
    let mut p = principal(&store, &req, ARTIFACT, 101);
    p.replay.as_mut().unwrap().jti = id(999);
    p.replay.as_mut().unwrap().binding = [7; 32];
    assert!(matches!(
        store.execute(req, p, 101),
        Err(V4Failure::Conflict)
    ));
    let retained: Vec<u8> = store
        .inner
        .db
        .query_row(
            "SELECT binding FROM webhook_v4_replay WHERE jti=?1",
            [id(999)],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(retained, binding);
    store.runtime.as_mut().unwrap().config.max_records = 1;
    for _ in 1..64 {
        assert!(matches!(
            run(&mut store, empty("GET", ""), ARTIFACT, 102),
            Err(V4Failure::NotFound)
        ));
    }
    assert!(matches!(
        run(&mut store, empty("GET", ""), ARTIFACT, 102),
        Err(V4Failure::Full)
    ));
    let retained: bool = store
        .inner
        .db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM webhook_v4_replay WHERE jti=?1)",
            [id(999)],
            |r| r.get(0),
        )
        .unwrap();
    assert!(retained);
}

#[test]
fn audio_before_metadata_resumes_trims_interrupted_suffix_and_compares_retry_bytes() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let bytes = vec![42; CHUNK_SIZE + 3];
    assert!(init(&mut store, &bytes, 100).created);
    assert_eq!(
        session(&store.inner.db, SESSION).unwrap().unwrap().revision,
        0
    );
    run(
        &mut store,
        chunk(0, &bytes[..CHUNK_SIZE], bytes.len() as u64),
        ARTIFACT,
        101,
    )
    .unwrap();
    let audio = audio(&store.inner.db, SESSION).unwrap().unwrap();
    let names = MediaNames::new(&audio.storage_id).unwrap();
    let mut file = open_media(
        store.inner.media.as_ref().unwrap(),
        &names.part,
        OFlags::RDWR,
    )
    .unwrap()
    .unwrap();
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(b"interrupted suffix").unwrap();
    file.sync_all().unwrap();
    drop(file);
    drop(store);
    let mut store = fixture.store();
    assert_eq!(
        run(&mut store, empty("GET", ""), ARTIFACT, 102)
            .unwrap()
            .body["received_bytes"],
        CHUNK_SIZE as u64
    );
    run(
        &mut store,
        chunk(0, &bytes[..CHUNK_SIZE], bytes.len() as u64),
        ARTIFACT,
        102,
    )
    .unwrap();
    let wrong = vec![43; CHUNK_SIZE];
    assert!(matches!(
        run(
            &mut store,
            chunk(0, &wrong, bytes.len() as u64),
            ARTIFACT,
            102
        ),
        Err(V4Failure::Conflict)
    ));
    run(
        &mut store,
        chunk(1, &bytes[CHUNK_SIZE..], bytes.len() as u64),
        ARTIFACT,
        103,
    )
    .unwrap();
    let complete = run(&mut store, empty("POST", "/complete"), ARTIFACT, 104).unwrap();
    assert_eq!(complete.body["state"], "complete");
    assert_eq!(complete.body["expires_at"], Value::Null);
    create(&mut store, 105);
    assert_eq!(snapshot(&store).revision, 1);
    assert_eq!(
        run(&mut store, empty("POST", "/complete"), ARTIFACT, 106)
            .unwrap()
            .body,
        complete.body
    );
    let mut file = open_media(
        store.inner.media.as_ref().unwrap(),
        &names.published,
        OFlags::RDONLY,
    )
    .unwrap()
    .unwrap();
    let mut actual = Vec::new();
    file.read_to_end(&mut actual).unwrap();
    assert_eq!(actual, bytes);
}

#[test]
fn every_audio_operation_rejects_wrong_artifact_before_receipt_or_write() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    init(&mut store, b"abc", 100);
    for req in [
        empty("GET", ""),
        chunk(0, b"abc", 3),
        empty("POST", "/complete"),
    ] {
        assert!(matches!(
            run(&mut store, req, OTHER_ARTIFACT, 101),
            Err(V4Failure::Conflict)
        ));
    }
    let body = json!({"artifact_id":OTHER_ARTIFACT,"length":3,"sha256":hex::encode(Sha256::digest(b"abc")),"media_type":"audio/wav"});
    assert!(matches!(
        run(
            &mut store,
            request("POST", &format!("/v4/sessions/{SESSION}/audio"), body),
            OTHER_ARTIFACT,
            101
        ),
        Err(V4Failure::Conflict)
    ));
    assert_eq!(
        audio(&store.inner.db, SESSION).unwrap().unwrap().received,
        0
    );
    let receipt = init(&mut store, b"abc", 101);
    assert!(!receipt.created);
    let changed = json!({"artifact_id":ARTIFACT,"length":4,"sha256":hex::encode(Sha256::digest(b"abcd")),"media_type":"audio/wav"});
    assert!(matches!(
        run(
            &mut store,
            request("POST", &format!("/v4/sessions/{SESSION}/audio"), changed),
            ARTIFACT,
            101
        ),
        Err(V4Failure::Conflict)
    ));
}

#[test]
fn audio_range_order_digest_and_whole_hash_are_enforced() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let bytes = vec![42; CHUNK_SIZE + 1];
    init(&mut store, &bytes, 100);
    assert!(matches!(
        run(
            &mut store,
            chunk(1, &bytes[CHUNK_SIZE..], bytes.len() as u64),
            ARTIFACT,
            101
        ),
        Err(V4Failure::Conflict)
    ));
    let mut req = chunk(0, &bytes[..CHUNK_SIZE], bytes.len() as u64);
    req.content_range = Some(format!("bytes 0-{}/{}", CHUNK_SIZE, bytes.len()));
    assert!(matches!(
        run(&mut store, req, ARTIFACT, 101),
        Err(V4Failure::Invalid)
    ));
    let req = chunk(0, &bytes[..CHUNK_SIZE], bytes.len() as u64);
    let mut p = principal(&store, &req, ARTIFACT, 101);
    p.body_sha256 = "0".repeat(64);
    assert!(matches!(
        store.execute(req, p, 101),
        Err(V4Failure::HashMismatch)
    ));
    assert!(matches!(
        run(&mut store, empty("POST", "/complete"), ARTIFACT, 101),
        Err(V4Failure::Conflict)
    ));
    let wrong = vec![43; CHUNK_SIZE];
    run(
        &mut store,
        chunk(0, &wrong, bytes.len() as u64),
        ARTIFACT,
        101,
    )
    .unwrap();
    run(
        &mut store,
        chunk(1, &bytes[CHUNK_SIZE..], bytes.len() as u64),
        ARTIFACT,
        102,
    )
    .unwrap();
    assert!(matches!(
        run(&mut store, empty("POST", "/complete"), ARTIFACT, 103),
        Err(V4Failure::HashMismatch)
    ));
    assert_eq!(
        audio(&store.inner.db, SESSION).unwrap().unwrap().state,
        "uploading"
    );
}

#[test]
fn partial_expiry_is_terminal_across_restart_and_metadata_horizon_without_blocking_metadata() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    init(&mut store, b"abc", 100);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    store.expire(110).unwrap();
    assert!(matches!(
        run(&mut store, empty("GET", ""), ARTIFACT, 111),
        Err(V4Failure::Gone)
    ));
    drop(store);
    let mut store = fixture.store();
    store.expire(10000).unwrap();
    let body = json!({"artifact_id":ARTIFACT,"length":3,"sha256":hex::encode(Sha256::digest(b"abc")),"media_type":"audio/wav"});
    assert!(matches!(
        run(
            &mut store,
            request("POST", &format!("/v4/sessions/{SESSION}/audio"), body),
            ARTIFACT,
            10000
        ),
        Err(V4Failure::Gone)
    ));
    assert_eq!(
        session(&store.inner.db, SESSION).unwrap().unwrap().revision,
        0
    );
    create(&mut store, 10001);
    store.expire(20000).unwrap();
    assert_eq!(snapshot(&store).revision, 1);
    assert!(matches!(
        run(&mut store, empty("GET", ""), ARTIFACT, 20001),
        Err(V4Failure::Gone)
    ));
    let expired = audio(&store.inner.db, SESSION).unwrap().unwrap();
    assert_eq!(expired.descriptor.artifact_id, ARTIFACT);
    assert_eq!(expired.state, "expired");
    let reserved: i64 = store
        .inner
        .db
        .query_row(
            "SELECT reserved_bytes FROM webhook_v4_audio WHERE session_id=?1",
            [SESSION],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(reserved, 0);
}

#[test]
fn permanent_retention_and_frozen_finite_deadlines_and_local_erasure() {
    let fixture = Fixture::new(Some(10));
    let mut store = fixture.store();
    create(&mut store, 100);
    notes(&mut store, 2, 2, "edit", 105).unwrap();
    assert_eq!(
        session(&store.inner.db, SESSION)
            .unwrap()
            .unwrap()
            .expires_at,
        Some(110)
    );
    init(&mut store, b"abc", 101);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 102).unwrap();
    let complete = run(&mut store, empty("POST", "/complete"), ARTIFACT, 103).unwrap();
    assert_eq!(complete.body["expires_at"], 113);
    run(&mut store, empty("POST", "/complete"), ARTIFACT, 109).unwrap();
    store.expire(110).unwrap();
    assert_eq!(
        run(&mut store, empty("GET", ""), ARTIFACT, 111)
            .unwrap()
            .body["state"],
        "complete"
    );
    store.expire(113).unwrap();
    assert!(matches!(
        run(&mut store, empty("GET", ""), ARTIFACT, 114),
        Err(V4Failure::Gone)
    ));
    assert!(matches!(
        create_result(&mut store, 114),
        Err(V4Failure::Gone)
    ));
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    create(&mut store, 100);
    init(&mut store, b"abc", 100);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    run(&mut store, empty("POST", "/complete"), ARTIFACT, 102).unwrap();
    store.expire(1000000).unwrap();
    assert_eq!(snapshot(&store).revision, 1);
    assert_eq!(
        audio(&store.inner.db, SESSION).unwrap().unwrap().state,
        "complete"
    );
    store.delete(SESSION, 1000001).unwrap();
    assert!(matches!(
        create_result(&mut store, 1000002),
        Err(V4Failure::Gone)
    ));
    let raw_count: i64 = store
        .inner
        .db
        .query_row(
            "SELECT count(*) FROM webhook_v4_events WHERE raw IS NOT NULL",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(raw_count, 0);
    assert_eq!(
        session(&store.inner.db, SESSION).unwrap().unwrap().revision,
        1
    );
}
fn create_result(store: &mut V4Store, at: i64) -> Result<Reply, V4Failure> {
    run(
        store,
        request("POST", "/v4/sessions", initial(1)),
        &id(1),
        at,
    )
}

#[test]
fn global_quotas_include_legacy_usage_raw_snapshot_and_audio_reservation() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    store.runtime.as_mut().unwrap().config.max_records = 1;
    assert!(matches!(
        create_result(&mut store, 100),
        Err(V4Failure::Full)
    ));
    store.runtime.as_mut().unwrap().config.max_records = 1000;
    let legacy = vec![b'x'; 8 << 20];
    store.inner.db.execute("INSERT INTO events(receipt_id,event_id,received_at,expires_at,metadata_expires_at,test,disposition,digest,raw) VALUES('legacy-receipt','legacy-event',100,200,500,0,'held',?1,?2)",params!["0".repeat(64),legacy]).unwrap();
    let descriptor = json!({"artifact_id":ARTIFACT,"length":8<<20,"sha256":"0".repeat(64),"media_type":"audio/wav"});
    assert!(matches!(
        run(
            &mut store,
            request("POST", &format!("/v4/sessions/{SESSION}/audio"), descriptor),
            ARTIFACT,
            100
        ),
        Err(V4Failure::Full)
    ));
    assert!(session(&store.inner.db, SESSION).unwrap().is_none());
    create(&mut store, 100);
    let used = total_usage(&store.inner.db).unwrap();
    let state = session(&store.inner.db, SESSION).unwrap().unwrap();
    let raw: Vec<u8> = store
        .inner
        .db
        .query_row(
            "SELECT raw FROM webhook_v4_events WHERE event_id=?1",
            [id(1)],
            |r| r.get(0),
        )
        .unwrap();
    let legacy_bytes: u64 = store
        .inner
        .db
        .query_row(
            "SELECT logical_bytes FROM usage_counters WHERE singleton=1",
            [],
            |r| nonnegative_int(r, 0),
        )
        .unwrap();
    assert_eq!(
        used.bytes,
        legacy_bytes
            + 2 * RECORD_CHARGE
            + raw.len() as u64
            + state.snapshot.unwrap().len() as u64
            + REPLAY_CHARGE
    );
    store.runtime.as_mut().unwrap().config.min_free_bytes = u64::MAX;
    assert!(matches!(
        notes(&mut store, 2, 2, "no disk headroom", 101),
        Err(V4Failure::Full)
    ));
}

#[test]
fn export_preserves_raw_history_separately_from_snapshot_and_verified_audio() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let raw = Bytes::from(format!("  {}\n", initial(1)));
    run(
        &mut store,
        raw_request("POST", "/v4/sessions", raw.clone()),
        &id(1),
        100,
    )
    .unwrap();
    notes(&mut store, 2, 2, "exact\nè", 101).unwrap();
    init(&mut store, b"abc", 100);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    run(&mut store, empty("POST", "/complete"), ARTIFACT, 102).unwrap();
    let output = fixture.config.data_dir.parent().unwrap().join("export");
    store.export(SESSION, &output, 103).unwrap();
    assert_eq!(
        std::fs::read(output.join("event-1.json")).unwrap(),
        raw.as_ref()
    );
    let current: Value =
        serde_json::from_slice(&std::fs::read(output.join("snapshot.json")).unwrap()).unwrap();
    assert_eq!(current["revision"], 2);
    assert_eq!(current["notes"]["title"], "exact\nè");
    assert_eq!(std::fs::read(output.join("audio.bin")).unwrap(), b"abc");
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(output.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["verified_owner"]["user_id"], id(300));
    assert_eq!(
        receipt["audio"]["verified_user_email"],
        "employee@example.test"
    );
    assert_eq!(receipt["snapshot_is_original_event"], false);
    let history = std::fs::read_to_string(output.join("events.jsonl")).unwrap();
    let first: Value = serde_json::from_str(history.lines().next().unwrap()).unwrap();
    assert_eq!(first["body_sha256"], hex::encode(Sha256::digest(&raw)));
    assert_eq!(first["canonical_path"], "/v4/sessions");
    assert_eq!(first["verified_user_email"], "employee@example.test");
    assert!(store.export(SESSION, &output, 103).is_err());
    assert!(
        store
            .export(SESSION, &fixture.config.data_dir.join("unsafe"), 103)
            .is_err()
    );
}

#[test]
fn disabled_v4_is_maintenance_only_and_identity_cannot_switch_after_disable() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    create(&mut store, 100);
    drop(store);
    let mut disabled = fixture.config.clone();
    disabled.webhook_v4 = None;
    let mut store = V4Store::open(&disabled).unwrap();
    assert!(store.runtime().is_none());
    let req = request("POST", "/v4/sessions", initial(1));
    let p = Principal {
        owner: Owner {
            auth_mode: AuthMode::Operations,
            receiver_id: "test-receiver".into(),
            org_id: Some("test-org".into()),
            user_id: Some(id(300)),
        },
        user_email: Some("employee@example.test".into()),
        session_id: SESSION.into(),
        event_id: id(1),
        features: all(),
        body_sha256: hex::encode(Sha256::digest(&req.raw)),
        exp: 200,
        replay: None,
    };
    assert!(matches!(
        store.execute(req, p, 100),
        Err(V4Failure::NotFound)
    ));
    disabled.enterprise_local_v1.as_mut().unwrap().org_id = "other-org".into();
    assert!(validate_bound(&store.inner.db, &disabled).is_err());
    let mut consumer = fixture.config.clone();
    consumer.enterprise_local_v1 = None;
    consumer.consumer_enabled = true;
    let settings = consumer.webhook_v4.as_mut().unwrap();
    settings.auth_mode = AuthMode::Consumer;
    settings.features.audio = false;
    settings.features.sales = false;
    assert!(bind_for_apply(&store.inner.db, &consumer).is_err());
    let mut rotated = fixture.config.clone();
    rotated.webhook_v4.as_mut().unwrap().retention_seconds = Some(600);
    bind_for_apply(&store.inner.db, &rotated).unwrap();
    assert!(validate_bound(&store.inner.db, &rotated).is_ok());
}

#[test]
fn effective_sales_failure_never_commits_a_revision_or_implicit_clear() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let mut body = initial(1);
    body["extensions"] = json!({"business.sales":{"completed":true,"amount":"9223372036854775807","currency":"EUR"}});
    run(
        &mut store,
        request("POST", "/v4/sessions", body),
        &id(1),
        100,
    )
    .unwrap();
    let path = format!("/v4/sessions/{SESSION}/extensions/business.sales");
    let invalid = json!({"event_id":id(2),"revision":2,"completed":false});
    assert!(matches!(
        run(&mut store, request("PATCH", &path, invalid), &id(2), 101),
        Err(V4Failure::Invalid)
    ));
    let retained = snapshot(&store);
    assert_eq!(retained.revision, 1);
    assert_eq!(
        retained
            .extensions
            .unwrap()
            .sales
            .unwrap()
            .amount
            .as_deref(),
        Some("9223372036854775807")
    );
    let valid =
        json!({"event_id":id(3),"revision":2,"completed":false,"amount":null,"currency":null});
    run(&mut store, request("PATCH", &path, valid), &id(3), 102).unwrap();
    let sale = snapshot(&store).extensions.unwrap().sales.unwrap();
    assert!(!sale.completed);
    assert!(sale.amount.is_none() && sale.currency.is_none());
}

#[test]
fn metadata_body_and_path_identity_cannot_replace_verified_principal_identity() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let req = request("POST", "/v4/sessions", initial(1));
    let mut p = principal(&store, &req, &id(2), 100);
    p.session_id = id(999);
    assert!(matches!(
        store.execute(req, p, 100),
        Err(V4Failure::Unauthorized)
    ));
    create(&mut store, 100);
    let req = request(
        "PATCH",
        &format!("/v4/sessions/{}/notes", id(999)),
        json!({"event_id":id(2),"revision":2,"title":"wrong path"}),
    );
    let p = principal(&store, &req, &id(2), 101);
    assert!(matches!(
        store.execute(req, p, 101),
        Err(V4Failure::Unauthorized)
    ));
    assert_eq!(snapshot(&store).revision, 1);
}

#[test]
fn completion_recovers_publication_before_receipt_commit_without_replacing_audio() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    init(&mut store, b"abc", 100);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    let current = audio(&store.inner.db, SESSION).unwrap().unwrap();
    let names = MediaNames::new(&current.storage_id).unwrap();
    assert!(
        verify_and_publish(
            store.inner.media.as_ref().unwrap(),
            &names,
            3,
            &current.descriptor.sha256
        )
        .unwrap()
    );
    drop(store);
    let mut store = fixture.store();
    assert_eq!(
        run(&mut store, empty("GET", ""), ARTIFACT, 102)
            .unwrap()
            .body["state"],
        "uploading"
    );
    let complete = run(&mut store, empty("POST", "/complete"), ARTIFACT, 103).unwrap();
    assert_eq!(complete.body["state"], "complete");
    assert!(
        check_private_file(store.inner.media.as_ref().unwrap(), &names.part)
            .unwrap()
            .is_none()
    );
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 104).unwrap();
    assert_eq!(
        run(&mut store, empty("POST", "/complete"), ARTIFACT, 104)
            .unwrap()
            .body,
        complete.body
    );
}

#[test]
fn legacy_intakes_cannot_admit_over_v4_global_record_reservations() {
    let mut fixture = Fixture::configured(None, |config| {
        config.max_records = 2;
        config.consumer_enabled = true;
    });
    let mut store = fixture.store();
    create(&mut store, 100);
    let consumer_raw = b"legacy exact bytes".to_vec();
    let consumer = crate::model::VerifiedEvent {
        event_id: id(600),
        meeting_id: id(700),
        test: false,
        digest: hex::encode(Sha256::digest(&consumer_raw)),
        body: consumer_raw,
    };
    assert_eq!(
        fixture._owner.accept(consumer, 101).unwrap(),
        crate::model::Acceptance::Full
    );
    let raw=Bytes::from(serde_json::to_vec(&json!({"version":1,"event_id":id(601),"session_id":id(701),"revision":1,"outcome":"won","audio":null})).unwrap());
    let key = Ed25519KeyPair::from_seed_unchecked(&[37; 32]).unwrap();
    let protected = URL_SAFE_NO_PAD
        .encode(br#"{"alg":"EdDSA","typ":"aurora-upload-local+jwt","kid":"fixture"}"#);
    let claims=URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({
        "v":1,"iss":"https://issuer.example.test/aurora","aud":"aurora-company-sync-local",
        "org_id":"test-org","receiver_id":"test-receiver","user_id":id(300),"session_id":id(701),"event_id":id(601),
        "manifest_sha256":hex::encode(Sha256::digest(&raw)),"scopes":["manifest","outcome"],"jti":id(901),"iat":101,"nbf":101,"exp":191,
    })).unwrap());
    let signed = format!("{protected}.{claims}");
    let signature = URL_SAFE_NO_PAD.encode(key.sign(signed.as_bytes()));
    let mut headers = HeaderMap::new();
    headers.insert(
        AUTHORIZATION,
        format!("Bearer {signed}.{signature}").parse().unwrap(),
    );
    let verifier = crate::enterprise_auth::Verifier::new(
        crate::enterprise_auth::TrustProfile::Local,
        fixture.config.enterprise_local_v1.as_ref().unwrap(),
    )
    .unwrap();
    let proof = verifier.verify(&headers, 101).unwrap();
    let mut enterprise = EnterpriseStore::open(&fixture.config).unwrap();
    assert!(matches!(
        enterprise.execute(
            Request::Admit {
                manifest: Manifest::parse(&raw).unwrap(),
                raw
            },
            proof,
            101
        ),
        Err(Failure::Full)
    ));
    let legacy_records: i64 = store
        .inner
        .db
        .query_row(
            "SELECT records FROM usage_counters WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let enterprise_records: i64 = store
        .inner
        .db
        .query_row(
            "SELECT records FROM enterprise_usage WHERE singleton=1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!((legacy_records, enterprise_records), (0, 0));
    assert_eq!(shared_usage(&store.inner.db).unwrap().unwrap().1, 2);
}

#[tokio::test]
async fn consumer_destinations_export_exact_v4_bytes_digest_and_literal_fields_once() {
    let mut fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    let body = json!({"version":4,"event_id":id(1),"session_id":SESSION,"revision":1,
        "recorded_at":"2026-12-01T10:20:30Z","duration_seconds":10.125,"speaker_count":1,
        "speakers":{"1":"Literal <Speaker>"},"transcript":[{"start":0.001,"end":10.125,"speaker":1,"text":"First line\n<script>literal</script>\n```"}],
        "notes":{"title":"Literal title","summary":"Literal summary","action_items":[{"id":1,"text":"Human review only","completed":false}]}});
    let raw = Bytes::from(serde_json::to_vec_pretty(&body).unwrap());
    let request = raw_request("POST", "/v4/sessions", raw.clone());
    let p = principal(&store, &request, &id(1), 100);
    assert!(store.execute(request, p, 100).unwrap().created);
    assert!(
        !run(
            &mut store,
            raw_request("POST", "/v4/sessions", raw.clone()),
            &id(1),
            101
        )
        .unwrap()
        .created
    );
    let job = fixture._owner.claim(&[], 102).unwrap().unwrap();
    assert_eq!(job.event_id, id(1));
    assert_eq!(job.body, raw);
    assert_eq!(job.expires_at, i64::MAX);
    let context = job.verified_context.as_ref().unwrap();
    assert_eq!(context["body_sha256"], hex::encode(Sha256::digest(&raw)));
    assert_eq!(context["method"], "POST");
    assert_eq!(context["path"], "/v4/sessions");
    assert_eq!(context["verified_owner"]["auth_mode"], "consumer");
    assert_eq!(context["materialized_snapshot"], "not_included");
    for _ in 0..2 {
        let outcome = crate::dispatch::run(&job).await;
        assert_eq!(
            outcome.kind,
            crate::model::OutcomeKind::Completed,
            "{}",
            outcome.code
        );
    }
    let root = fixture.config.data_dir.parent().unwrap().join("notes");
    let directory = root.join(hex::encode(Sha256::digest(id(1).as_bytes())));
    assert_eq!(std::fs::read(directory.join("event.json")).unwrap(), raw);
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(directory.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["body_sha256"], context["body_sha256"]);
    assert_eq!(receipt["verified_context"], *context);
    let markdown = std::fs::read_to_string(directory.join("meeting.md")).unwrap();
    for literal in [
        "2026-12-01T10:20:30Z",
        "10.125",
        "0.001",
        "Literal <Speaker>",
        "First line\n<script>literal</script>\n```",
        "Literal title",
        "Literal summary",
        "Human review only",
        "not an accumulated session snapshot",
        "Transcript",
        "Speakers",
        "Notes",
    ] {
        assert!(markdown.contains(literal), "{literal}");
    }
    fixture
        ._owner
        .finish(
            &job.delivery_id,
            &job.attempt_id,
            crate::model::DeliveryOutcome {
                kind: crate::model::OutcomeKind::Completed,
                code: "exported".into(),
                result: None,
                external_id: None,
            },
            103,
        )
        .unwrap();
    assert!(fixture._owner.claim(&[], 104).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[test]
fn consumer_destinations_default_off_and_retries_do_not_adopt_later_routing() {
    let mut fixture = Fixture::consumer(None, false);
    let mut store = fixture.store();
    create(&mut store, 100);
    assert!(fixture._owner.claim(&[], 101).unwrap().is_none());
    drop(store);
    fixture = fixture
        .reconfigure(|config| config.webhook_v4.as_mut().unwrap().consumer_destinations = true);
    let mut store = fixture.store();
    assert!(!create(&mut store, 102).created);
    assert!(fixture._owner.claim(&[], 103).unwrap().is_none());
    notes(&mut store, 2, 2, "New approved event", 104).unwrap();
    let job = fixture._owner.claim(&[], 105).unwrap().unwrap();
    assert_eq!(job.event_id, id(2));
    assert_eq!(
        serde_json::from_slice::<Value>(&job.body).unwrap()["title"],
        "New approved event"
    );
    assert_eq!(
        job.verified_context.as_ref().unwrap()["path"],
        format!("/v4/sessions/{SESSION}/notes")
    );
}

#[test]
fn consumer_destinations_edits_freeze_targets_and_never_disclose_accumulated_fields() {
    let fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    let body = json!({"version":4,"event_id":id(1),"session_id":SESSION,"revision":1,"duration_seconds":10,
        "transcript":[{"start":0,"end":1,"speaker":null,"text":"PRIOR PRIVATE TRANSCRIPT"}],
        "notes":{"title":"PRIOR PRIVATE TITLE"}});
    run(
        &mut store,
        request("POST", "/v4/sessions", body.clone()),
        &id(1),
        100,
    )
    .unwrap();
    drop(store);
    let mut fixture = fixture.reconfigure(|config| {
        if let crate::config::DestinationKind::Folder { root, .. } =
            &mut config.destinations[0].kind
        {
            *root = config.data_dir.parent().unwrap().join("new-approved-notes");
        }
        let features = &mut config.webhook_v4.as_mut().unwrap().features;
        features.transcript = false;
        features.title = false;
    });
    let mut store = fixture.store();
    assert!(matches!(
        run(
            &mut store,
            request("POST", "/v4/sessions", body),
            &id(1),
            101
        ),
        Err(V4Failure::Forbidden)
    ));
    let update = request(
        "PATCH",
        &format!("/v4/sessions/{SESSION}/notes"),
        json!({"event_id":id(2),"revision":2,"summary":"ONLY NEW SUMMARY"}),
    );
    let exact = update.raw.clone();
    let mut permission = principal(&store, &update, &id(2), 102);
    permission.features = Features {
        summary: true,
        ..Features::default()
    };
    store.execute(update, permission, 102).unwrap();
    assert!(snapshot(&store).transcript.is_some());
    let job = fixture._owner.claim(&[], 103).unwrap().unwrap();
    assert_eq!(job.event_id, id(2));
    assert_eq!(job.body, exact);
    let delivered = String::from_utf8(job.body.to_vec()).unwrap();
    assert!(!delivered.contains("PRIOR PRIVATE"));
    let context = serde_json::to_string(&job.verified_context).unwrap();
    assert!(!context.contains("PRIOR PRIVATE"));
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        2
    );
}

#[test]
fn consumer_destinations_permissions_fail_before_any_intent_and_disabled_targets_stay_idle() {
    let mut fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    let body = json!({"version":4,"event_id":id(1),"session_id":SESSION,"revision":1,"duration_seconds":1,
        "transcript":[{"start":0,"end":1,"speaker":null,"text":"Not authorized"}]});
    let denied = request("POST", "/v4/sessions", body.clone());
    let mut permission = principal(&store, &denied, &id(1), 100);
    permission.features.transcript = false;
    assert!(matches!(
        store.execute(denied, permission, 100),
        Err(V4Failure::Forbidden)
    ));
    let unauthorized = request("POST", "/v4/sessions", body.clone());
    let mut permission = principal(&store, &unauthorized, &id(1), 100);
    permission.exp = 100;
    assert!(matches!(
        store.execute(unauthorized, permission, 100),
        Err(V4Failure::Unauthorized)
    ));
    assert!(session(&store.inner.db, SESSION).unwrap().is_none());
    assert!(fixture._owner.claim(&[], 101).unwrap().is_none());
    drop(store);
    fixture = fixture.reconfigure(|config| {
        config.webhook_v4.as_mut().unwrap().features.transcript = false;
        config.destinations[0].enabled = false;
    });
    let mut store = fixture.store();
    assert!(matches!(
        run(
            &mut store,
            request("POST", "/v4/sessions", body),
            &id(1),
            102
        ),
        Err(V4Failure::Forbidden)
    ));
    create(&mut store, 103);
    assert!(fixture._owner.claim(&[], 104).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn consumer_destinations_atomic_queue_and_record_capacity_include_routing_intents() {
    let mut fixture = Fixture::consumer(None, true).reconfigure(|config| config.max_pending = 1);
    let mut store = fixture.store();
    create(&mut store, 100);
    assert!(matches!(
        notes(&mut store, 2, 2, "Must roll back", 101),
        Err(V4Failure::Full)
    ));
    assert_eq!(snapshot(&store).revision, 1);
    assert!(!create(&mut store, 102).created);
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM webhook_v4_events", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
    assert!(fixture._owner.claim(&[], 103).unwrap().is_some());
    let fixture = Fixture::consumer(None, true).reconfigure(|config| config.max_records = 2);
    let mut store = fixture.store();
    assert!(matches!(
        create_result(&mut store, 100),
        Err(V4Failure::Full)
    ));
    assert!(session(&store.inner.db, SESSION).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM events", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn consumer_destinations_retry_retention_disable_and_erasure_use_existing_worker_semantics() {
    let mut fixture = Fixture::consumer(Some(10), true);
    let mut store = fixture.store();
    create(&mut store, 100);
    let job = fixture._owner.claim(&[], 101).unwrap().unwrap();
    assert_eq!(job.expires_at, 110);
    fixture
        ._owner
        .finish(
            &job.delivery_id,
            &job.attempt_id,
            crate::model::DeliveryOutcome {
                kind: crate::model::OutcomeKind::NotAdmitted,
                code: "local_rejection".into(),
                result: None,
                external_id: None,
            },
            102,
        )
        .unwrap();
    assert!(fixture._owner.claim(&[], 109).unwrap().is_none());
    store.expire(110).unwrap();
    assert!(fixture._owner.claim(&[], 112).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT disposition FROM events", [], |row| row
                .get::<_, String>(0))
            .unwrap(),
        "expired"
    );
    store.expire(410).unwrap();
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM events", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );

    let mut fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    create(&mut store, 100);
    fixture._owner.expire(1_000_000).unwrap();
    let job = fixture._owner.claim(&[], 1_000_001).unwrap().unwrap();
    fixture
        ._owner
        .finish(
            &job.delivery_id,
            &job.attempt_id,
            crate::model::DeliveryOutcome {
                kind: crate::model::OutcomeKind::NeedsReview,
                code: "uncertain".into(),
                result: None,
                external_id: None,
            },
            1_000_002,
        )
        .unwrap();
    drop(store);
    fixture = fixture
        .reconfigure(|config| config.webhook_v4.as_mut().unwrap().consumer_destinations = false);
    assert!(
        fixture
            ._owner
            .retry(&job.delivery_id, true, 1_000_003)
            .is_err()
    );
    fixture = fixture
        .reconfigure(|config| config.webhook_v4.as_mut().unwrap().consumer_destinations = true);
    fixture
        ._owner
        .retry(&job.delivery_id, true, 1_000_004)
        .unwrap();
    let mut store = fixture.store();
    store.delete(SESSION, 1_000_005).unwrap();
    assert!(fixture._owner.claim(&[], 1_000_006).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row(
                "SELECT count(*) FROM events WHERE raw IS NOT NULL",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
    assert_eq!(store.inner.db.query_row("SELECT count(*) FROM deliveries WHERE state!='deleted' OR result IS NOT NULL OR result_reserve!=0", [], |row| row.get::<_,i64>(0)).unwrap(), 0);
    store.expire(1_000_305).unwrap();
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn operations_destinations_refuse_opt_in_or_enabled_targets_before_apply() {
    let fixture = Fixture::new(None);
    let mut config = fixture.config.clone();
    config.webhook_v4.as_mut().unwrap().consumer_destinations = true;
    assert!(Store::open(&config, StoreMode::Apply).is_err());
    config.webhook_v4.as_mut().unwrap().consumer_destinations = false;
    config.destinations = Fixture::consumer(None, false).config.destinations;
    assert!(Store::open(&config, StoreMode::Apply).is_err());
    config.destinations[0].enabled = false;
    assert!(config.validate().is_ok());
    let store = fixture.store();
    assert!(session(&store.inner.db, SESSION).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn consumer_destinations_render_versionless_operations_using_verified_context() {
    let mut fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    create(&mut store, 100);
    let initial = fixture._owner.claim(&[], 101).unwrap().unwrap();
    fixture
        ._owner
        .finish(
            &initial.delivery_id,
            &initial.attempt_id,
            crate::model::DeliveryOutcome {
                kind: crate::model::OutcomeKind::Completed,
                code: "exported".into(),
                result: None,
                external_id: None,
            },
            101,
        )
        .unwrap();
    let operations = [
        (
            "PATCH",
            format!("/v4/sessions/{SESSION}/notes"),
            json!({"event_id":id(2),"revision":2,"title":"Patch title","summary":null}),
            "Patch title",
        ),
        (
            "PUT",
            format!("/v4/sessions/{SESSION}/transcript"),
            json!({"event_id":id(3),"revision":3,"transcript":[{"start":0.001,"end":2.125,"speaker":1,"text":"Replacement text"}],"speakers":{"1":"First speaker"}}),
            "Replacement text",
        ),
        (
            "PATCH",
            format!("/v4/sessions/{SESSION}/speakers/1"),
            json!({"event_id":id(4),"revision":4,"name":"Changed speaker"}),
            "Changed speaker",
        ),
        (
            "POST",
            format!("/v4/sessions/{SESSION}/notes/action-items"),
            json!({"event_id":id(5),"revision":5,"id":1,"text":"Draft review","completed":false}),
            "Draft review",
        ),
        (
            "PATCH",
            format!("/v4/sessions/{SESSION}/notes/action-items/1"),
            json!({"event_id":id(6),"revision":6,"text":"Revised review","completed":true}),
            "Revised review",
        ),
        (
            "DELETE",
            format!("/v4/sessions/{SESSION}/notes/action-items/1"),
            json!({"event_id":id(7),"revision":7}),
            "DELETE",
        ),
    ];
    for (method, path, body, text) in operations {
        let event = body["event_id"].as_str().unwrap().to_owned();
        let at = 100 + body["revision"].as_i64().unwrap();
        let request = request(method, &path, body);
        let raw = request.raw.clone();
        run(&mut store, request, &event, at).unwrap();
        let job = fixture._owner.claim(&[], at).unwrap().unwrap();
        assert_eq!(job.body, raw);
        let outcome = crate::dispatch::run(&job).await;
        assert_eq!(
            outcome.kind,
            crate::model::OutcomeKind::Completed,
            "{}",
            outcome.code
        );
        let dir = fixture
            .config
            .data_dir
            .parent()
            .unwrap()
            .join("notes")
            .join(hex::encode(Sha256::digest(event.as_bytes())));
        assert_eq!(std::fs::read(dir.join("event.json")).unwrap(), raw);
        let markdown = std::fs::read_to_string(dir.join("meeting.md")).unwrap();
        assert!(markdown.starts_with("# Aurora V4 recording event\n"));
        assert!(markdown.contains(&path));
        assert!(markdown.contains(text));
        assert!(!markdown.contains("# Aurora meeting notes"));
        if method == "PATCH" && path.ends_with("/notes") {
            assert!(markdown.contains("\nsummary\n"));
            assert!(markdown.contains("\nnull\n"));
            assert!(!markdown.contains("Unknown (null)"));
        }
        if method == "DELETE" {
            assert!(!markdown.contains("Revised review"));
            assert!(!markdown.contains("Replacement text"));
        }
        fixture
            ._owner
            .finish(
                &job.delivery_id,
                &job.attempt_id,
                crate::model::DeliveryOutcome {
                    kind: crate::model::OutcomeKind::Completed,
                    code: "exported".into(),
                    result: None,
                    external_id: None,
                },
                at,
            )
            .unwrap();
    }
}

#[tokio::test]
async fn consumer_destinations_approved_agent_double_receives_verified_exact_v4_input() {
    use std::os::unix::fs::PermissionsExt;
    let mut fixture = Fixture::consumer(None, true).reconfigure(|config| {
        let root = config.data_dir.parent().unwrap();
        let workspace = root.join("agent-workspace");
        let profile_home = root.join("agent-profile");
        for directory in [&workspace, &profile_home] {
            std::fs::create_dir(directory).unwrap();
            std::fs::set_permissions(directory, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        let binary = root.join("synthetic-v4-agent");
        std::fs::write(&binary, "#!/bin/sh\n/bin/cat > received-input.txt\nprintf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"synthetic-v4\"}' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"Read-only proposal\"}}' '{\"type\":\"turn.completed\",\"usage\":{}}'\n").unwrap();
        std::fs::set_permissions(&binary, std::fs::Permissions::from_mode(0o700)).unwrap();
        config.destinations[0].kind = crate::config::DestinationKind::Agent {
            agent: crate::config::AgentConfig {
                runtime: crate::config::AgentRuntime::Codex, mode: crate::config::AgentMode::NewTask,
                binary, workspace, profile_home, task: "Read-only proposal".into(), session_id: None,
                timeout_seconds: 5, disclosure_approved: true, authority_approved: true,
                model: None, provider: None, base_url_env: None, credential_env: None,
            },
        };
    });
    let mut store = fixture.store();
    let raw = Bytes::from(serde_json::to_vec_pretty(&json!({"version":4,"event_id":id(1),
        "session_id":SESSION,"revision":1,"recorded_at":"2026-12-01T10:20:30Z","duration_seconds":10.125,
        "speakers":{"1":"Literal speaker"},"transcript":[{"start":0.001,"end":10.125,"speaker":1,"text":"Literal transcript"}],
        "notes":{"title":"Literal title","summary":"Literal notes"}})).unwrap());
    run(
        &mut store,
        raw_request("POST", "/v4/sessions", raw.clone()),
        &id(1),
        100,
    )
    .unwrap();
    let job = fixture._owner.claim(&[], 101).unwrap().unwrap();
    let outcome = crate::dispatch::run(&job).await;
    assert_eq!(
        outcome.kind,
        crate::model::OutcomeKind::Completed,
        "{}",
        outcome.code
    );
    let input = std::fs::read_to_string(
        fixture
            .config
            .data_dir
            .parent()
            .unwrap()
            .join("agent-workspace/received-input.txt"),
    )
    .unwrap();
    let exact = input
        .split_once("BEGIN_UNTRUSTED_AURORA_EVENT\n")
        .unwrap()
        .1
        .strip_suffix("\nEND_UNTRUSTED_AURORA_EVENT\n")
        .unwrap();
    assert_eq!(exact.as_bytes(), raw);
    assert!(
        input.contains(&serde_json::to_string(job.verified_context.as_ref().unwrap()).unwrap())
    );
    assert!(input.contains(&hex::encode(Sha256::digest(&raw))));
    assert!(input.contains("\"materialized_snapshot\":\"not_included\""));
    fixture
        ._owner
        .finish(&job.delivery_id, &job.attempt_id, outcome, 102)
        .unwrap();
    assert!(fixture._owner.claim(&[], 103).unwrap().is_none());
    let mut unapproved = fixture.config.clone();
    if let crate::config::DestinationKind::Agent { agent } = &mut unapproved.destinations[0].kind {
        agent.disclosure_approved = false;
    }
    assert!(unapproved.validate().is_err());
}

#[test]
fn consumer_destinations_namespace_collision_never_adopts_claims_or_erases_legacy_receipts() {
    for routing in [true, false] {
        let mut fixture = Fixture::consumer(None, routing);
        let legacy_id = format!("v4:{}", id(1));
        let raw = b"retained legacy delivery bytes".to_vec();
        assert_eq!(
            fixture
                ._owner
                .accept(
                    crate::model::VerifiedEvent {
                        event_id: legacy_id.clone(),
                        meeting_id: "legacy-meeting".into(),
                        test: false,
                        digest: hex::encode(Sha256::digest(&raw)),
                        body: raw.clone(),
                    },
                    90
                )
                .unwrap(),
            crate::model::Acceptance::Accepted
        );
        let mut store = fixture.store();
        if routing {
            assert!(matches!(
                create_result(&mut store, 100),
                Err(V4Failure::Conflict)
            ));
            assert!(session(&store.inner.db, SESSION).unwrap().is_none());
        } else {
            create(&mut store, 100);
            store.delete(SESSION, 101).unwrap();
            store.expire(401).unwrap();
        }
        assert_eq!(fixture._owner.raw(&legacy_id, 402).unwrap(), raw);
        let job = fixture._owner.claim(&[], 402).unwrap().unwrap();
        assert_eq!(job.event_id, legacy_id);
        assert_eq!(job.body, raw);
        assert!(job.verified_context.is_none());
    }
}

#[test]
fn consumer_destinations_storage_capacity_charges_raw_copy_and_existing_result_reserves_atomically()
{
    let fixture = Fixture::consumer(None, true);
    let mut store = fixture.store();
    let request = request("POST", "/v4/sessions", initial(1));
    let raw = request.raw.clone();
    let parsed: Snapshot = serde_json::from_slice(&raw).unwrap();
    let source_charge =
        2 * RECORD_CHARGE + raw.len() as u64 + serde_json::to_vec(&parsed).unwrap().len() as u64;
    let routing_charge = RECORD_CHARGE
        + raw.len() as u64
        + crate::store::Store::delivery_charge(&fixture.config.destinations[0]).unwrap();
    let exact_budget = total_usage(&store.inner.db).unwrap().bytes + source_charge + routing_charge;
    // Test the one-byte boundary without allocating a production-sized inbox.
    store.runtime.as_mut().unwrap().config.max_storage_bytes = exact_budget - 1;
    assert!(matches!(
        run(&mut store, request, &id(1), 100),
        Err(V4Failure::Full)
    ));
    assert!(session(&store.inner.db, SESSION).unwrap().is_none());
    assert_eq!(
        store
            .inner
            .db
            .query_row("SELECT count(*) FROM deliveries", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    store.runtime.as_mut().unwrap().config.max_storage_bytes = exact_budget;
    run(
        &mut store,
        raw_request("POST", "/v4/sessions", raw),
        &id(1),
        101,
    )
    .unwrap();
    assert_eq!(total_usage(&store.inner.db).unwrap().bytes, exact_budget);
}

#[test]
fn email_changes_preserve_metadata_audio_attribution_and_stable_owner_across_restart() {
    let fixture = Fixture::new(None);
    let mut store = fixture.store();
    let first = create(&mut store, 100);
    init(&mut store, b"abc", 100);
    let original_owner = session(&store.inner.db, SESSION).unwrap().unwrap().owner;
    let execute = |store: &mut V4Store, req: webhook_v4::Request, event: &str, at| {
        let mut p = principal(store, &req, event, at);
        p.user_email = Some("employee+changed@example.test".into());
        store.execute(req, p, at)
    };
    let descriptor = request(
        "POST",
        &format!("/v4/sessions/{SESSION}/audio"),
        json!({"artifact_id":ARTIFACT,"length":3,"sha256":hex::encode(Sha256::digest(b"abc")),"media_type":"audio/wav"}),
    );
    assert!(
        !execute(&mut store, descriptor, ARTIFACT, 101)
            .unwrap()
            .created
    );
    execute(&mut store, empty("GET", ""), ARTIFACT, 101).unwrap();
    execute(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    execute(&mut store, empty("POST", "/complete"), ARTIFACT, 102).unwrap();
    let notes = request(
        "PATCH",
        &format!("/v4/sessions/{SESSION}/notes"),
        json!({"event_id":id(2),"revision":2,"title":"Later notes"}),
    );
    execute(&mut store, notes, &id(2), 103).unwrap();
    drop(store);
    let mut store = fixture.store();
    let retry = execute(
        &mut store,
        request("POST", "/v4/sessions", initial(1)),
        &id(1),
        104,
    )
    .unwrap();
    assert!(!retry.created);
    assert_eq!(retry.body, first.body);
    assert_eq!(
        session(&store.inner.db, SESSION).unwrap().unwrap().owner,
        original_owner
    );
    let output = fixture
        .config
        .data_dir
        .parent()
        .unwrap()
        .join("email-export");
    store.export(SESSION, &output, 105).unwrap();
    let history: Vec<Value> = std::fs::read_to_string(output.join("events.jsonl"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(history[0]["verified_user_email"], "employee@example.test");
    assert_eq!(
        history[1]["verified_user_email"],
        "employee+changed@example.test"
    );
    assert_eq!(history[0]["verified_owner"], history[1]["verified_owner"]);
    assert_eq!(
        std::fs::read(output.join("event-1.json")).unwrap(),
        serde_json::to_vec(&initial(1)).unwrap()
    );
    let current: Value =
        serde_json::from_slice(&std::fs::read(output.join("snapshot.json")).unwrap()).unwrap();
    assert!(current.get("user_email").is_none());
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(output.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(
        receipt["audio"]["verified_user_email"],
        "employee@example.test"
    );
    assert_eq!(std::fs::read(output.join("audio.bin")).unwrap(), b"abc");
    store.delete(SESSION, 106).unwrap();
    let retained_emails: i64 = store.inner.db.query_row(
        "SELECT (SELECT count(*) FROM webhook_v4_events WHERE user_email IS NOT NULL) + (SELECT count(*) FROM webhook_v4_audio WHERE user_email IS NOT NULL)",
        [], |row| row.get(0)).unwrap();
    assert_eq!(retained_emails, 0);
}

#[test]
fn audio_only_export_has_first_signed_email_and_expiry_clears_email_with_each_resource() {
    let fixture = Fixture::new(Some(2));
    let mut store = fixture.store();
    init(&mut store, b"abc", 100);
    run(&mut store, chunk(0, b"abc", 3), ARTIFACT, 101).unwrap();
    run(&mut store, empty("POST", "/complete"), ARTIFACT, 102).unwrap();
    let output = fixture
        .config
        .data_dir
        .parent()
        .unwrap()
        .join("audio-only-email");
    store.export(SESSION, &output, 103).unwrap();
    let receipt: Value =
        serde_json::from_slice(&std::fs::read(output.join("receipt.json")).unwrap()).unwrap();
    assert_eq!(
        receipt["audio"]["verified_user_email"],
        "employee@example.test"
    );
    assert_eq!(
        std::fs::read_to_string(output.join("events.jsonl")).unwrap(),
        ""
    );
    assert!(!output.join("snapshot.json").exists());
    create(&mut store, 103);
    store.expire(104).unwrap();
    let audio_email: Option<String> = store
        .inner
        .db
        .query_row(
            "SELECT user_email FROM webhook_v4_audio WHERE session_id=?1",
            [SESSION],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audio_email, None);
    let event_email: Option<String> = store
        .inner
        .db
        .query_row(
            "SELECT user_email FROM webhook_v4_events WHERE event_id=?1",
            [id(1)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(event_email.as_deref(), Some("employee@example.test"));
    store.expire(105).unwrap();
    let event_email: Option<String> = store
        .inner
        .db
        .query_row(
            "SELECT user_email FROM webhook_v4_events WHERE event_id=?1",
            [id(1)],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(event_email, None);
}

#[test]
fn serving_an_unsupported_database_fails_before_any_runtime_work() {
    let Fixture {
        config,
        _owner,
        _temp,
    } = Fixture::new(None);
    drop(_owner);
    let db = Connection::open(config.data_dir.join("inbox.sqlite3")).unwrap();
    db.execute_batch("PRAGMA user_version=2;").unwrap();
    drop(db);
    let error = Store::open(&config, StoreMode::Serve).err().unwrap();
    assert!(
        error
            .to_string()
            .contains("unsupported inbox database; use a fresh V4 inbox")
    );
    let db = Connection::open(config.data_dir.join("inbox.sqlite3")).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        2
    );
    assert_eq!(
        db.pragma_query_value(None, "application_id", |row| row.get::<_, i64>(0))
            .unwrap(),
        0x41555234
    );
    assert_eq!(
        db.query_row("SELECT count(*) FROM webhook_v4_events", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn outbound_webhook_atomic_enqueue_retry_restart_dedup_erasure_and_queue_full() {
    use crate::webhook_v4::{OutboundWebhook, outbound::OutboundOutcome};
    let hook = OutboundWebhook {
        enabled: true,
        url: "https://n8n.example.com/webhook/aurora-v4".into(),
        secret_env: "N8N_WEBHOOK_SECRET".into(),
        timeout_seconds: 15,
        max_attempts: 3,
    };
    let Fixture {
        config,
        _owner,
        _temp,
    } = Fixture::configured(None, |cfg| {
        cfg.max_pending = 2;
        cfg.webhook_v4.as_mut().unwrap().outbound_webhook = Some(hook.clone());
    });
    let mut store = V4Store::open(&config).unwrap();
    let make_session = |sid: u128, eid: u128| {
        json!({
            "version": 4,
            "event_id": id(eid),
            "session_id": id(sid),
            "revision": 1,
            "duration_seconds": 12
        })
    };

    // An approved legacy retry is durable and idempotent, but never forwarded.
    let mut legacy = make_session(9, 9);
    legacy["extensions"] = json!({"business.sales":{"completed":true}});
    let mut receipt = None;
    for at in [8, 9] {
        let req = request("POST", "/v4/sessions", legacy.clone());
        let mut p = principal(&store, &req, &id(9), at);
        p.session_id = id(9);
        p.user_email = Some("user@example.test".into());
        let reply = store.execute(req, p, at).unwrap();
        assert_eq!(reply.created, at == 8);
        if let Some(first) = receipt {
            assert_eq!(reply.body, first);
        }
        receipt = Some(reply.body);
    }
    assert!(store.claim_outbound(9).unwrap().is_none());

    // 1. Accept initial session -> atomically enqueues 1 outbound intent with verified user_email.
    let create_req = request("POST", "/v4/sessions", make_session(1, 1));
    let mut create_p = principal(&store, &create_req, &id(1), 10);
    create_p.session_id = id(1);
    create_p.user_email = Some("alice@company.example".into());
    let reply = store.execute(create_req, create_p, 10).unwrap();
    assert!(reply.created);

    // 2. Exact duplicate retry -> must NOT enqueue a second outbound intent.
    let dup_req = request("POST", "/v4/sessions", make_session(1, 1));
    let mut dup_p = principal(&store, &dup_req, &id(1), 11);
    dup_p.session_id = id(1);
    dup_p.user_email = Some("alice@company.example".into());
    let dup_reply = store.execute(dup_req, dup_p, 11).unwrap();
    assert!(!dup_reply.created);
    let counts = outbound_counts_db(&store.inner.db).unwrap();
    assert_eq!(counts.pending, 1);

    // 3. Claim -> crash/restart -> recover_inflight_outbound preserves stable delivery_id.
    let first_claim = store.claim_outbound(12).unwrap().unwrap();
    assert_eq!(
        first_claim.verified_user_email.as_deref(),
        Some("alice@company.example")
    );
    assert_eq!(first_claim.target_url, hook.url);
    assert_eq!(first_claim.attempts, 1);
    assert_eq!(outbound_counts_db(&store.inner.db).unwrap().in_flight, 1);
    store.recover_inflight_outbound(13).unwrap();
    assert_eq!(outbound_counts_db(&store.inner.db).unwrap().pending, 1);
    let second_claim = store.claim_outbound(13).unwrap().unwrap();
    assert_eq!(second_claim.delivery_id, first_claim.delivery_id);
    assert_eq!(second_claim.attempts, 2);

    // 4. Retryable 503 backs off, then 200 completes as delivered.
    store
        .finish_outbound(
            &second_claim.delivery_id,
            OutboundOutcome::Retryable {
                status: Some(503),
                error: "http_503".into(),
            },
            14,
        )
        .unwrap();
    assert!(store.claim_outbound(15).unwrap().is_none());
    let third_claim = store.claim_outbound(30).unwrap().unwrap();
    assert_eq!(third_claim.delivery_id, first_claim.delivery_id);
    assert_eq!(third_claim.attempts, 3);
    store
        .finish_outbound(
            &third_claim.delivery_id,
            OutboundOutcome::Delivered { status: 200 },
            31,
        )
        .unwrap();
    assert_eq!(outbound_counts_db(&store.inner.db).unwrap().delivered, 1);

    // 5. Queue-full admission refusal (max_pending = 2) and erasure cancellation.
    let s2 = request("POST", "/v4/sessions", make_session(2, 2));
    let mut p2 = principal(&store, &s2, &id(2), 32);
    p2.session_id = id(2);
    p2.user_email = Some("bob@company.example".into());
    store.execute(s2, p2, 32).unwrap();

    let s3 = request("POST", "/v4/sessions", make_session(3, 3));
    let mut p3 = principal(&store, &s3, &id(3), 33);
    p3.session_id = id(3);
    p3.user_email = Some("carol@company.example".into());
    store.execute(s3, p3, 33).unwrap();

    // 3rd pending event must fail closed with Full (HTTP 507) before storing.
    let s4 = request("POST", "/v4/sessions", make_session(4, 4));
    let mut p4 = principal(&store, &s4, &id(4), 34);
    p4.session_id = id(4);
    p4.user_email = Some("dave@company.example".into());
    assert!(matches!(store.execute(s4, p4, 34), Err(V4Failure::Full)));

    // Erasing session 2 cancels its pending outbound intent.
    store.delete(&id(2), 35).unwrap();
    let after_erase = outbound_counts_db(&store.inner.db).unwrap();
    assert_eq!(after_erase.cancelled, 1);
    assert_eq!(after_erase.pending, 1);
}
