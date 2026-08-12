use std::{
    fs,
    path::{Path, PathBuf},
};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn read_workspace_file(relative: &str) -> String {
    fs::read_to_string(workspace_root().join(relative)).expect(relative)
}

#[test]
fn phase1_closure_doc_freezes_runtime_owner_and_binary_roles() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(doc.contains("`zen-agent-service` 是唯一运行时真相源"));
    assert!(doc.contains("`zen-agent-cli` 与 `zen-agent-tui` 只消费 control-plane"));
    assert!(doc.contains("## Frozen Binary Ownership"));
    assert!(doc.contains("## Phase 2 Entry Preconditions"));
}

#[test]
fn phase1_closure_doc_records_phase1_acceptance_evidence() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(doc.contains("`P1-M1`"));
    assert!(doc.contains("`P1-M2`"));
    assert!(doc.contains("`P1-M3`"));
    assert!(doc.contains("`cargo test --workspace`"));
}

#[test]
fn workspace_dependency_dag_matches_phase1_closure_contract() {
    let workspace = read_workspace_file("Cargo.toml");
    let service = read_workspace_file("bins/zen-agent-service/Cargo.toml");
    let cli = read_workspace_file("bins/zen-agent-cli/Cargo.toml");
    let tui = read_workspace_file("bins/zen-agent-tui/Cargo.toml");
    let app = read_workspace_file("crates/zen-agent-app/Cargo.toml");
    let proto = read_workspace_file("crates/zen-agent-proto/Cargo.toml");
    let closure =
        read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(workspace.contains("\"bins/zen-agent-service\""));
    assert!(workspace.contains("\"bins/zen-agent-tui\""));
    assert!(workspace.contains("\"bins/zen-agent-cli\""));
    assert!(workspace.contains("\"crates/zen-agent-proto\""));

    assert!(service.contains("zen-agent-app = { path = \"../../crates/zen-agent-app\" }"));
    assert!(service.contains("zen-agent-proto = { path = \"../../crates/zen-agent-proto\" }"));

    // CLI/TUI remain non-runtime clients: they must not depend on zen-agent-app.
    // After v0.18.4 M2, CLI launches via zen-agent-client / presentation / tui façade;
    // TUI is a thin library+probe crate over zen-agent-client + zen-agent-tui-app.
    assert!(cli.contains("zen-agent-client = { path = \"../../crates/zen-agent-client\" }"));
    assert!(!cli.contains("zen-agent-app = { path = \"../../crates/zen-agent-app\" }"));

    assert!(tui.contains("zen-agent-client = { path = \"../../crates/zen-agent-client\" }"));
    assert!(tui.contains("zen-agent-tui-app.workspace = true"));
    assert!(!tui.contains("zen-agent-app = { path = \"../../crates/zen-agent-app\" }"));
    assert!(!tui.contains("zen-agent-proto = { path = \"../../crates/zen-agent-proto\" }"));

    assert!(app.contains("zen-agent-core = { path = \"../zen-agent-core\" }"));
    assert!(app.contains("zen-agent-domain = { path = \"../zen-agent-domain\" }"));
    assert!(app.contains("zen-agent-ports = { path = \"../zen-agent-ports\" }"));

    assert!(!proto.contains("../zen-agent-"));
    assert!(closure.contains("zen-agent-service -> zen-agent-app, zen-agent-proto"));
    // Historical phase-1 closure prose remains frozen; live Cargo DAG evolved in later versions.
    assert!(closure.contains("zen-agent-cli -> zen-agent-proto"));
    assert!(closure.contains("zen-agent-tui -> zen-agent-proto"));
}

#[test]
fn phase2_entry_surface_doc_freezes_additive_extension_path() {
    let doc =
        read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md");

    assert!(doc.contains("`zenagent.control.v1`"));
    assert!(doc.contains("`HealthControl.Check`"));
    assert!(doc.contains("`RuntimeControl.GetVersion`"));
    assert!(doc.contains("`SessionControl.GetSessionShell`"));
    assert!(doc.contains("`StartSession`"));
    assert!(doc.contains("`SubmitPrompt`"));
    assert!(doc.contains("`ResumeSession`"));
    assert!(doc.contains("`InterruptSession`"));
}

#[test]
fn roadmap_and_phase_milestones_link_phase1_closure_artifacts() {
    let roadmap =
        read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md");
    let phase1 = read_workspace_file(
        "docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md",
    );
    let phase2 = read_workspace_file(
        "docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md",
    );

    assert!(roadmap.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(roadmap.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));

    assert!(phase1.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(phase1.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));

    assert!(phase2.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(phase2.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));
}
