use rusqlite::{Connection, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::PathBuf,
    process::{Command, Output},
};

const EVENT: &str = "40000000-0000-4000-8000-000000000001";
const SESSION: &str = "30000000-0000-4000-8000-000000000001";
const EMPLOYEE: &str = "20000000-0000-4000-8000-000000000001";
const STORAGE: &str = "00000000000000000000000000000001";
const MANIFEST: &[u8] = include_bytes!("../fixtures/enterprise-local/manifest.json");

struct Inbox {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Inbox {
    fn v2() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let inbox = Self { _temp: temp, root };
        inbox.configure(false);
        succeeded(inbox.run(&["apply", "--approve"]));
        let db = inbox.connect();
        db.execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        let tables: Vec<String> = db
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name GLOB 'webhook_v4_*'",
            )
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        for table in tables {
            db.execute_batch(&format!("DROP TABLE \"{table}\";"))
                .unwrap();
        }
        db.execute_batch("DROP TABLE enterprise_identity; PRAGMA user_version=2;")
            .unwrap();
        inbox
    }

    fn configure(&self, local_enabled: bool) {
        let mut config = json!({"data_dir": "data"});
        if local_enabled {
            let sample: Value =
                serde_json::from_str(include_str!("../fixtures/enterprise-local/config.json"))
                    .unwrap();
            config["enterprise_local_v1"] = sample["enterprise_local_v1"].clone();
        }
        fs::write(
            self.root.join("config.json"),
            serde_json::to_vec(&config).unwrap(),
        )
        .unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aurora-webhook"))
            .env_clear()
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }

    fn connect(&self) -> Connection {
        let db = Connection::open(self.root.join("data/inbox.sqlite3")).unwrap();
        db.execute_batch("PRAGMA foreign_keys=ON; PRAGMA recursive_triggers=ON;")
            .unwrap();
        db
    }

    fn media(&self) -> PathBuf {
        let directory = self.root.join("data/enterprise-media");
        fs::create_dir(&directory).unwrap();
        fs::set_permissions(&directory, fs::Permissions::from_mode(0o700)).unwrap();
        directory
    }
}

fn succeeded(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn failed_with(output: Output, phrases: &[&str]) {
    assert!(!output.status.success());
    assert!(
        output.stdout.is_empty(),
        "failed command reported success output"
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    for phrase in phrases {
        assert!(stderr.contains(phrase), "expected {phrase:?} in {stderr:?}");
    }
}

fn session(db: &Connection) {
    db.execute(
        "INSERT INTO enterprise_sessions VALUES ('fixture-org','fixture-receiver',?1,?2,1)",
        [SESSION, EMPLOYEE],
    )
    .unwrap();
}

#[test]
fn legacy_v2_expire_requires_upgrade_before_mutating_either_inbox() {
    let inbox = Inbox::v2();
    let part = inbox.media().join(format!("{STORAGE}.part"));
    fs::write(&part, b"partial").unwrap();
    fs::set_permissions(&part, fs::Permissions::from_mode(0o600)).unwrap();
    let db = inbox.connect();
    session(&db);
    db.execute_batch(
        "INSERT INTO events(receipt_id,event_id,received_at,expires_at,metadata_expires_at,test,disposition,digest,raw)
         VALUES ('legacy-receipt','consumer',unixepoch()-2,unixepoch()-1,unixepoch()+3600,0,'received','fixture',x'0102');",
    ).unwrap();
    db.execute(
        "INSERT INTO enterprise_receipts(event_id,org_id,receiver_id,session_id,revision,manifest_sha256,manifest,storage_id,artifact_id,audio_sha256,audio_length,received_bytes,state,admitted_at,expires_at,purge_at,completed_ttl,payload_bytes)
         VALUES (?1,'fixture-org','fixture-receiver',?2,1,?3,?4,?5,?6,?7,8,7,'uploading',unixepoch()-2,unixepoch()-1,unixepoch()+3600,3600,length(?4)+8)",
        params![EVENT, SESSION, hex::encode(Sha256::digest(MANIFEST)), MANIFEST, STORAGE, EVENT, "a".repeat(64)],
    ).unwrap();
    drop(db);

    failed_with(
        inbox.run(&["expire"]),
        &["schema v2", "backup", "apply --approve"],
    );
    let db = inbox.connect();
    let snapshot = |db: &Connection| {
        db.query_row(
        "SELECT (SELECT raw FROM events WHERE event_id='consumer'), (SELECT state FROM enterprise_receipts WHERE event_id=?1)",
        [EVENT],
        |row| Ok((row.get::<_, Option<Vec<u8>>>(0)?, row.get::<_, String>(1)?)),
    ).unwrap()
    };
    assert_eq!(snapshot(&db), (Some(vec![1, 2]), "uploading".into()));
    assert_eq!(fs::read(&part).unwrap(), b"partial");
    drop(db);
    let backup_dir = inbox.root.join("backup");
    fs::create_dir(&backup_dir).unwrap();
    fs::set_permissions(&backup_dir, fs::Permissions::from_mode(0o700)).unwrap();
    succeeded(inbox.run(&["backup", "--output", "backup/inbox-v2.sqlite3"]));

    succeeded(inbox.run(&["apply", "--approve"]));
    succeeded(inbox.run(&["expire"]));
    assert_eq!(snapshot(&inbox.connect()), (None, "expired".into()));
    assert!(!part.exists());
}

#[test]
fn legacy_v2_export_requires_upgrade_instead_of_reporting_no_event() {
    let inbox = Inbox::v2();
    let db = inbox.connect();
    session(&db);
    db.execute(
        "INSERT INTO enterprise_receipts(event_id,org_id,receiver_id,session_id,revision,manifest_sha256,manifest,audio_length,state,admitted_at,completed_at,expires_at,purge_at,completed_ttl,payload_bytes)
         VALUES (?1,'fixture-org','fixture-receiver',?2,1,?3,?4,0,'complete',unixepoch(),unixepoch(),unixepoch()+3600,unixepoch()+7200,3600,length(?4))",
        params![EVENT, SESSION, hex::encode(Sha256::digest(MANIFEST)), MANIFEST],
    ).unwrap();
    drop(db);
    let args = ["enterprise-export", EVENT, "--output", "bundle"];
    failed_with(
        inbox.run(&args),
        &["schema v2", "backup", "apply --approve"],
    );
    assert!(!inbox.root.join("bundle").exists());

    succeeded(inbox.run(&["apply", "--approve"]));
    succeeded(inbox.run(&args));
    assert_eq!(
        fs::read(inbox.root.join("bundle/manifest.json")).unwrap(),
        MANIFEST
    );
    let receipt: Value =
        serde_json::from_slice(&fs::read(inbox.root.join("bundle/receipt.json")).unwrap()).unwrap();
    assert_eq!(receipt["user_id"], EMPLOYEE);
}

#[test]
fn legacy_v2_empty_media_directory_marks_prior_local_use_but_virgin_inbox_can_bind() {
    let used = Inbox::v2();
    let directory = used.media();
    assert!(directory.read_dir().unwrap().next().is_none());
    succeeded(used.run(&["apply", "--approve"]));
    used.configure(true);
    failed_with(
        used.run(&["apply", "--approve"]),
        &[
            "legacy Enterprise inbox identity cannot be determined",
            "fresh inbox",
        ],
    );

    let virgin = Inbox::v2();
    succeeded(virgin.run(&["apply", "--approve"]));
    virgin.configure(true);
    succeeded(virgin.run(&["apply", "--approve"]));
}
