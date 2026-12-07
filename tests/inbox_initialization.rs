use rusqlite::Connection;
use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};

const APPLICATION_ID: i64 = 0x41555234;
const UNSUPPORTED: &str = "unsupported inbox database; use a fresh V4 inbox";

struct Inbox {
    _temp: tempfile::TempDir,
    root: PathBuf,
}

impl Inbox {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(
            root.join("config.json"),
            br#"{"data_dir":"data","min_free_bytes":0}"#,
        )
        .unwrap();
        fs::create_dir(root.join("data")).unwrap();
        fs::set_permissions(root.join("data"), fs::Permissions::from_mode(0o700)).unwrap();
        Self { _temp: temp, root }
    }

    fn database(&self) -> PathBuf {
        self.root.join("data/inbox.sqlite3")
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_aurora-webhook"))
            .env_clear()
            .env(
                "AURORA_WEBHOOK_SECRET",
                "ExMTExMTExMTExMTExMTExMTExMTExMTExMTExMTExM=",
            )
            .env(
                "AURORA_BEARER_TOKEN",
                "synthetic-initialization-test-bearer-00000001",
            )
            .current_dir(&self.root)
            .args(args)
            .output()
            .unwrap()
    }

    fn tagged(&self, application_id: i64, version: i64, populated: bool) {
        let db = Connection::open(self.database()).unwrap();
        db.execute_batch(&format!(
            "PRAGMA application_id={application_id}; PRAGMA user_version={version};"
        ))
        .unwrap();
        if populated {
            db.execute_batch("CREATE TABLE retained(raw BLOB NOT NULL); INSERT INTO retained VALUES(x'000102ff');").unwrap();
        }
        drop(db);
        fs::set_permissions(self.database(), fs::Permissions::from_mode(0o600)).unwrap();
    }
}

fn assert_success(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn snapshot(path: &Path) -> Vec<(PathBuf, Vec<u8>, u32)> {
    fn visit(root: &Path, path: &Path, files: &mut Vec<(PathBuf, Vec<u8>, u32)>) {
        let metadata = fs::metadata(path).unwrap();
        if metadata.is_dir() {
            for entry in fs::read_dir(path).unwrap() {
                visit(root, &entry.unwrap().path(), files);
            }
        } else {
            files.push((
                path.strip_prefix(root).unwrap().to_path_buf(),
                fs::read(path).unwrap(),
                metadata.permissions().mode(),
            ));
        }
    }
    let mut files = Vec::new();
    visit(path, path, &mut files);
    files.sort_by(|a, b| a.0.cmp(&b.0));
    files
}

#[test]
fn apply_initializes_only_a_fresh_inbox_and_is_idempotent() {
    for empty_file in [false, true] {
        let inbox = Inbox::new();
        if empty_file {
            inbox.tagged(0, 0, false);
        }
        assert_success(inbox.run(&["apply", "--approve"]));
        let receiver = {
            let db = Connection::open(inbox.database()).unwrap();
            assert_eq!(
                db.pragma_query_value(None, "application_id", |row| row.get::<_, i64>(0))
                    .unwrap(),
                APPLICATION_ID
            );
            assert_eq!(
                db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0))
                    .unwrap(),
                1
            );
            assert_eq!(
                db.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE name='legacy_history'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
                0
            );
            db.query_row(
                "SELECT value FROM metadata WHERE key='receiver_id'",
                [],
                |row| row.get::<_, String>(0),
            )
            .unwrap()
        };
        assert_success(inbox.run(&["apply", "--approve"]));
        assert_success(inbox.run(&["status"]));
        let db = Connection::open(inbox.database()).unwrap();
        assert_eq!(
            db.query_row(
                "SELECT value FROM metadata WHERE key='receiver_id'",
                [],
                |row| row.get::<_, String>(0)
            )
            .unwrap(),
            receiver
        );
    }
}

#[test]
fn unsupported_inboxes_are_refused_in_every_open_mode_without_touching_data_or_media() {
    let mut tags = vec![
        (0, 0),
        (APPLICATION_ID, 0),
        (APPLICATION_ID, 2),
        (APPLICATION_ID, 99),
        (0x12345678, 1),
    ];
    tags.extend((1..=5).map(|version| (0, version)));
    let commands: &[&[&str]] = &[
        &["apply", "--approve"],
        &["serve"],
        &["expire"],
        &["status"],
        &["list"],
        &["backup", "--output", "rejected-backup.sqlite3"],
        &[
            "enterprise-export",
            "40000000-0000-4000-8000-000000000001",
            "--output",
            "rejected-enterprise",
        ],
        &[
            "v4-export",
            "30000000-0000-4000-8000-000000000001",
            "--output",
            "rejected-v4",
        ],
        &[
            "v4-delete",
            "30000000-0000-4000-8000-000000000001",
            "--approve",
        ],
    ];
    for (application_id, version) in tags {
        let inbox = Inbox::new();
        inbox.tagged(application_id, version, true);
        let media = inbox.root.join("data/enterprise-media");
        fs::create_dir(&media).unwrap();
        fs::set_permissions(&media, fs::Permissions::from_mode(0o700)).unwrap();
        fs::write(media.join("retained.part"), b"synthetic untouched media").unwrap();
        fs::set_permissions(
            media.join("retained.part"),
            fs::Permissions::from_mode(0o600),
        )
        .unwrap();
        let before = snapshot(&inbox.root.join("data"));
        let media_before = snapshot(&media);
        for command in commands {
            let output = inbox.run(command);
            assert!(
                !output.status.success(),
                "accepted {application_id:#x}/{version}: {command:?}"
            );
            let stderr = String::from_utf8_lossy(&output.stderr);
            assert!(
                stderr.contains(UNSUPPORTED),
                "{application_id:#x}/{version} {command:?}: {stderr}"
            );
            assert_eq!(
                fs::read(inbox.database()).unwrap(),
                before
                    .iter()
                    .find(|(path, _, _)| path == Path::new("inbox.sqlite3"))
                    .unwrap()
                    .1
            );
            assert!(!inbox.root.join("data/inbox.sqlite3-wal").exists());
            assert!(!inbox.root.join("data/inbox.sqlite3-shm").exists());
            assert_eq!(snapshot(&media), media_before);
            for output in [
                "rejected-backup.sqlite3",
                "rejected-enterprise",
                "rejected-v4",
            ] {
                assert!(!inbox.root.join(output).exists());
            }
        }
    }
}

#[test]
fn non_apply_commands_do_not_initialize_an_empty_database() {
    let commands: &[&[&str]] = &[
        &["status"],
        &["serve"],
        &["expire"],
        &[
            "enterprise-export",
            "40000000-0000-4000-8000-000000000001",
            "--output",
            "bundle",
        ],
        &[
            "v4-export",
            "30000000-0000-4000-8000-000000000001",
            "--output",
            "bundle",
        ],
    ];
    for command in commands {
        let inbox = Inbox::new();
        inbox.tagged(0, 0, false);
        let before = fs::read(inbox.database()).unwrap();
        let output = inbox.run(command);
        assert!(
            !output.status.success(),
            "initialized empty database: {command:?}"
        );
        assert_eq!(fs::read(inbox.database()).unwrap(), before);
        assert!(!inbox.root.join("data/inbox.sqlite3-wal").exists());
        assert!(!inbox.root.join("data/inbox.sqlite3-shm").exists());
        assert!(!inbox.root.join("bundle").exists());
    }
}
