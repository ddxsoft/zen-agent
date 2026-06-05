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
    let doc =
        read_workspace_file("docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md");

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
    let roadmap =
        read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md");
    let phase5 = read_workspace_file(
        "docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md",
    );

    assert!(roadmap.contains("2026-05-05-zen-agent-v0.1-release-closure.md"));
    assert!(phase5.contains("2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-notes.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-known-limitations.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md"));
}

#[test]
fn v0_3_1_release_closure_links_evidence_limitations_and_contracts() {
    let closure = read_workspace_file(
        "docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.1-release-closure.md",
    );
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
    let closure = read_workspace_file(
        "docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.3-release-closure.md",
    );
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

#[test]
fn v0_4_release_closure_links_learning_profile_skill_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md");
    let matrix =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.4-M1"));
    assert!(closure.contains("V0.4-M5"));
    assert!(closure.contains("latest_experience"));
    assert!(closure.contains("profile facts"));
    assert!(closure.contains("skill candidates"));
    assert!(closure.contains("skill lifecycle"));
    assert!(closure.contains("v0.5 Entry Criteria"));
    assert!(milestones.contains(
        "2026-05-13-v0-4-m5-release-closure-learning-profile-skill-lifecycle-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-13-zen-agent-v0.4-release-closure.md"));
    assert!(design.contains("`v0.4` 的 release closure"));
    assert!(operator.contains("Learning Evidence"));
    assert!(operator.contains("Skill Lifecycle Control"));
    assert!(limitations.contains("multi-platform assistant"));
    assert!(limitations.contains("ACP, MCP, browser, voice"));
    assert!(matrix.contains("continuous learning"));
    assert!(matrix.contains("dynamic skill lifecycle"));
}

#[test]
fn v0_5_release_closure_links_channel_stewardship_autonomy_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md");
    let matrix =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.5-M1"));
    assert!(closure.contains("V0.5-M4"));
    assert!(closure.contains("channel"));
    assert!(closure.contains("stewardship"));
    assert!(closure.contains("autonomy"));
    assert!(closure.contains("v0.6 Entry Criteria"));
    assert!(milestones.contains(
        "2026-05-14-v0-5-m4-release-closure-multi-channel-stewardship-autonomy-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-release-closure.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-operator-guide.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-known-limitations.md"));
    assert!(design.contains("release closure"));
    assert!(operator.contains("## Channel Control"));
    assert!(operator.contains("## Stewardship Control"));
    assert!(operator.contains("## Autonomy Control"));
    assert!(limitations.contains("browser, voice, ACP, MCP"));
    assert!(matrix.contains("active task stewardship"));
    assert!(matrix.contains("safe autonomy contract"));
}

