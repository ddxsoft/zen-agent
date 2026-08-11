use std::path::PathBuf;

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(|path| path.parent())
        .expect("workspace root")
        .to_owned()
}

#[test]
fn compatibility_runtime_is_physically_absent() {
    let root = workspace();
    assert!(!root.join("bins/zen-agent-cli/src/compatibility").exists());
    for path in [
        "bins/zen-agent-cli/src/lib.rs",
        "bins/zen-agent-cli/src/entry.rs",
        "bins/zen-agent-cli/src/dispatch/mod.rs",
        "bins/zen-agent-cli/src/output/sink.rs",
    ] {
        let body = std::fs::read_to_string(root.join(path)).expect("read production source");
        for forbidden in [
            "ZEN0183_DEPRECATED_COMMAND",
            "DeprecationNotice",
            "compatibility::normalize",
            "legacy_outcome",
        ] {
            assert!(!body.contains(forbidden), "{path} retains {forbidden}");
        }
    }
    for path in [
        "bins/zen-agent-cli/src/args/mod.rs",
        "bins/zen-agent-cli/src/args/root.rs",
    ] {
        let body = std::fs::read_to_string(root.join(path)).expect("read args source");
        for forbidden in ["legacy_task_id", "TaskArgs", "CommandMigration"] {
            assert!(!body.contains(forbidden), "{path} retains {forbidden}");
        }
    }
}
