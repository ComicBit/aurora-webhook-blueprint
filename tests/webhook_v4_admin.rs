use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Output},
};

fn run(root: &Path, config: &Value, args: &[&str]) -> Output {
    fs::write(
        root.join("config.json"),
        serde_json::to_vec(config).unwrap(),
    )
    .unwrap();
    Command::new(env!("CARGO_BIN_EXE_aurora-webhook"))
        .env_clear()
        .current_dir(root)
        .args(args)
        .output()
        .unwrap()
}
fn ok(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}
fn remove_v4_schema(db: &Connection) {
    db.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
    let names: Vec<String> = db
        .prepare("SELECT name FROM sqlite_master WHERE type='table' AND name GLOB 'webhook_v4_*'")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    for name in names {
        db.execute_batch(&format!("DROP TABLE \"{name}\";"))
            .unwrap();
    }
    db.execute_batch("PRAGMA user_version=3;").unwrap();
}
fn v4_config() -> Value {
    json!({"data_dir":"data","min_free_bytes":0,"webhook_v4":{"auth_mode":"consumer","max_artifact_bytes":8388608,"features":{"recording.transcript":true,"recording.audio":false,"notes.title":true,"notes.summary":true,"notes.action_items":true,"business.sales":false}}})
}

#[test]
fn offline_v4_upgrade_and_local_erasure_preserve_legacy_bytes_and_media() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let legacy = json!({"data_dir":"data","min_free_bytes":0});
    ok(run(&root, &legacy, &["apply", "--approve"]));
    let dbpath = root.join("data/inbox.sqlite3");
    let db = Connection::open(&dbpath).unwrap();
    remove_v4_schema(&db);
    let old = b"{\"synthetic\":\"retained legacy bytes\"}";
    let old_hash = hex::encode(Sha256::digest(old));
    db.execute("INSERT INTO events(receipt_id,event_id,meeting_id,received_at,expires_at,metadata_expires_at,test,disposition,digest,raw) VALUES('legacy-receipt','legacy-event','legacy-meeting',1,4000000000,4000000300,1,'held',?1,?2)",params![old_hash,old.as_slice()]).unwrap();
    let media = root.join("data/enterprise-media");
    fs::create_dir(&media).unwrap();
    fs::set_permissions(&media, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(media.join("legacy-held.bin"), b"synthetic protected media").unwrap();
    fs::set_permissions(
        media.join("legacy-held.bin"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    drop(db);
    let cfg = v4_config();
    let before = run(
        &root,
        &cfg,
        &[
            "v4-export",
            "30000000-0000-4000-8000-000000000001",
            "--output",
            "premature",
        ],
    );
    assert!(!before.status.success());
    assert!(String::from_utf8_lossy(&before.stderr).contains("offline schema upgrade"));
    let protected_backup = root.join("protected-backup");
    fs::create_dir(&protected_backup).unwrap();
    fs::set_permissions(&protected_backup, fs::Permissions::from_mode(0o700)).unwrap();
    ok(run(
        &root,
        &cfg,
        &["backup", "--output", "protected-backup/before.sqlite3"],
    ));
    let backup = Connection::open(protected_backup.join("before.sqlite3")).unwrap();
    assert_eq!(
        backup
            .pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        3
    );
    drop(backup);
    ok(run(&root, &cfg, &["apply", "--approve"]));
    let db = Connection::open(&dbpath).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |r| r.get::<_, i64>(0))
            .unwrap(),
        5
    );
    let preserved: (Vec<u8>, String) = db
        .query_row(
            "SELECT raw,digest FROM events WHERE event_id='legacy-event'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(preserved, (old.to_vec(), old_hash));
    assert_eq!(
        fs::read(media.join("legacy-held.bin")).unwrap(),
        b"synthetic protected media"
    );
    let raw = include_bytes!("../fixtures/webhook-v4/session.json");
    let snapshot: Value = serde_json::from_slice(raw).unwrap();
    let session = snapshot["session_id"].as_str().unwrap();
    let event = snapshot["event_id"].as_str().unwrap();
    let local_id: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key='receiver_id'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let owner = serde_json::to_string(
        &json!({"auth_mode":"consumer","receiver_id":local_id,"org_id":null,"user_id":null}),
    )
    .unwrap();
    db.execute("INSERT INTO webhook_v4_sessions(session_id,owner,latest_revision,snapshot,state,admitted_at,completed_at) VALUES(?1,?2,1,?3,'live',1,1)",params![session,owner,raw.as_slice()]).unwrap();
    db.execute("INSERT INTO webhook_v4_events(event_id,session_id,revision,owner,body_sha256,method,path,raw,received_at) VALUES(?1,?2,1,?3,?4,'POST','/v4/sessions',?5,1)",params![event,session,owner,hex::encode(Sha256::digest(raw)),raw.as_slice()]).unwrap();
    drop(db);
    ok(run(
        &root,
        &cfg,
        &["v4-export", session, "--output", "captured"],
    ));
    assert_eq!(fs::read(root.join("captured/event-1.json")).unwrap(), raw);
    let exported: Value =
        serde_json::from_slice(&fs::read(root.join("captured/snapshot.json")).unwrap()).unwrap();
    assert_eq!(exported, snapshot);
    assert!(!run(&root, &cfg, &["v4-delete", session]).status.success());
    let db = Connection::open(&dbpath).unwrap();
    assert!(
        db.query_row(
            "SELECT snapshot IS NOT NULL FROM webhook_v4_sessions WHERE session_id=?1",
            [session],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    drop(db);
    ok(run(&root, &cfg, &["v4-delete", session, "--approve"]));
    let db = Connection::open(&dbpath).unwrap();
    assert!(
        db.query_row(
            "SELECT snapshot IS NULL FROM webhook_v4_sessions WHERE session_id=?1",
            [session],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    assert!(
        db.query_row(
            "SELECT raw IS NULL FROM webhook_v4_events WHERE event_id=?1",
            [event],
            |r| r.get::<_, bool>(0)
        )
        .unwrap()
    );
    assert_eq!(
        db.query_row(
            "SELECT raw FROM events WHERE event_id='legacy-event'",
            [],
            |r| r.get::<_, Vec<u8>>(0)
        )
        .unwrap(),
        old
    );
    drop(db);
    assert_eq!(
        fs::read(media.join("legacy-held.bin")).unwrap(),
        b"synthetic protected media"
    );
    assert!(
        !run(&root, &cfg, &["v4-export", session, "--output", "erased"])
            .status
            .success()
    );
}

struct Running(std::process::Child);
impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[tokio::test]
async fn normal_binary_mounts_v4_without_enabling_the_legacy_consumer_route() {
    use base64::{Engine, engine::general_purpose::STANDARD};
    use hmac::{Hmac, Mac};
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mut cfg = v4_config();
    cfg["consumer_enabled"] = json!(false);
    cfg["listen"] = json!(format!("127.0.0.1:{port}"));
    ok(run(&root, &cfg, &["apply", "--approve"]));
    let key = [19u8; 32];
    let bearer = "synthetic-v4-binary-test-bearer-00000001";
    let server = Running(
        Command::new(env!("CARGO_BIN_EXE_aurora-webhook"))
            .env_clear()
            .env("AURORA_WEBHOOK_SECRET", STANDARD.encode(key))
            .env("AURORA_BEARER_TOKEN", bearer)
            .current_dir(&root)
            .arg("serve")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let base = format!("http://127.0.0.1:{port}");
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(2))
        .build()
        .unwrap();
    let mut ready = false;
    for _ in 0..100 {
        if client
            .get(format!("{base}/healthz"))
            .send()
            .await
            .is_ok_and(|r| r.status().is_success())
        {
            ready = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    assert!(ready, "owned synthetic receiver did not become ready");
    let raw = include_bytes!("../fixtures/webhook-v4/session.json");
    let event = "40000000-0000-4000-8000-000000000001";
    let send = |path: &str, body: &[u8]| {
        let timestamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs()
            .to_string();
        let digest = hex::encode(Sha256::digest(body));
        let preimage = format!("aurora-webhook-v4\nPOST\n{path}\n{digest}\n{event}\n{timestamp}");
        let mut mac = Hmac::<Sha256>::new_from_slice(&key).unwrap();
        mac.update(preimage.as_bytes());
        let mut request = client
            .post(format!("{base}{path}"))
            .header("authorization", format!("Bearer {bearer}"))
            .header("webhook-id", event)
            .header("webhook-timestamp", timestamp)
            .header(
                "webhook-signature",
                format!("v4,{}", STANDARD.encode(mac.finalize().into_bytes())),
            );
        if !body.is_empty() {
            request = request.header("content-type", "application/json");
        }
        request.body(body.to_vec()).send()
    };
    let check = send("/v4/check", b"").await.unwrap();
    assert_eq!(check.status(), 200);
    let check: Value = check.json().await.unwrap();
    assert_eq!(check["version"], 4);
    assert_eq!(check["auth_mode"], "consumer");
    let response = send("/v4/sessions", raw).await.unwrap();
    assert_eq!(response.status(), 201);
    let receipt: Value = response.json().await.unwrap();
    assert_eq!(receipt["body_sha256"], hex::encode(Sha256::digest(raw)));
    let duplicate = send("/v4/sessions", raw).await.unwrap();
    assert_eq!(duplicate.status(), 200);
    assert_eq!(duplicate.json::<Value>().await.unwrap(), receipt);
    assert_eq!(send("/webhooks/aurora", raw).await.unwrap().status(), 404);
    drop(server);
    ok(run(
        &root,
        &cfg,
        &[
            "v4-export",
            "30000000-0000-4000-8000-000000000001",
            "--output",
            "normal-binary-export",
        ],
    ));
    assert_eq!(
        fs::read(root.join("normal-binary-export/event-1.json")).unwrap(),
        raw
    );
}

#[test]
fn offline_email_upgrade_preserves_existing_bytes_and_never_backfills_identity() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
    let cfg = v4_config();
    ok(run(&root, &cfg, &["apply", "--approve"]));
    let dbpath = root.join("data/inbox.sqlite3");
    let db = Connection::open(&dbpath).unwrap();
    let raw = include_bytes!("../fixtures/webhook-v4/session.json");
    let snapshot: Value = serde_json::from_slice(raw).unwrap();
    let session = snapshot["session_id"].as_str().unwrap();
    let event = snapshot["event_id"].as_str().unwrap();
    let receiver: String = db
        .query_row(
            "SELECT value FROM metadata WHERE key='receiver_id'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let owner = serde_json::to_string(
        &json!({"auth_mode":"consumer","receiver_id":receiver,"org_id":null,"user_id":null}),
    )
    .unwrap();
    db.execute("INSERT INTO webhook_v4_sessions(session_id,owner,latest_revision,snapshot,state,admitted_at,completed_at) VALUES(?1,?2,1,?3,'live',1,1)",
        params![session,owner,raw.as_slice()]).unwrap();
    db.execute("INSERT INTO webhook_v4_events(event_id,session_id,revision,owner,body_sha256,method,path,raw,received_at) VALUES(?1,?2,1,?3,?4,'POST','/v4/sessions',?5,1)",
        params![event,session,owner,hex::encode(Sha256::digest(raw)),raw.as_slice()]).unwrap();
    db.execute("INSERT INTO webhook_v4_audio(session_id,artifact_id,length,sha256,media_type,storage_id,reserved_bytes,state,admitted_at,expires_at) VALUES(?1,'60000000-0000-4000-8000-000000000001',3,?2,'audio/wav','00000000000000000000000000000001',3,'uploading',1,9223372036854775807)",
        params![session,hex::encode(Sha256::digest(b"abc"))]).unwrap();
    db.execute_batch(
        "DROP TRIGGER webhook_v4_event_email; DROP TRIGGER webhook_v4_audio_email;
        ALTER TABLE webhook_v4_events DROP COLUMN user_email;
        ALTER TABLE webhook_v4_audio DROP COLUMN user_email; PRAGMA user_version=4;",
    )
    .unwrap();
    let media = root.join("data/enterprise-media");
    fs::create_dir_all(&media).unwrap();
    fs::set_permissions(&media, fs::Permissions::from_mode(0o700)).unwrap();
    fs::write(
        media.join("protected-history.bin"),
        b"synthetic untouched media",
    )
    .unwrap();
    fs::set_permissions(
        media.join("protected-history.bin"),
        fs::Permissions::from_mode(0o600),
    )
    .unwrap();
    drop(db);
    let refused = run(
        &root,
        &cfg,
        &["v4-export", session, "--output", "before-upgrade"],
    );
    assert!(!refused.status.success());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("offline attribution upgrade"));
    ok(run(&root, &cfg, &["backup", "--output", "before.sqlite3"]));
    let backup = Connection::open(root.join("before.sqlite3")).unwrap();
    assert_eq!(
        backup
            .pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        4
    );
    drop(backup);
    ok(run(&root, &cfg, &["apply", "--approve"]));
    let db = Connection::open(&dbpath).unwrap();
    assert_eq!(
        db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
            .unwrap(),
        5
    );
    let preserved: (Vec<u8>, Option<String>, String) = db
        .query_row(
            "SELECT raw,user_email,owner FROM webhook_v4_events WHERE event_id=?1",
            [event],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .unwrap();
    assert_eq!(preserved, (raw.to_vec(), None, owner));
    let audio_email: Option<String> = db
        .query_row(
            "SELECT user_email FROM webhook_v4_audio WHERE session_id=?1",
            [session],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(audio_email, None);
    assert!(
        db.execute(
            "UPDATE webhook_v4_events SET user_email='invented@example.test' WHERE event_id=?1",
            [event]
        )
        .is_err()
    );
    drop(db);
    ok(run(
        &root,
        &cfg,
        &["v4-export", session, "--output", "after-upgrade"],
    ));
    assert_eq!(
        fs::read(root.join("after-upgrade/event-1.json")).unwrap(),
        raw
    );
    let ledger = fs::read_to_string(root.join("after-upgrade/events.jsonl")).unwrap();
    let retained: Value = serde_json::from_str(ledger.lines().next().unwrap()).unwrap();
    assert!(retained["verified_user_email"].is_null());
    assert_eq!(
        fs::read(media.join("protected-history.bin")).unwrap(),
        b"synthetic untouched media"
    );
}