#[test]
fn v0_5_1_release_closure_links_hardening_evidence_limitations_and_rollback() {
    let closure = read_workspace_file(
        "docs/architecture/v0.5/v0.5.1/2026-05-14-zen-agent-v0.5.1-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.1/2026-05-14-zen-agent-v0.5.1-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.5/v0.5.1/2026-05-14-zen-agent-v0.5.1-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5.1-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("V0.5.1-M1"));
    assert!(closure.contains("V0.5.1-M4"));
    assert!(closure.contains("explicit workspace"));
    assert!(closure.contains("retry/degraded"));
    assert!(closure.contains("non-time trigger"));
    assert!(closure.contains("v0.5.2 Entry Criteria"));
    assert!(milestones.contains(
        "2026-05-14-zen-agent-v0.5.1-m4-release-closure-rollback-boundary-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5.1-release-closure.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5.1-operator-guide.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5.1-known-limitations.md"));
    assert!(design.contains("可诊断、可回放、可审计、可拒绝和可降级"));
    assert!(operator.contains("## Channel Binding And Ingress Diagnostics"));
    assert!(operator.contains("## Delivery Outbox Diagnostics"));
    assert!(operator.contains("## Autonomy Audit Evidence"));
    assert!(operator.contains("## Non-Time Watch Triggers"));
    assert!(limitations.contains("Draft follow-up resume automation"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("adapter_payload_hash"));
    assert!(rollback.contains("explicit-workspace audit events"));
}

#[test]
fn v0_5_2_release_closure_links_pilot_draft_goal_diagnostics_and_v0_6_entry() {
    let closure = read_workspace_file(
        "docs/architecture/v0.5/v0.5.2/2026-05-15-zen-agent-v0.5.2-release-closure.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.2/2026-05-14-zen-agent-v0.5.2-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.5/v0.5.2/2026-05-14-zen-agent-v0.5.2-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-15-zen-agent-v0.5.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-15-zen-agent-v0.5.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-15-zen-agent-v0.5.2-rollback-boundary.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("V0.5.2-M1"));
    assert!(closure.contains("V0.5.2-M5"));
    assert!(closure.contains("Email is the only fixture-backed pilot transport"));
    assert!(closure.contains("Draft follow-up resume does not enqueue delivery"));
    assert!(closure.contains("Aggregated diagnostics is a read-only service-owned snapshot"));
    assert!(closure.contains("## v0.6 Entry Criteria"));
    assert!(milestones.contains(
        "2026-05-15-zen-agent-v0.5.2-m5-release-closure-operator-docs-v0.6-entry-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-15-zen-agent-v0.5.2-release-closure.md"));
    assert!(milestones.contains("2026-05-15-zen-agent-v0.5.2-operator-guide.md"));
    assert!(milestones.contains("2026-05-15-zen-agent-v0.5.2-known-limitations.md"));
    assert!(design.contains("一个真实 pilot channel"));
    assert!(operator.contains("## Email Transport Pilot"));
    assert!(operator.contains("## Channel Prompt Evidence"));
    assert!(operator.contains("## Draft Follow-Up Resume"));
    assert!(operator.contains("## Goal Memory And Aggregated Diagnostics"));
    assert!(limitations.contains("Feishu remains contract-ready/non-pilot"));
    assert!(limitations.contains("Draft follow-up resume does not send channel messages"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("goal memory links"));
    assert!(rollback.contains("dedupe keys"));
}

#[test]
fn v0_5_3_coverage_matrix_tracks_all_milestone_leaves() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");

    for leaf in [
        "prompt guard verdict",
        "tool output compaction",
        "feature-to-test coverage matrix",
        "self-improvement prompt contract",
        "learning intent routing",
        "memory evidence tree lite",
        "natural-language schedule intent",
        "recurring follow-up triggers",
        "scheduler gate",
        "authorized scheduled automation",
        "proactive diagnostics",
    ] {
        assert!(matrix.contains(leaf), "missing coverage leaf: {leaf}");
    }
}

#[test]
fn v0_5_3_m2_docs_freeze_learning_intent_evidence() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-05-15-zen-agent-v0.5.3-m2-learning-intent-notes.md",
    );

    assert!(matrix.contains("| `v0.5.3` | self-improvement prompt contract | `V0.5.3-M2`"));
    assert!(matrix.contains("| `v0.5.3` | learning intent routing | `V0.5.3-M2`"));
    assert!(matrix.contains("crates/zen-agent-app/tests/learning_projection_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-service/tests/grpc_smoke.rs"));
    assert!(matrix.contains("covered | M2 frozen on 2026-05-17"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-17"));
    assert!(milestones.contains("controlled learning intent loop"));
    assert!(notes.contains("LearningIntentControl"));
    assert!(notes.contains("PROFILE_FACT_UPDATE"));
    assert!(notes.contains("SKILL_CANDIDATE"));
    assert!(notes.contains("does not activate skill"));
}

#[test]
fn v0_5_3_m3_docs_freeze_memory_evidence_contract_and_operator_notes() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-05-15-zen-agent-v0.5.3-m3-memory-evidence-notes.md",
    );

    assert!(matrix.contains("| `v0.5.3` | memory evidence tree lite | `V0.5.3-M3`"));
    assert!(matrix.contains("crates/zen-agent-domain/tests/memory_domain_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-adapters/tests/sqlite_memory_runtime_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/background_job_runtime_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-cli/tests/cli_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-tui/tests/tui_smoke.rs"));
    assert!(matrix.contains("| covered |"));
    assert!(milestones.contains("### V0.5.3-M3：Memory Evidence Tree Lite"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-17"));
    assert!(milestones.contains("Memory Evidence Tree Lite"));
    assert!(notes.contains("content-addressed"));
    assert!(notes.contains("ADMITTED + ACCEPTED"));
    assert!(notes.contains("do not own truth"));
}

#[test]
fn v0_5_3_m4_docs_freeze_schedule_intent_contract_and_operator_notes() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-05-15-zen-agent-v0.5.3-m4-schedule-intent-notes.md",
    );

    assert!(matrix.contains("| `v0.5.3` | natural-language schedule intent | `V0.5.3-M4`"));
    assert!(matrix.contains("crates/zen-agent-domain/tests/stewardship_domain_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-adapters/tests/sqlite_stewardship_store_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-service/tests/grpc_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-cli/tests/cli_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-tui/tests/tui_smoke.rs"));
    assert!(matrix.contains("M4 schedule intent proposal/review layer"));
    assert!(milestones.contains("### V0.5.3-M4：Natural-language schedule intent"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-17"));
    assert!(milestones.contains("watch_trigger_created=false"));
    assert!(milestones.contains("aggregated diagnostics reports schedule intent counts"));
    assert!(notes.contains("proposal and review layer"));
    assert!(notes.contains("watch_trigger_created=false"));
    assert!(notes.contains("M5 owns recurring trigger creation"));
}

#[test]
fn v0_5_3_m5_docs_freeze_recurring_trigger_contract_and_operator_notes() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-05-15-zen-agent-v0.5.3-m5-recurring-trigger-notes.md",
    );

    assert!(matrix.contains("| `v0.5.3` | recurring follow-up triggers | `V0.5.3-M5`"));
    assert!(matrix.contains("| `v0.5.3` | scheduler gate | `V0.5.3-M5`"));
    assert!(matrix.contains("crates/zen-agent-app/tests/service_shell_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-proto/tests/proto_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-service/tests/grpc_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-cli/tests/cli_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-tui/tests/tui_smoke.rs"));
    assert!(matrix.contains("M5 recurring trigger lifecycle frozen on 2026-05-17"));
    assert!(matrix.contains("M5 scheduler gate paused/throttled evidence frozen on 2026-05-17"));
    assert!(milestones.contains("### V0.5.3-M5：Recurring follow-up triggers 与 scheduler gate"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-17"));
    assert!(milestones.contains("recurring trigger with scheduler gate"));
    assert!(milestones
        .contains("M5 不执行工具、不发送 channel message、不创建 scheduled automation run"));
    assert!(
        milestones.contains("aggregated diagnostics reports recurring trigger gate and next due")
    );
    assert!(notes.contains("service-owned watch trigger truth"));
    assert!(notes.contains("PAUSED"));
    assert!(notes.contains("THROTTLED"));
    assert!(notes
        .contains("M6 owns any delivery, tool execution, approval escalation, or autonomy action"));
}

#[test]
fn v0_5_3_m6_docs_freeze_authorized_scheduled_automation_contract_and_operator_notes() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let notes = read_workspace_file(
        "docs/operations/2026-05-15-zen-agent-v0.5.3-m6-authorized-scheduled-automation-notes.md",
    );

    assert!(matrix.contains("| `v0.5.3` | authorized scheduled automation | `V0.5.3-M6`"));
    assert!(matrix.contains("crates/zen-agent-app/tests/autonomy_policy_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/channel_delivery_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs"));
    assert!(matrix.contains("crates/zen-agent-app/tests/stewardship_memory_link_smoke.rs"));
    assert!(matrix.contains("M6 authorized scheduled automation frozen on 2026-05-17"));
    assert!(milestones.contains("### V0.5.3-M6：Authorized scheduled automation execution"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-17。M6 freezes authorized scheduled automation execution; M8 owns release closure, operator docs, known limitations, rollback boundary, and v0.6 entry criteria."));
    assert!(notes.contains("OBSERVE_ONLY"));
    assert!(notes.contains("DRAFT_ONLY"));
    assert!(notes.contains("ASK_BEFORE_ACTION"));
    assert!(notes.contains("SCOPED_AUTO_ACTION"));
    assert!(notes.contains("delivery outbox"));
    assert!(notes.contains("tool policy"));
    assert!(notes.contains("sandbox"));
    assert!(notes.contains("budget"));
    assert!(notes.contains("approval"));
    assert!(notes.contains("audit evidence"));
    assert!(notes.contains("M8 owns release closure"));
}

#[test]
fn v0_5_3_m8_docs_freeze_release_closure_operator_limits_rollback_and_v0_6_entry() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.5/v0.5.3/2026-05-15-zen-agent-v0.5.3-design.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.5/v0.5.3/2026-05-18-zen-agent-v0.5.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-18-zen-agent-v0.5.3-rollback-boundary.md");

    assert!(milestones
        .contains("### V0.5.3-M8：Proactive diagnostics、operator docs 与 release closure"));
    assert!(milestones.contains("**状态：** 已实现。2026-05-18"));
    assert!(milestones.contains(
        "2026-05-15-zen-agent-v0.5.3-m8-release-closure-proactive-runtime-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-18-zen-agent-v0.5.3-release-closure.md"));
    assert!(milestones.contains("2026-05-18-zen-agent-v0.5.3-operator-guide.md"));
    assert!(milestones.contains("2026-05-18-zen-agent-v0.5.3-known-limitations.md"));
    assert!(milestones.contains("2026-05-18-zen-agent-v0.5.3-rollback-boundary.md"));

    assert!(matrix.contains("| `v0.5.3` | proactive diagnostics | `V0.5.3-M8`"));
    assert!(matrix.contains("crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-service/tests/grpc_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-cli/tests/cli_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-tui/tests/tui_smoke.rs"));
    assert!(matrix.contains("bins/zen-agent-service/tests/release_closure_smoke.rs"));
    assert!(matrix.contains("covered | M8 release closure frozen on 2026-05-18"));

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Proactive Diagnostics Contract"));
    assert!(closure.contains("## Memory Evidence Tree Lite Contract"));
    assert!(closure.contains("content-addressed id"));
    assert!(closure.contains("provenance metadata"));
    assert!(closure.contains("deterministic ingest transaction"));
    assert!(closure.contains("lifecycle states"));
    assert!(closure.contains("goal/session/workspace retrieval"));
    assert!(closure.contains("background job derivation"));
    assert!(closure.contains("## M7 Defer Boundary"));
    assert!(closure.contains("## v0.6 Entry Criteria"));

    assert!(operator.contains("GetAggregatedDiagnostics"));
    assert!(operator.contains("ListScheduledAutomationRuns"));
    assert!(operator.contains("ExecuteScheduledAutomationRuns"));
    assert!(operator.contains("prompt guard verdicts"));
    assert!(operator.contains("tool compaction evidence"));
    assert!(operator.contains("degraded sections"));

    assert!(limitations.contains("no second real channel pilot"));
    assert!(limitations.contains("no browser/voice/ACP/MCP server"));
    assert!(limitations.contains("no tool dialect abstraction"));
    assert!(limitations.contains("deterministic local evidence"));

    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("prompt guard verdict evidence"));
    assert!(rollback.contains("compaction projections"));
    assert!(rollback.contains("scheduled automation runs"));
    assert!(rollback.contains("goal memory link evidence"));

    assert!(design.contains("v0.5.3` release closure freezes proactive diagnostics"));
    assert!(design.contains("M7 defer boundary"));
}

#[test]
fn v0_6_0_m4_docs_freeze_release_closure_operator_limits_rollback_and_matrix() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.0/2026-05-20-zen-agent-v0.6.0-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.0/2026-05-20-zen-agent-v0.6.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-20-zen-agent-v0.6.0-rollback-boundary.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(
        milestones.contains("### V0.6.0-M4：Release closure, operator docs, and rollback boundary")
    );
    assert!(milestones.contains(
        "2026-05-20-zen-agent-v0.6.0-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));

    assert!(matrix.contains("| `v0.6.0` | backend dispatch foundation | `V0.6.0-M1`"));
    assert!(matrix.contains("| `v0.6.0` | read-only filesystem list/glob tools | `V0.6.0-M2`"));
    assert!(matrix
        .contains("| `v0.6.0` | native filesystem grep and large output boundary | `V0.6.0-M3`"));
    assert!(matrix.contains("| `v0.6.0` | release closure, operator docs, known limitations, and rollback boundary | `V0.6.0-M4`"));
    assert!(matrix.contains("covered | M4 release closure frozen on 2026-05-20"));

    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("tools: registered=8 visible=8 conflicts=0"));
    assert!(operator.contains("tool_compaction: rule=json_field_prune"));
    assert!(limitations.contains("no MCP stdio tool source"));
    assert!(rollback.contains("native.fs.write approval requirements"));
    assert!(hermes.contains("workspace file list"));
    assert!(hermes.contains("workspace file glob"));
    assert!(hermes.contains("workspace text grep"));
    assert!(hermes.contains("No Hermes parity claim"));
}

#[test]
fn v0_6_1_m4_docs_freeze_readiness_operator_limits_rollback_and_matrix() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1/2026-05-21-zen-agent-v0.6.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1/2026-05-21-zen-agent-v0.6.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1-rollback-boundary.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(
        milestones.contains("### V0.6.1-M4：Release closure, operator docs, and rollback boundary")
    );
    assert!(milestones.contains(
        "2026-05-21-zen-agent-v0.6.1-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));

    assert!(matrix.contains("| `v0.6.1` | readiness snapshot foundation | `V0.6.1-M1`"));
    assert!(matrix.contains("| `v0.6.1` | provider prompt tool skill policy sandbox budget readiness checks | `V0.6.1-M2`"));
    assert!(matrix
        .contains("| `v0.6.1` | shell/path hardening and readiness JSON surface | `V0.6.1-M3`"));
    assert!(matrix.contains("| `v0.6.1` | release closure, operator docs, known limitations, rollback boundary, and serialized regression | `V0.6.1-M4`"));

    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("readiness:"));
    assert!(operator.contains("side_effects: none"));
    assert!(limitations.contains("no plugin-provided tools"));
    assert!(rollback.contains("readiness JSON fields"));
    assert!(hermes.contains("dry-run readiness"));
    assert!(hermes.contains("operator JSON readiness"));
    assert!(hermes.contains("No Hermes parity claim"));
}

#[test]
fn v0_6_1_5_m4_docs_freeze_compression_operator_limits_rollback_and_matrix() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1.5/2026-05-21-zen-agent-v0.6.1.5-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.1.5/2026-05-21-zen-agent-v0.6.1.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.1.5-rollback-boundary.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones
        .contains("### V0.6.1.5-M4：Release closure, operator docs, and rollback boundary"));
    assert!(milestones.contains(
        "2026-05-21-zen-agent-v0.6.1.5-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));

    assert!(matrix.contains("| `v0.6.1.5` | compression layer contract and checkpoint evidence foundation | `V0.6.1.5-M1`"));
    assert!(matrix.contains(
        "| `v0.6.1.5` | microcompact and session memory checkpoint workflow | `V0.6.1.5-M2`"
    ));
    assert!(matrix.contains("| `v0.6.1.5` | reactive prompt-too-long retry and operator evidence surface | `V0.6.1.5-M3`"));
    assert!(matrix.contains("| `v0.6.1.5` | release closure, operator docs, known limitations, rollback boundary, and serialized regression | `V0.6.1.5-M4`"));

    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("compression: checkpoint="));
    assert!(operator.contains("side_effects=none"));
    assert!(limitations.contains("no plugin-provided tools"));
    assert!(rollback.contains("checkpoint rows"));
    assert!(hermes.contains("long-session compression layering"));
    assert!(hermes.contains("No Hermes parity claim"));
}

#[test]
fn v0_6_2_m4_docs_freeze_mcp_pilot_operator_limits_rollback_and_matrix() {
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.2/2026-05-21-zen-agent-v0.6.2-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.2/2026-05-21-zen-agent-v0.6.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-21-zen-agent-v0.6.2-rollback-boundary.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(
        milestones.contains("### V0.6.2-M4：Release closure, operator docs, and rollback boundary")
    );
    assert!(milestones.contains(
        "2026-05-21-zen-agent-v0.6.2-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));

    assert!(matrix
        .contains("| `v0.6.2` | MCP stdio config and static readiness foundation | `V0.6.2-M1`"));
    assert!(matrix.contains(
        "| `v0.6.2` | MCP stdio catalog normalization and composite registry source | `V0.6.2-M2`"
    ));
    assert!(matrix.contains("| `v0.6.2` | MCP resource read, tool invoke audit, and operator diagnostics surface | `V0.6.2-M3`"));
    assert!(matrix.contains("| `v0.6.2` | release closure, operator docs, known limitations, rollback boundary, and serialized regression | `V0.6.2-M4`"));

    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("MCP Readiness Evidence"));
    assert!(operator.contains("MCP Diagnostics Evidence"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no plugin-provided tools"));
    assert!(rollback.contains("MCP resource read evidence"));
    assert!(hermes.contains("MCP stdio read-only tool source pilot"));
    assert!(hermes.contains("No Hermes parity claim"));
}

#[test]
fn v0_6_3_m4_docs_freeze_credential_profile_trust_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.3/2026-05-22-zen-agent-v0.6.3-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("### V0.6.3-M4：External source trust policy and release closure"));
    assert!(milestones.contains("**Status (2026-05-22):** 已完成 / focused regression passed"));
    assert!(matrix.contains("| `v0.6.3` | credential pool, provider profiles, external source trust policy, release closure, operator docs, known limitations, rollback boundary, and serialized regression | `V0.6.3-M4`"));
    assert!(matrix.contains("covered | M4 release closure frozen on 2026-05-22"));
    assert!(hermes.contains("credential/profile/trust baseline"));
    assert!(hermes.contains("no OAuth parity"));
    assert!(hermes.contains("no plugin tool parity"));
}

#[test]
fn v0_6_4_m4_docs_freeze_hook_governance_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.4/2026-05-22-zen-agent-v0.6.4-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.4/2026-05-22-zen-agent-v0.6.4-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-22-zen-agent-v0.6.4-rollback-boundary.md");
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("### V0.6.4-M4："));
    assert!(milestones.contains(
        "2026-05-22-zen-agent-v0.6.4-m4-hook-lifecycle-release-closure-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.6.4` | hook vocabulary, readiness, governance, registry, diagnostics, audit-only observation, release closure, operator docs, known limitations, rollback boundary, and serialized regression | `V0.6.4-M4`"));
    assert!(hermes.contains("hook lifecycle governance baseline"));
    assert!(hermes.contains("no hook execution parity"));
    assert!(hermes.contains("no plugin tool parity"));
    assert!(hermes.contains("no write/patch/git parity"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("hook.lifecycle"));
    assert!(limitations.contains("no hook execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
}

#[test]
fn v0_6_5_m4_docs_freeze_mcp_skills_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-23-zen-agent-v0.6.5-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-23-zen-agent-v0.6.5-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("### V0.6.5-M4："));
    assert!(milestones.contains(
        "2026-05-23-zen-agent-v0.6.5-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.6.5` | MCP + skills hardening release closure, operator docs, rollback boundary, compatibility/coverage matrix, and serialized regression | `V0.6.5-M4`"));
    assert!(hermes.contains("MCP + local skills readiness closure"));
    assert!(hermes.contains("no MCP HTTP/SSE"));
    assert!(hermes.contains("no OAuth"));
    assert!(hermes.contains("no remote marketplace"));
    assert!(hermes.contains("no plugin tools"));
    assert!(hermes.contains("no skill executable tools"));
    assert!(hermes.contains("no write/patch/git"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("MCP Readiness Evidence"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_6_6_m4_docs_freeze_executable_pilot_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-24-zen-agent-v0.6.6-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-24-zen-agent-v0.6.6-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("### V0.6.6-M4："));
    assert!(milestones.contains(
        "2026-05-24-zen-agent-v0.6.6-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.6.6` | local plugin and skill executable pilot release closure, operator docs, rollback boundary, compatibility/coverage matrix, and serialized regression | `V0.6.6-M4`"));
    assert!(hermes.contains("local plugin and skill executable pilot"));
    assert!(hermes.contains("no remote marketplace"));
    assert!(hermes.contains("no OAuth"));
    assert!(hermes.contains("no MCP HTTP/SSE"));
    assert!(hermes.contains("no write/patch/git"));
    assert!(hermes.contains("no hook execution"));
    assert!(hermes.contains("no subagent"));
    assert!(hermes.contains("no browser"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("Executable Source Readiness"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_6_7_m4_docs_freeze_coder_mutation_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.6/v0.6.7/2026-05-24-zen-agent-v0.6.7-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.6/v0.6.7/2026-05-25-zen-agent-v0.6.7-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.6.7-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.6.7-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("### V0.6.7-M4："));
    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.6.7-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.6.7` | previewed coder mutation release closure, operator docs, rollback boundary, compatibility/coverage matrix, and serialized regression | `V0.6.7-M4`"));
    assert!(hermes.contains("previewed coder mutation baseline"));
    assert!(hermes.contains("no mutating Git"));
    assert!(hermes.contains("no remote SCM/PR"));
    assert!(hermes.contains("no automatic rollback"));
    assert!(hermes.contains("no package manager mutation"));
    assert!(hermes.contains("no AST-aware refactor"));
    assert!(hermes.contains("no arbitrary shell repair"));
    assert!(hermes.contains("no subagent"));
    assert!(hermes.contains("no browser"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("Coder Mutation Readiness"));
    assert!(limitations.contains("no Git commit/push/reset"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_0_m4_docs_freeze_ecosystem_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.0/2026-05-25-zen-agent-v0.7.0-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.0/2026-05-25-zen-agent-v0.7.0-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.0-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.7.0-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.7.0-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.0` |"));
    assert!(matrix.contains("`V0.7.0-M4`"));
    assert!(hermes.contains("local tools ecosystem productization"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(closure.contains("## Verification Status"));
    assert!(closure.contains(
        "docs/operations/2026-05-25-zen-agent-v0.7.0-m1-local-ecosystem-snapshot-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-25-zen-agent-v0.7.0-m2-skill-authoring-readiness-notes.md"
    ));
    assert!(closure.contains("docs/operations/2026-05-25-zen-agent-v0.7.0-m3-mcp-operator-workflow-and-executable-lifecycle-notes.md"));
    assert!(operator.contains("## Inspect Local Ecosystem"));
    assert!(limitations.contains("no MCP HTTP/SSE"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no subagent"));
    assert!(limitations.contains("no scheduler"));
    assert!(limitations.contains("no browser/computer"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(limitations.contains("no Git mutation"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no AST-aware refactor"));
    assert!(limitations.contains("no arbitrary shell repair"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_1_m4_docs_freeze_transport_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.1/2026-05-25-zen-agent-v0.7.1-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.1/2026-05-25-zen-agent-v0.7.1-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-25-zen-agent-v0.7.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-25-zen-agent-v0.7.1-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-25-zen-agent-v0.7.1-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.1` |"));
    assert!(matrix.contains("`V0.7.1-M4`"));
    assert!(hermes.contains("MCP HTTP/SSE transport expansion"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(closure.contains("## Verification Status"));
    assert!(closure.contains(
        "docs/operations/2026-05-25-zen-agent-v0.7.1-m1-transport-vocabulary-and-config-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-25-zen-agent-v0.7.1-m2-http-sse-client-adapters-and-check-evidence-notes.md"
    ));
    assert!(closure.contains(
        "docs/operations/2026-05-25-zen-agent-v0.7.1-m3-catalog-tool-execution-and-operator-surfaces-notes.md"
    ));
    assert!(operator.contains("## Configure HTTP/SSE MCP Server"));
    assert!(limitations.contains("no MCP OAuth"));
    assert!(limitations.contains("no remote marketplace"));
    assert!(limitations.contains("no remote registry"));
    assert!(limitations.contains("no remote install"));
    assert!(limitations.contains("no automatic endpoint discovery"));
    assert!(limitations.contains("no subagent"));
    assert!(limitations.contains("no scheduler"));
    assert!(limitations.contains("no browser/computer"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no AST-aware refactor"));
    assert!(limitations.contains("no arbitrary shell repair"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_2_m4_docs_freeze_remote_registry_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.2/2026-05-26-zen-agent-v0.7.2-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.2/2026-05-26-zen-agent-v0.7.2-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.2-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-26-zen-agent-v0.7.2-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-26-zen-agent-v0.7.2-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.2` |"));
    assert!(matrix.contains("`V0.7.2-M1`"));
    assert!(matrix.contains("`V0.7.2-M2`"));
    assert!(matrix.contains("`V0.7.2-M3`"));
    assert!(matrix.contains("`V0.7.2-M4`"));
    assert!(hermes.contains("remote registry / marketplace governance baseline"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("## Configure Remote Registry Source"));
    assert!(limitations.contains("no remote install"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_3_m4_docs_freeze_task_graph_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.3/2026-05-26-zen-agent-v0.7.3-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.3/2026-05-26-zen-agent-v0.7.3-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-26-zen-agent-v0.7.3-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-26-zen-agent-v0.7.3-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-26-zen-agent-v0.7.3-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.3` |"));
    assert!(matrix.contains("`V0.7.3-M2`"));
    assert!(matrix.contains("`V0.7.3-M3`"));
    assert!(matrix.contains("`V0.7.3-M4`"));
    assert!(hermes.contains("delegation / subagent task graph baseline"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("## Inspect Task Graph"));
    assert!(limitations.contains("no free subagent"));
    assert!(limitations.contains("no cross-workspace delegation"));
    assert!(limitations.contains("no automatic rollback execution"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_4_m4_docs_freeze_scheduler_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.4/2026-05-27-zen-agent-v0.7.4-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.4/2026-05-27-zen-agent-v0.7.4-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-27-zen-agent-v0.7.4-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-27-zen-agent-v0.7.4-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-27-zen-agent-v0.7.4-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.4` |"));
    assert!(matrix.contains("`V0.7.4-M1`"));
    assert!(matrix.contains("`V0.7.4-M2`"));
    assert!(matrix.contains("`V0.7.4-M3`"));
    assert!(matrix.contains("`V0.7.4-M4`"));
    assert!(hermes.contains("scheduler / cron productization"));
    assert!(hermes.contains("service-owned schedule truth"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(hermes.contains("no arbitrary cron shell"));
    assert!(hermes.contains("no scheduled subagent executor"));
    assert!(hermes.contains("no cross-workspace scheduled execution"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("## Run Scheduler Tick"));
    assert!(limitations.contains("no arbitrary cron shell"));
    assert!(limitations.contains("no scheduled subagent executor"));
    assert!(limitations.contains("no provider/channel expansion"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_5_m4_docs_freeze_anthropic_provider_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.5/2026-05-27-zen-agent-v0.7.5-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.5/2026-05-28-zen-agent-v0.7.5-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.5-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-28-zen-agent-v0.7.5-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-28-zen-agent-v0.7.5-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.5` |"));
    assert!(matrix.contains("`V0.7.5-M1`"));
    assert!(matrix.contains("`V0.7.5-M2`"));
    assert!(matrix.contains("`V0.7.5-M3`"));
    assert!(matrix.contains("`V0.7.5-M4`"));
    assert!(hermes.contains("Anthropic provider family pilot"));
    assert!(hermes.contains("service-owned provider profile truth"));
    assert!(hermes.contains("no Hermes/OpenHarness parity"));
    assert!(hermes.contains("no channel expansion"));
    assert!(hermes.contains("no multi-provider expansion"));
    assert!(hermes.contains("no OAuth"));
    assert!(hermes.contains("no streaming runtime"));
    assert!(hermes.contains("no vision/image/audio/computer use"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("## Run Explicit Provider Check"));
    assert!(limitations.contains("no channel expansion"));
    assert!(limitations.contains("no streaming runtime"));
    assert!(limitations.contains("no CLI/TUI local provider calls"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_6_m4_docs_freeze_feishu_channel_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.6/2026-05-28-zen-agent-v0.7.6-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.6/2026-05-28-zen-agent-v0.7.6-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-05-28-zen-agent-v0.7.6-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-05-28-zen-agent-v0.7.6-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4 | Release Closure"));
    assert!(milestones.contains(
        "2026-05-28-zen-agent-v0.7.6-m4-release-closure-operator-docs-rollback-implementation-plan.md"
    ));
    assert!(matrix.contains("| `v0.7.6` |"));
    assert!(matrix.contains("`V0.7.6-M1`"));
    assert!(matrix.contains("`V0.7.6-M2`"));
    assert!(matrix.contains("`V0.7.6-M3`"));
    assert!(matrix.contains("`V0.7.6-M4`"));
    assert!(hermes.contains("Feishu channel production pilot"));
    assert!(hermes.contains("service-owned channel truth"));
    assert!(hermes.contains("no Hermes/OpenHands parity"));
    assert!(hermes.contains("no multi-channel expansion"));
    assert!(hermes.contains("no OAuth"));
    assert!(hermes.contains("no provider streaming runtime"));
    assert!(closure.contains("## Verification Status"));
    assert!(operator.contains("## Run Explicit Feishu Transport Check"));
    assert!(operator.contains("## Review Binding Queue"));
    assert!(limitations.contains("no OAuth"));
    assert!(limitations.contains("no rich text"));
    assert!(limitations.contains("no CLI/TUI local Feishu calls"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(validation.contains("## Serialized Workspace Validation"));
}

#[test]
fn v0_7_8_m4_docs_freeze_managed_runtime_operator_limits_rollback_and_matrix() {
    let milestones = read_workspace_file(
        "docs/architecture/v0.7/v0.7.8/2026-06-04-zen-agent-v0.7.8-development-milestones.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let closure = read_workspace_file(
        "docs/architecture/v0.7/v0.7.8/2026-06-05-zen-agent-v0.7.8-release-closure.md",
    );
    let operator =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-06-05-zen-agent-v0.7.8-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-06-05-zen-agent-v0.7.8-m4-release-validation-notes.md",
    );
    let hermes =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(milestones.contains("M4：Release Closure And Operator Surfaces"));
    assert!(milestones.contains(
        "2026-06-05-zen-agent-v0.7.8-m4-release-closure-operator-surfaces-implementation-plan.md"
    ));
    assert!(
        matrix.contains("| `v0.7.8` | release closure for Progressive Managed Runtime Bootstrap")
    );
    assert!(matrix.contains("`V0.7.8-M1`"));
    assert!(matrix.contains("`V0.7.8-M2`"));
    assert!(matrix.contains("`V0.7.8-M3`"));
    assert!(matrix.contains("`V0.7.8-M4`"));
    assert!(hermes.contains("Progressive Managed Runtime Bootstrap"));
    assert!(hermes.contains("service-owned Node/Python runtime resolution"));
    assert!(hermes.contains("no Hermes/OpenHands parity"));
    assert!(hermes.contains("no package-manager install"));
    assert!(hermes.contains("no CLI/TUI local PATH scanning"));
    assert!(closure.contains("Progressive Managed Runtime Bootstrap"));
    assert!(closure.contains("service-owned gRPC/CLI/TUI runtime status"));
    assert!(operator.contains("## List Managed Runtime Status"));
    assert!(operator.contains("## Run Explicit Managed Runtime Bootstrap"));
    assert!(limitations.contains("no default runtime download"));
    assert!(limitations.contains("no package manager mutation"));
    assert!(limitations.contains("no CLI/TUI local checksum truth"));
    assert!(rollback.contains("## Preserve During Rollback"));
    assert!(rollback.contains("must not run bootstrap automatically"));
    assert!(validation.contains("M4 Release Validation"));
}
