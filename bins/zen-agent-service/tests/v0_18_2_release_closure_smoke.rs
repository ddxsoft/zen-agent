use std::fs;
use std::path::{Path, PathBuf};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("workspace root")
}

fn read(relative: &str) -> String {
    fs::read_to_string(root().join(relative))
        .unwrap_or_else(|error| panic!("failed to read {relative}: {error}"))
}

#[test]
fn v0_18_2_closure_bundle_and_claim_boundaries_are_frozen() {
    let required = [
        "docs/operations/2026-08-09-zen-agent-v0.18.2-tui-preview-guide.md",
        "docs/operations/2026-08-09-zen-agent-v0.18.2-known-limitations.md",
        "docs/operations/2026-08-09-zen-agent-v0.18.2-rollback-boundary.md",
        "docs/operations/2026-08-09-zen-agent-v0.18.2-release-validation-notes.md",
        "docs/operations/2026-08-09-zen-agent-v0.18.3-default-switch-rollback-procedure-draft.md",
        "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-performance-evidence.md",
        "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-pty-evidence.md",
        "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-security-evidence.md",
        "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-implementation-evidence.md",
        "docs/architecture/v0.18/v0.18.2/2026-08-09-zen-agent-v0.18.2-release-closure.md",
    ];
    for path in required {
        let body = read(path);
        assert!(body.contains("v0.18.2") || path.contains("v0.18.3-default-switch"));
    }
    let closure = read(required[9]);
    for required_text in [
        "default entry: UNCHANGED",
        "Legacy retirement: DEFERRED TO v0.18.4",
        "serialized workspace regression: DEFERRED TO v0.18.4 FINAL GATE",
        "rollback rehearsal: DEFERRED TO v0.18.3",
    ] {
        assert!(
            closure.contains(required_text),
            "missing closure boundary: {required_text}"
        );
    }
    for forbidden in [
        "default entry: SWITCHED",
        "Legacy retirement: COMPLETE",
        "serialized workspace regression: PASS",
        "v0.18 mainline release-ready",
    ] {
        assert!(!closure.contains(forbidden), "forbidden claim: {forbidden}");
    }
}

#[test]
fn v0_18_2_milestones_and_e1_are_anchored() {
    for milestone in 1..=5 {
        let path = format!(
            "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m{milestone}-implementation-evidence.md"
        );
        assert!(read(&path).contains(&format!("M{milestone} exit: PASS")));
    }
    assert!(read(
        "docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m5-e1-provider-error-safety-evidence.md"
    )
    .contains("E1 provider-error safety: PASS"));
}
