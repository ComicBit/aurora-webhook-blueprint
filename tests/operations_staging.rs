use serde_json::{Value, json};
use std::{
    fs,
    path::Path,
    process::{Command, Output},
};

// Public pins are used only in disposable offline CLI tests, never runtime configuration.
fn staging_config() -> Value {
    let fixture: Value =
        serde_json::from_str(include_str!("../fixtures/enterprise-local/config.json")).unwrap();
    json!({
        "data_dir": "inbox",
        "consumer_enabled": false,
        "destinations": [],
        "enterprise_operations_v1": {
            "environment": "staging",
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
fn production_and_invalid_staging_refuse_before_inbox_creation() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let staging = staging_config();
    let mut production = staging.clone();
    production["enterprise_operations_v1"]["environment"] = json!("production");
    let mut unknown = staging.clone();
    unknown["enterprise_operations_v1"]["environment"] = json!("unknown");
    let mut missing = staging.clone();
    missing["enterprise_operations_v1"]
        .as_object_mut()
        .unwrap()
        .remove("environment");
    let mut mixed = staging.clone();
    mixed["enterprise_local_v1"] = staging["enterprise_operations_v1"]["settings"].clone();
    let mut unpinned = staging.clone();
    unpinned["enterprise_operations_v1"]["settings"]["public_keys"] = json!({});
    let mut aliased = staging.clone();
    aliased["enterprise_operations_v1"]["settings"]["public_keys"]["alias"] =
        staging["enterprise_operations_v1"]["settings"]["public_keys"]["fixture-ed25519"].clone();
    let mut public = staging.clone();
    public["listen"] = json!("0.0.0.0:8787");
    let mut extra = staging.clone();
    extra["enterprise_operations_v1"]["jwks_url"] = json!("https://untrusted.example.test");
    for (config, error) in [
        (
            production,
            "Production Operations Enterprise trust profile is disabled",
        ),
        (unknown, "invalid configuration"),
        (missing, "invalid configuration"),
        (mixed, "only one Enterprise trust profile"),
        (unpinned, "Enterprise requires 1 to 32 pinned keys"),
        (aliased, "pinned under multiple key IDs"),
        (public, "literal loopback address"),
        (extra, "invalid configuration"),
    ] {
        for args in [&["plan"][..], &["apply", "--approve"], &["serve"]] {
            refused(run(&root, &config, args), error);
        }
        assert!(!root.join("inbox").exists());
    }
}

#[test]
fn explicit_staging_requires_applied_pins_and_preserves_identity_across_disable() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let staging = staging_config();
    let plan = run(&root, &staging, &["plan"]);
    assert!(plan.status.success());
    let planned: Value = serde_json::from_slice(&plan.stdout).unwrap();
    assert_eq!(
        planned["configuration"]["enterprise_operations_v1"]["environment"],
        "staging"
    );
    assert!(!root.join("inbox").exists());
    refused(
        run(&root, &staging, &["serve"]),
        "inbox is not initialized; apply configuration first",
    );
    assert!(!root.join("inbox/inbox.sqlite3").exists());
    succeeded(run(&root, &staging, &["apply", "--approve"]));
    succeeded(run(&root, &staging, &["status"]));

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
            "profile": "staging",
            "typ": "aurora-upload+jwt",
            "iss": "https://hub-stage.auroraisyours.com/api/business/v1",
            "aud": "aurora-company-sync-staging",
            "org_id": staging["enterprise_operations_v1"]["settings"]["org_id"],
            "receiver_id": staging["enterprise_operations_v1"]["settings"]["receiver_id"],
        })
    );

    let mut next_only = staging.clone();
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
    assert_eq!(binding(), original_binding);
    let mut reassigned = next_only.clone();
    reassigned["enterprise_operations_v1"]["settings"]["org_id"] = json!("different-org");
    refused(
        run(&root, &reassigned, &["apply", "--approve"]),
        "Enterprise inbox identity mismatch",
    );
    assert_eq!(binding(), original_binding);
    succeeded(run(&root, &next_only, &["apply", "--approve"]));
    succeeded(run(&root, &next_only, &["status"]));
}
