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
fn v0_1_release_closure_doc_freezes_supported_capabilities_non_goals_and_rollback() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md");

    assert!(doc.contains("## Supported Capabilities"));
    assert!(doc.contains("## Non-Goals"));
    assert!(doc.contains("## Compatibility Boundary"));
    assert!(doc.contains("## Operations Entry Points"));
    assert!(doc.contains("## Rollback Strategy"));
    assert!(doc.contains("gateway.loopback"));
    assert!(doc.contains("DiagnosticsControl"));
    assert!(doc.contains("tool:legacy.echo"));
}

#[test]
fn phase5_milestones_and_roadmap_link_v0_1_release_artifacts() {
    let roadmap = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md");
    let phase5 = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md");

    assert!(roadmap.contains("2026-05-05-zen-agent-v0.1-release-closure.md"));
    assert!(phase5.contains("2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-notes.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-known-limitations.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md"));
}

#[test]
fn v0_3_1_release_closure_links_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md");
    let roadmap = read_workspace_file(
        "docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.3.1-M1"));
    assert!(closure.contains("V0.3.1-M4"));
    assert!(closure.contains("latest_tool_*"));
    assert!(closure.contains("sandbox_rejected"));
    assert!(roadmap.contains("2026-05-07-v0-3-1-m5-release-closure-implementation-plan.md"));
    assert!(roadmap.contains("2026-05-07-zen-agent-v0.3.1-release-closure.md"));
    assert!(design.contains("v0.3.1` closure freezes"));
    assert!(operator.contains("v0.3.1 Stability Evidence"));
    assert!(operator.contains("latest tool:"));
    assert!(limitations.contains("latest_tool_*"));
    assert!(limitations.contains("semantic/vector memory recall"));
}

#[test]
fn v0_3_3_release_closure_links_resilience_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md");
    let roadmap = read_workspace_file(
        "docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.3-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.3.3-M1"));
    assert!(closure.contains("V0.3.3-M4"));
    assert!(closure.contains("latest_failure_chain"));
    assert!(closure.contains("latest_replay_rebuild_source"));
    assert!(closure.contains("sandbox_rejected"));
    assert!(roadmap.contains(
        "2026-05-08-v0-3-3-m5-release-closure-runtime-resilience-observability-implementation-plan.md"
    ));
    assert!(roadmap.contains("2026-05-08-zen-agent-v0.3.3-release-closure.md"));
    assert!(design.contains("v0.3.3` closure freezes"));
    assert!(operator.contains("v0.3.3 Runtime Resilience Evidence"));
    assert!(operator.contains("latest tool:"));
    assert!(limitations.contains("v0.3.3"));
    assert!(limitations.contains("client-side recovery owner"));
}
