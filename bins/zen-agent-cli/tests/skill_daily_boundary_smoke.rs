const OUTPUT_RS: &str = include_str!("../src/output/mod.rs");
const COMMANDS_RS: &str = include_str!("../src/commands/mod.rs");
const SKILLS_DISPATCH_RS: &str = include_str!("../src/dispatch/skills.rs");
const CHAT_REPL_RS: &str = include_str!("../src/chat_repl.rs");

#[test]
fn daily_plan_helpers_use_typed_client_only() {
    let formatters = between(
        OUTPUT_RS,
        "pub fn format_skill_daily_plan",
        "pub fn format_skill_daily_plan_json",
    );
    let request_helper = between(
        COMMANDS_RS,
        "pub(crate) async fn request_skill_daily_plan",
        "pub async fn fetch_channel_delivery_worker_status",
    );

    assert!(request_helper.contains("preview_skill_daily_plan"));
    assert_no_forbidden_daily_capability(formatters);
    assert_no_forbidden_daily_capability(request_helper);
}

#[test]
fn cli_and_chat_daily_discovery_do_not_gain_local_truth_or_execution() {
    let catalog = between(
        SKILLS_DISPATCH_RS,
        "async fn dispatch_catalog",
        "async fn dispatch_packages",
    );
    let cli_skills = between(
        catalog,
        "SkillsCommand::Explain {",
        "SkillsCommand::Create {",
    );
    let chat_slash = between(
        CHAT_REPL_RS,
        "async fn handle_slash_command",
        "async fn respond_to_latest_approval",
    );

    assert!(cli_skills.contains(".recommend_skills("));
    assert!(cli_skills.contains("serde_json::to_value(&snapshot)"));
    assert!(chat_slash.contains("run_skills_recommend_plan_command"));
    assert!(chat_slash.contains("run_skills_focus_plan_command"));
    assert_no_forbidden_daily_capability(cli_skills);
    assert_no_forbidden_daily_capability(chat_slash);
    assert!(!chat_slash.contains(".recommend_skills("));
}

#[test]
fn chat_skill_usage_requires_review_and_confirmation() {
    let chat_slash = between(
        CHAT_REPL_RS,
        "async fn handle_slash_command",
        "async fn respond_to_latest_approval",
    );
    let legacy_skill_arm = between(
        chat_slash,
        "ChatSlashCommand::Skill(raw_directive)",
        "ChatSlashCommand::Unknown(command)",
    );
    let recommend_arm = between(
        chat_slash,
        "ChatSlashCommand::SkillRecommend(explicit_prompt)",
        "ChatSlashCommand::SkillExplain(name)",
    );
    let explain_arm = between(
        chat_slash,
        "ChatSlashCommand::SkillExplain(name)",
        "ChatSlashCommand::Skill(raw_directive)",
    );

    assert!(!chat_slash.contains("attach_session_skill"));
    assert!(chat_slash.contains(".prepare_skill_use("));
    assert!(chat_slash.contains(".confirm_skill_use("));
    assert!(legacy_skill_arm.contains("detach_session_skill"));
    assert!(!recommend_arm.contains("attach_session_skill"));
    assert!(!recommend_arm.contains("detach_session_skill"));
    assert!(!explain_arm.contains("attach_session_skill"));
    assert!(!explain_arm.contains("detach_session_skill"));
}

fn assert_no_forbidden_daily_capability(source: &str) {
    for forbidden in [
        "list_skill_catalog(",
        "std::fs",
        "tokio::fs",
        "read_transcript",
        "inspect_session",
        "std::process::Command",
        "tokio::process::Command",
        "set_skill_package_state",
        "activate_skill_version",
        "import_skill",
        "rollback_skill",
        "command_hint.parse",
        "command_hint.split",
    ] {
        assert!(
            !source.contains(forbidden),
            "daily discovery gained forbidden capability: {forbidden}"
        );
    }
}

#[test]
fn skill_feedback_handlers_keep_service_truth_private_and_non_executing() {
    let feedback = include_str!("../src/skill_feedback.rs");
    for forbidden in ["negative_ratio", "0.30", "0.60", "consider_disable =>"] {
        assert!(!feedback.contains(forbidden));
    }
    for forbidden in ["feedback_note", "--note", "--comment", "metadata_json"] {
        assert!(!feedback.contains(forbidden));
        assert!(!CHAT_REPL_RS.contains(forbidden));
    }
    for forbidden in [
        "set_skill_package_state(",
        "command_hint.parse",
        "std::process::Command",
    ] {
        assert!(!feedback.contains(forbidden));
    }
    assert!(feedback.contains("fields.remove(\"session_id\")"));
    assert!(feedback.contains("fields.remove(\"task_id\")"));
}

fn between<'a>(source: &'a str, start: &str, end: &str) -> &'a str {
    let start_index = source.find(start).expect("start marker should exist");
    let tail = &source[start_index..];
    let end_index = tail.find(end).expect("end marker should exist");
    &tail[..end_index]
}
