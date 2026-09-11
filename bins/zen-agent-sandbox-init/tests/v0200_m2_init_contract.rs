use sha2::{Digest, Sha256};
use zen_agent_sandbox_init::WorkloadBundleManifest;

fn sha(bytes: &[u8]) -> String {
    format!("sha256:{:x}", Sha256::digest(bytes))
}

#[test]
fn bundle_manifest_binds_entry_interpreter_and_dependencies() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(root.path().join("bin")).unwrap();
    std::fs::create_dir_all(root.path().join("lib")).unwrap();
    std::fs::write(root.path().join("bin/tool"), b"entry").unwrap();
    std::fs::write(root.path().join("bin/interpreter"), b"interpreter").unwrap();
    std::fs::write(root.path().join("lib/runtime.so"), b"dependency").unwrap();
    let manifest = serde_json::json!({
        "schema_revision":"v0.20.0-workload-bundle-v1",
        "platform":"linux",
        "entry":"bin/tool",
        "entry_sha256":sha(b"entry"),
        "interpreter":{"path":"bin/interpreter","sha256":sha(b"interpreter")},
        "dependencies":[{"path":"lib/runtime.so","sha256":sha(b"dependency")}]
    });
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    WorkloadBundleManifest::load_and_verify(root.path()).unwrap();

    std::fs::write(root.path().join("lib/runtime.so"), b"changed").unwrap();
    assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
}

#[test]
fn bundle_manifest_rejects_escape_absolute_windows_and_unknown_fields() {
    let root = tempfile::tempdir().unwrap();
    for entry in ["../escape", "/host/tool", "C:/Windows/tool.exe"] {
        let manifest = serde_json::json!({
            "schema_revision":"v0.20.0-workload-bundle-v1",
            "platform":"linux",
            "entry":entry,
            "entry_sha256":sha(b"entry"),
            "interpreter":null,
            "dependencies":[]
        });
        std::fs::write(
            root.path().join("manifest.json"),
            serde_json::to_vec(&manifest).unwrap(),
        )
        .unwrap();
        assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
    }

    let manifest = serde_json::json!({
        "schema_revision":"v0.20.0-workload-bundle-v1",
        "platform":"windows",
        "entry":"bin/tool.exe",
        "entry_sha256":sha(b"entry"),
        "interpreter":null,
        "dependencies":[],
        "unknown":true
    });
    std::fs::write(
        root.path().join("manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    assert!(WorkloadBundleManifest::load_and_verify(root.path()).is_err());
}

#[test]
fn init_binary_accepts_only_protocol_v1() {
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_zen-agent-sandbox-init"))
        .arg("--protocol")
        .arg("v2")
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(2));
}

#[test]
fn init_source_contains_no_docker_or_shell_spawn() {
    let source = include_str!("../src/lib.rs");
    assert!(!source.contains("docker"));
    assert!(!source.contains("sh -c"));
    assert!(!source.contains("cmd /c"));
}
