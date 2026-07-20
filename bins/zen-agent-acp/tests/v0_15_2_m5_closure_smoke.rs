use std::{fs, path::Path};

fn read(path: impl AsRef<Path>) -> String {
    fs::read_to_string(path).expect("read M5 closure document")
}

#[test]
fn v0_15_2_m5_closure_documents_continuity_limits_and_release_scope() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let evidence = read(
        root.join("docs/plans/v0.15.2/2026-07-20-zen-agent-v0.15.2-m5-implementation-evidence.md"),
    );
    let closure =
        read(root.join(
            "docs/architecture/v0.15/v0.15.2/2026-07-20-zen-agent-v0.15.2-release-closure.md",
        ));
    let matrix = read(root.join("docs/quality/test-coverage-matrix.md"));

    for document in [&evidence, &closure] {
        for required in [
            "v0.15.2-M5",
            "allow",
            "reject",
            "cancel",
            "acp_v1_permission_cancel",
            "rollback",
            "known limitations",
            "v0.15.3",
            "cargo test --workspace",
            "NOT RUN",
        ] {
            assert!(document.contains(required), "missing {required}");
        }
    }
    assert!(matrix.contains("v0.15.2-M5"));
    assert!(matrix.contains("NOT RUN"));
}
