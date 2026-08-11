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

fn rust_files_below(relative: &str) -> Vec<PathBuf> {
    fn visit(dir: &Path, out: &mut Vec<PathBuf>) {
        for entry in fs::read_dir(dir).expect("read source directory") {
            let path = entry.expect("source entry").path();
            if path.is_dir() {
                visit(&path, out);
            } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(&workspace_root().join(relative), &mut files);
    files
}

#[test]
fn v0_18_0_release_bundle_is_complete_and_conditional() {
    let required = [
        "docs/operations/2026-08-08-zen-agent-v0.18.0-presentation-operator-note.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.0-known-limitations.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.0-rollback-boundary.md",
        "docs/operations/2026-08-08-zen-agent-v0.18.0-release-validation-notes.md",
        "docs/architecture/v0.18/v0.18.0/2026-08-08-zen-agent-v0.18.0-release-closure.md",
        "docs/plans/v0.18.0/2026-08-08-zen-agent-v0.18.0-m5-benchmark-evidence.md",
        "docs/plans/v0.18.0/2026-08-08-zen-agent-v0.18.0-m5-implementation-evidence.md",
    ];
    for path in required {
        let body = read(path);
        assert!(body.contains("v0.18.0"), "missing version marker: {path}");
    }

    let closure = read(required[4]);
    for marker in [
        "Implemented / Conditional",
        "serialized workspace regression: PASS",
        "Chat production cutover: CLI+TUI complete",
        "Diagnostics provenance: RAW_FORWARDED",
        "Tool Result: shadow-only",
    ] {
        assert!(closure.contains(marker), "missing closure marker: {marker}");
    }
    assert!(!closure.contains("Status: release-ready"));
    assert!(!closure.contains("serialized workspace regression: DEFERRED"));
    assert!(!closure.contains("Chat production cutover: BLOCKED"));
}

#[test]
fn v0_18_0_closure_preserves_m4_blockers() {
    let m4 = read("docs/plans/v0.18.0/2026-08-08-zen-agent-v0.18.0-m4-implementation-evidence.md");
    assert!(m4.contains("Overall status: **Blocked**"));
    assert!(m4.contains("Chat production cutover is intentionally not performed"));
    assert!(m4.contains("RawForwarded"));

    let plan = read(
        "docs/plans/v0.18.0/2026-08-08-zen-agent-v0.18.0-m5-hardening-release-closure-implementation-plan.md",
    );
    assert!(plan.contains("serialized workspace regression 的唯一允许状态是 `DEFERRED`"));
    assert!(plan.contains("M4 Chat blocker 继续是 `BLOCKED`"));
}

#[test]
fn v0_18_0_source_boundaries_remain_explicit() {
    let presentation = read("crates/zen-agent-presentation/Cargo.toml");
    for forbidden in ["ratatui", "crossterm", "tokio", "tonic", "zen-agent-proto"] {
        assert!(
            !presentation.contains(forbidden),
            "forbidden dependency: {forbidden}"
        );
    }

    let cli_json = read("bins/zen-agent-cli/src/output/json.rs");
    assert!(!cli_json.contains("zen_agent_presentation"));
    assert!(!cli_json.contains("PresentationDocument"));

    let cli_legacy = read("bins/zen-agent-cli/src/output/tool_result_legacy.rs");
    let tui_legacy = read("bins/zen-agent-tui/src/tool_result_legacy.rs");
    assert!(cli_legacy.contains("output_json"));
    assert!(tui_legacy.contains("output_json"));

    let tool_result_readers: Vec<_> = rust_files_below("bins")
        .into_iter()
        .filter(|path| {
            let body = fs::read_to_string(path).expect("read Rust source");
            body.contains("output_json")
                && path.file_name().and_then(|value| value.to_str())
                    == Some("tool_result_legacy.rs")
        })
        .collect();
    assert_eq!(tool_result_readers.len(), 2);
}
