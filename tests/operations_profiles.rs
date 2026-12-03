use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

// Public fixture pins and disposable inboxes only; never live production qualification.
fn operations_config(environment: &str) -> Value {
    let fixture: Value =
        serde_json::from_str(include_str!("../fixtures/enterprise-local/config.json")).unwrap();
    json!({
        "data_dir": "inbox",
        "consumer_enabled": false,
        "destinations": [],
        "enterprise_operations_v1": {
            "environment": environment,
            "settings": fixture["enterprise_local_v1"],
        },
    })
}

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

fn succeeded(output: Output) {
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr),
    );
}

fn refused(output: Output, fragment: &str) {
    assert!(!output.status.success());
    assert!(
        String::from_utf8_lossy(&output.stderr).contains(fragment),
        "{}",
        String::from_utf8_lossy(&output.stderr),
    );
}

#[test]
fn invalid_operations_profiles_refuse_before_inbox_creation() {
    for environment in ["staging", "production"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let config = operations_config(environment);
        let mut unknown = config.clone();
        unknown["enterprise_operations_v1"]["environment"] = json!("unknown");
        let mut missing = config.clone();
        missing["enterprise_operations_v1"]
            .as_object_mut()
            .unwrap()
            .remove("environment");
        let mut mixed = config.clone();
        mixed["enterprise_local_v1"] = config["enterprise_operations_v1"]["settings"].clone();
        let mut unpinned = config.clone();
        unpinned["enterprise_operations_v1"]["settings"]["public_keys"] = json!({});
        let mut aliased = config.clone();
        aliased["enterprise_operations_v1"]["settings"]["public_keys"]["alias"] =
            config["enterprise_operations_v1"]["settings"]["public_keys"]["fixture-ed25519"]
                .clone();
        let mut public = config.clone();
        public["listen"] = json!("0.0.0.0:8787");
        let mut extra = config.clone();
        extra["enterprise_operations_v1"]["jwks_url"] = json!("https://untrusted.example.test");
        for (invalid, error) in [
            (unknown, "invalid configuration"),
            (missing, "invalid configuration"),
            (mixed, "only one Enterprise trust profile"),
            (unpinned, "Enterprise requires 1 to 32 pinned keys"),
            (aliased, "pinned under multiple key IDs"),
            (public, "literal loopback address"),
            (extra, "invalid configuration"),
        ] {
            for args in [&["plan"][..], &["apply", "--approve"], &["serve"]] {
                refused(run(&root, &invalid, args), error);
            }
            assert!(!root.join("inbox").exists());
        }
    }
}

#[test]
fn explicit_profiles_require_applied_pins_and_preserve_identity_across_disable() {
    for (environment, issuer, audience, other_environment) in [
        (
            "staging",
            "https://hub-stage.auroraisyours.com/api/business/v1",
            "aurora-company-sync-staging",
            "production",
        ),
        (
            "production",
            "https://hub.auroraisyours.com/api/business/v1",
            "aurora-company-sync-production",
            "staging",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let config = operations_config(environment);
        let plan = run(&root, &config, &["plan"]);
        assert!(plan.status.success());
        let planned: Value = serde_json::from_slice(&plan.stdout).unwrap();
        assert_eq!(
            planned["configuration"]["enterprise_operations_v1"]["environment"],
            environment
        );
        assert!(!root.join("inbox").exists());
        refused(
            run(&root, &config, &["serve"]),
            "inbox is not initialized; apply configuration first",
        );
        assert!(!root.join("inbox/inbox.sqlite3").exists());
        succeeded(run(&root, &config, &["apply", "--approve"]));
        succeeded(run(&root, &config, &["status"]));

        let binding = || {
            let db = rusqlite::Connection::open(root.join("inbox/inbox.sqlite3")).unwrap();
            let raw: String = db
                .query_row(
                    "SELECT binding FROM enterprise_identity WHERE singleton=1",
                    [],
                    |row| row.get(0),
                )
                .unwrap();
            serde_json::from_str::<Value>(&raw).unwrap()
        };
        let original_binding = binding();
        assert_eq!(
            original_binding,
            json!({
                "profile": environment,
                "typ": "aurora-upload+jwt",
                "iss": issuer,
                "aud": audience,
                "org_id": "fixture-org",
                "receiver_id": "fixture-receiver",
            })
        );

        let mut next_only = config.clone();
        next_only["enterprise_operations_v1"]["settings"]["public_keys"]
            .as_object_mut()
            .unwrap()
            .remove("fixture-ed25519");
        refused(
            run(&root, &next_only, &["serve"]),
            "configuration differs from approved snapshot",
        );
        succeeded(run(&root, &next_only, &["apply", "--approve"]));
        assert_eq!(binding(), original_binding);

        let disabled = json!({"data_dir": "inbox"});
        succeeded(run(&root, &disabled, &["apply", "--approve"]));
        for field in ["org_id", "receiver_id"] {
            let mut reassigned = next_only.clone();
            reassigned["enterprise_operations_v1"]["settings"][field] = json!("different-tenant");
            refused(
                run(&root, &reassigned, &["apply", "--approve"]),
                "Enterprise inbox identity mismatch",
            );
        }
        let mut other = next_only.clone();
        other["enterprise_operations_v1"]["environment"] = json!(other_environment);
        refused(
            run(&root, &other, &["apply", "--approve"]),
            "Enterprise inbox identity mismatch",
        );
        let local = json!({
            "data_dir": "inbox",
            "consumer_enabled": false,
            "enterprise_local_v1": next_only["enterprise_operations_v1"]["settings"],
        });
        refused(
            run(&root, &local, &["apply", "--approve"]),
            "Enterprise inbox identity mismatch",
        );
        assert_eq!(binding(), original_binding);
        succeeded(run(&root, &next_only, &["apply", "--approve"]));
        succeeded(run(&root, &next_only, &["status"]));
    }
}

#[test]
fn operations_profiles_cannot_adopt_an_initialized_consumer_inbox() {
    for environment in ["staging", "production"] {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let consumer = json!({"data_dir": "inbox"});
        succeeded(run(&root, &consumer, &["apply", "--approve"]));
        refused(
            run(
                &root,
                &operations_config(environment),
                &["apply", "--approve"],
            ),
            "Operations Enterprise requires a fresh separate inbox",
        );
        succeeded(run(&root, &consumer, &["status"]));
    }
}
