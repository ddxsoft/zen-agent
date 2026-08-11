use std::fs;
use std::path::{Path, PathBuf};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn read(relative: &str) -> String {
    fs::read_to_string(workspace_root().join(relative))
        .unwrap_or_else(|error| panic!("failed to read {relative}: {error}"))
}

#[test]
fn v0_18_1_release_bundle_is_complete() {
    let required = [
        "docs/operations/2026-08-08-zen-agent-v0.18.1-tui-preview-guide.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.1-known-limitations.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.1-rollback-boundary.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.1-release-validation-notes.md",
        "docs/architecture/v0.18/v0.18.1/2026-08-08-zen-agent-v0.18.1-release-closure.md",
        "docs/plans/v0.18.1/2026-08-08-zen-agent-v0.18.1-m5-performance-evidence.md",
        "docs/plans/v0.18.1/2026-08-08-zen-agent-v0.18.1-m5-implementation-evidence.md",
    ];
    for path in required {
        let body = read(path);
        assert!(body.contains("v0.18.1"), "missing version marker: {path}");
    }
}

#[test]
fn v0_18_1_closure_language_is_preview_only() {
    let closure =
        read("docs/architecture/v0.18/v0.18.1/2026-08-08-zen-agent-v0.18.1-release-closure.md");
    let conditional = closure.contains("Implemented / Preview-ready / Conditional")
        && closure.contains("Windows ConPTY: PASS")
        && closure.contains("Linux PTY: PASS");
    let blocked = closure.contains("Status: Blocked")
        && closure.contains("Windows ConPTY: PASS")
        && closure.contains("Linux PTY: BLOCKED");
    assert!(
        conditional || blocked,
        "closure must be Conditional with both PTY platforms PASS, or Blocked with an explicit platform BLOCKED"
    );
    assert!(closure.contains("serialized workspace regression: DEFERRED TO v0.18.4 FINAL GATE"));
    assert!(closure.contains("Diagnostics provider provenance: RAW_FORWARDED"));
    assert!(closure.contains("workspace artifact identity: 0.18.1"));
    for forbidden in [
        "default TUI switched",
        "operator parity complete",
        "virtual rich rendering complete",
        "Legacy may be removed",
        "v0.18 mainline release-ready",
    ] {
        assert!(
            !closure.contains(forbidden),
            "forbidden closure claim: {forbidden}"
        );
    }
}

#[test]
fn v0_18_1_external_and_milestone_gates_are_anchored() {
    let e0 =
        read("docs/architecture/v0.18/v0.18.0/2026-08-08-zen-agent-v0.18.0-release-closure.md");
    assert!(e0.contains("serialized workspace regression: PASS"));
    assert!(e0.contains("Diagnostics provenance: RAW_FORWARDED"));
    for milestone in ["m1", "m2", "m3", "m4"] {
        let path = format!(
            "docs/plans/v0.18.1/2026-08-08-zen-agent-v0.18.1-{milestone}-implementation-evidence.md"
        );
        assert!(
            read(&path).contains("Status: PASS"),
            "entry gate failed: {path}"
        );
    }
}

#[test]
fn v0_18_1_preview_and_diagnostics_boundaries_remain_explicit() {
    let launch = read("bins/zen-agent-tui/src/launch.rs");
    assert!(launch.contains("zen_agent_tui_app::run_preview"));
    assert!(!workspace_root()
        .join("bins/zen-agent-tui/src/main.rs")
        .exists());
    let app_manifest = read("crates/zen-agent-tui-app/Cargo.toml");
    let production_dependencies = app_manifest
        .split("[dev-dependencies]")
        .next()
        .expect("production dependency section");
    for forbidden in [
        "zen-agent-proto.workspace",
        "zen-agent-service",
        "zen-agent-app",
    ] {
        assert!(
            !production_dependencies.contains(forbidden),
            "forbidden dependency: {forbidden}"
        );
    }
    let app_source = [
        read("crates/zen-agent-tui-app/src/lib.rs"),
        read("crates/zen-agent-tui-app/src/preview.rs"),
    ]
    .join("\n");
    for forbidden in [
        "latest_provider_error_message",
        "tool_result_legacy",
        "output_json",
    ] {
        assert!(
            !app_source.contains(forbidden),
            "forbidden symbol: {forbidden}"
        );
    }
}
