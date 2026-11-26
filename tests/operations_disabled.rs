use std::{fs, process::Command};

#[test]
fn operations_profiles_are_disabled_in_the_receiver_binary() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let path = root.join("config.json");
    let fixture: serde_json::Value =
        serde_json::from_str(include_str!("../fixtures/enterprise-local/config.json")).unwrap();
    for environment in ["staging", "production"] {
        let config = serde_json::json!({
            "data_dir": root.join("inbox"),
            "consumer_enabled": false,
            "enterprise_operations_v1": {
                "environment": environment,
                "settings": fixture["enterprise_local_v1"],
            },
        });
        fs::write(&path, serde_json::to_vec(&config).unwrap()).unwrap();
        for args in [&["plan"][..], &["apply", "--approve"], &["serve"]] {
            let output = Command::new(env!("CARGO_BIN_EXE_aurora-webhook"))
                .env_clear()
                .args(["--config"])
                .arg(&path)
                .args(args)
                .output()
                .unwrap();
            assert!(!output.status.success(), "{environment}: {args:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr)
                    .contains("Operations Enterprise trust profiles are disabled"),
                "{environment}: {args:?}: {}",
                String::from_utf8_lossy(&output.stderr),
            );
        }
        assert!(!root.join("inbox").exists());
    }
}
