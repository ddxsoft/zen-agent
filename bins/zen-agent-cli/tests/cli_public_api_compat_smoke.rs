//! Crate-external compile smoke for critical v0.17.1 public signatures.
//!
//! This does not execute the bound call sites; it only freezes that the symbols
//! remain importable from outside `zen-agent-cli` with the expected types.

use zen_agent_cli::{
    build_explicit_skill_feedback_request, format_diagnostics, format_readiness,
    format_runtime_event_line, format_skill_effectiveness_feedback, run_status_command,
    run_tasks_command, CliTerminalOutput, SkillEffectivenessFeedbackView,
    SkillFeedbackEvidenceView,
};

#[test]
fn critical_v0_17_1_public_signatures_compile_from_external_crate() {
    let _: fn(&zen_agent_cli::client::RuntimeEventSnapshot) -> String = format_runtime_event_line;
    let _: fn(&zen_agent_cli::client::SessionDiagnosticsSnapshot) -> String = format_diagnostics;
    let _: fn(&zen_agent_cli::client::ReadinessSnapshot) -> String = format_readiness;
    let _: Option<CliTerminalOutput> = None;
    let _: Option<zen_agent_cli::chat_repl::ChatCommandArgs> = None;
    let _: Option<SkillFeedbackEvidenceView<'static>> = None;
    let _: Option<SkillEffectivenessFeedbackView<'static>> = None;
    let _: fn(
        &zen_agent_cli::client::SkillEffectivenessFeedbackSnapshot,
    ) -> String = format_skill_effectiveness_feedback;
    let _: fn(
        String,
        Option<String>,
        zen_agent_cli::client::ExplicitSkillFeedbackChoice,
    ) -> anyhow::Result<zen_agent_cli::client::RecordExplicitSkillFeedbackRequest> =
        build_explicit_skill_feedback_request;

    // Keep typed async call-sites without executing them.
    let _ = status_command_call_site;
    let _ = tasks_command_call_site;
}

async fn status_command_call_site(endpoint: String) -> anyhow::Result<String> {
    run_status_command(endpoint).await
}

async fn tasks_command_call_site(endpoint: String) -> anyhow::Result<String> {
    run_tasks_command(endpoint).await
}

#[test]
fn m1_frozen_public_api_lines_remain_present_in_fixture() {
    let frozen = include_str!("fixtures/v0.17.1-public-api.txt");
    assert!(frozen.contains("pub async fn zen_agent_cli::run_status_command"));
    assert!(frozen.contains("pub fn zen_agent_cli::format_runtime_event_line"));
    assert!(frozen.contains("pub mod zen_agent_cli::chat_repl"));
    assert!(frozen.lines().count() >= 800);
}
