mod support;

use std::collections::VecDeque;

use zen_agent_cli::chat_repl::{
    bounded_latest_prompt, parse_chat_slash_command, resolve_chat_io_mode,
    run_chat_command_captured, run_repl_chat_with_reader, run_repl_chat_with_reader_observed,
    ChatCommandArgs, ChatDailyPlanRequestObservation, ChatEventModeArg, ChatIoMode, ChatLineReader,
    ChatSlashCommand, ChatTerminalState,
};

struct VecChatLineReader {
    lines: VecDeque<String>,
}

impl VecChatLineReader {
    fn from_lines<I, S>(lines: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            lines: lines.into_iter().map(Into::into).collect(),
        }
    }
}

impl ChatLineReader for VecChatLineReader {
    fn read_line(&mut self, _prompt: &str) -> anyhow::Result<Option<String>> {
        Ok(self.lines.pop_front())
    }

    fn add_history_entry(&mut self, _line: &str) -> anyhow::Result<()> {
        Ok(())
    }
}

#[test]
fn chat_mode_prefers_message_over_terminal_repl() {
    let args = ChatCommandArgs {
        session_id: None,
        skill_names: vec![],
        event_mode: ChatEventModeArg::Stream,
        message: Some("hello from flag".to_string()),
        positional_message: Some("hello positional".to_string()),
    };

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::OneShot("hello from flag".to_string()));
}

#[test]
fn chat_mode_uses_positional_message_for_one_shot() {
    let args = ChatCommandArgs {
        session_id: None,
        skill_names: vec![],
        event_mode: ChatEventModeArg::Stream,
        message: None,
        positional_message: Some("hello positional".to_string()),
    };

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::OneShot("hello positional".to_string()));
}

#[test]
fn chat_mode_uses_repl_when_stdin_and_stdout_are_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::Repl);
}

#[test]
fn chat_mode_uses_stdin_line_when_stdin_is_not_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: false,
            stdout_is_terminal: true,
        },
    );

    assert_eq!(mode, ChatIoMode::StdinLine);
}

#[test]
fn chat_mode_errors_when_no_message_and_stdout_is_not_tty() {
    let args = ChatCommandArgs::default();

    let mode = resolve_chat_io_mode(
        &args,
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: false,
        },
    );

    assert_eq!(mode, ChatIoMode::FallbackError);
}

#[test]
fn slash_parser_accepts_required_commands() {
    assert_eq!(
        parse_chat_slash_command("/quit"),
        Some(ChatSlashCommand::Quit)
    );
    assert_eq!(
        parse_chat_slash_command("/exit"),
        Some(ChatSlashCommand::Quit)
    );
    assert_eq!(
        parse_chat_slash_command("/status"),
        Some(ChatSlashCommand::Status)
    );
    assert_eq!(
        parse_chat_slash_command("/session"),
        Some(ChatSlashCommand::Session)
    );
    assert_eq!(
        parse_chat_slash_command("/new"),
        Some(ChatSlashCommand::New)
    );
    assert_eq!(
        parse_chat_slash_command("/approve looks good"),
        Some(ChatSlashCommand::Approve(Some("looks good".to_string())))
    );
    assert_eq!(
        parse_chat_slash_command("/deny unsafe"),
        Some(ChatSlashCommand::Deny(Some("unsafe".to_string())))
    );
    assert_eq!(
        parse_chat_slash_command("/skills"),
        Some(ChatSlashCommand::Skills)
    );
    assert_eq!(
        parse_chat_slash_command("/skill recommend"),
        Some(ChatSlashCommand::SkillRecommend(None))
    );
    assert_eq!(
        parse_chat_slash_command("/skill recommend review rust"),
        Some(ChatSlashCommand::SkillRecommend(Some(
            "review rust".to_string()
        )))
    );
    assert_eq!(
        parse_chat_slash_command("/skill preview skill.rust"),
        Some(ChatSlashCommand::SkillPreview("skill.rust".to_owned()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill confirm proposal-1"),
        Some(ChatSlashCommand::SkillConfirm("proposal-1".to_owned()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill reject proposal-1"),
        Some(ChatSlashCommand::SkillReject("proposal-1".to_owned()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill explain skill.rust"),
        Some(ChatSlashCommand::SkillExplain("skill.rust".to_string()))
    );
    assert_eq!(
        parse_chat_slash_command("/skills extra"),
        Some(ChatSlashCommand::Unknown("/skills extra".to_string()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill explain skill.rust extra"),
        Some(ChatSlashCommand::Unknown(
            "/skill explain skill.rust extra".to_string()
        ))
    );
    assert_eq!(
        parse_chat_slash_command("/skill writer"),
        Some(ChatSlashCommand::Skill("/skill writer".to_string()))
    );
    assert_eq!(
        parse_chat_slash_command("/skill -writer"),
        Some(ChatSlashCommand::Skill("/skill -writer".to_string()))
    );
}

#[test]
fn parses_skill_feedback_commands_as_closed_typed_choices() {
    use zen_agent_cli::client::ExplicitSkillFeedbackChoice;

    for (raw, choice) in [
        (
            "/skill feedback skill.demo helpful",
            ExplicitSkillFeedbackChoice::Helpful,
        ),
        (
            "/skill feedback skill.demo unhelpful",
            ExplicitSkillFeedbackChoice::Unhelpful,
        ),
        (
            "/skill feedback skill.demo needs-review",
            ExplicitSkillFeedbackChoice::NeedsReview,
        ),
    ] {
        assert_eq!(
            parse_chat_slash_command(raw),
            Some(ChatSlashCommand::SkillFeedback {
                stable_skill_name: "skill.demo".to_owned(),
                choice,
            })
        );
    }
    assert_eq!(
        parse_chat_slash_command("/cancel"),
        Some(ChatSlashCommand::Cancel)
    );
    for malformed in [
        "/skill feedback",
        "/skill feedback skill.demo",
        "/skill feedback skill.demo future",
        "/skill feedback skill.demo helpful note",
    ] {
        assert!(matches!(
            parse_chat_slash_command(malformed),
            Some(ChatSlashCommand::Unknown(_))
        ));
    }
}

#[test]
fn chat_slash_latest_prompt_bound_preserves_unicode_scalars() {
    let prompt = format!("{}tail", "令".repeat(4_097));
    let bounded = bounded_latest_prompt(&prompt).expect("non-empty prompt");

    assert_eq!(bounded.chars().count(), 4_096);
    assert!(!bounded.contains('\u{FFFD}'));
    assert!(bounded.chars().all(|ch| ch == '令'));
}

#[tokio::test]
async fn one_shot_mode_prints_assistant_stdout() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs {
            message: Some("say hello from one shot".to_string()),
            ..ChatCommandArgs::default()
        },
        "",
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: true,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 0);
    assert!(output.stdout.to_lowercase().contains("hello"));
    assert!(!output.stdout.contains("session "));
    assert!(!output.stdout.contains("stdin line mode"));
    assert!(!output.stderr.contains("stub-echo:"));
    assert!(output.stderr.contains("session"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn stdin_line_mode_reads_pipe() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs::default(),
        "first line\n\nsecond line\n",
        ChatTerminalState {
            stdin_is_terminal: false,
            stdout_is_terminal: true,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 0);
    assert!(output.stdout.lines().count() >= 2);
    assert!(!output.stdout.contains("session "));
    assert!(!output.stdout.contains("stdin line mode"));
    assert!(!output.stderr.contains("stub-echo:"));
    assert!(output.stderr.contains("stdin line mode"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn non_tty_no_input_exits_with_hint() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let output = run_chat_command_captured(
        endpoint.clone(),
        ChatCommandArgs::default(),
        "",
        ChatTerminalState {
            stdin_is_terminal: true,
            stdout_is_terminal: false,
        },
    )
    .await?;

    assert_eq!(output.exit_code, 2);
    assert!(output.stdout.is_empty());
    assert!(output.stderr.contains("zen chat -m"));
    assert!(output.stderr.contains("zen prompt"));
    assert!(output.stderr.contains("zen-tui"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn repl_submits_two_turns_integration() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let mut reader = VecChatLineReader::from_lines(["hello one", "hello two", "/quit"]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    run_repl_chat_with_reader(
        endpoint.clone(),
        ChatCommandArgs::default(),
        &mut reader,
        &mut stdout,
        &mut stderr,
    )
    .await?;

    let stdout = String::from_utf8(stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");

    assert!(stdout.to_lowercase().contains("hello"));
    assert!(stdout.lines().count() >= 2);
    assert!(stderr.contains("zen chat REPL"));
    assert!(stderr.contains("session"));
    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn repl_slash_commands_write_status_to_stderr() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_daily_skill_test_server().await?;
    let mut reader = VecChatLineReader::from_lines([
        "/status",
        "/session",
        "/skill skill.safe-execution",
        "/skill confirm",
        "/status",
        "/skill -skill.safe-execution",
        "/approve",
        "/deny",
        "/new",
        "/wat",
        "/exit",
    ]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();

    run_repl_chat_with_reader(
        endpoint.clone(),
        ChatCommandArgs::default(),
        &mut reader,
        &mut stdout,
        &mut stderr,
    )
    .await?;

    let stdout = String::from_utf8(stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");

    assert!(
        stdout.is_empty(),
        "slash-only REPL should keep stdout empty"
    );
    assert!(stderr.contains("zen chat REPL"));
    assert!(stderr.contains("zen> "));
    assert!(stderr.contains("session "));
    assert!(stderr.contains("active: skill.safe-execution"));
    assert!(stderr.contains("active: none"));
    assert!(stderr.contains("no pending approval"));
    assert!(stderr.contains("unknown command /wat"));
    assert!(!stdout.contains("session "));
    assert!(!stdout.contains("skills:"));
    assert!(!stdout.contains("no pending approval"));
    assert!(!stdout.contains("unknown command"));

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_daily_recommend_chat_explicit_prompt_does_not_select_until_legacy_directive(
) -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) =
        support::spawn_test_server_with_active_skill("skill.cli-e2e").await?;
    let mut reader = VecChatLineReader::from_lines([
        "stale recent prompt",
        "/skill recommend review rust code",
        "/status",
        "/skill skill.cli-e2e",
        "/skill confirm",
        "/status",
        "/skill -skill.cli-e2e",
        "/status",
        "/quit",
    ]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut requests = Vec::new();
    {
        let mut observer =
            |request: &ChatDailyPlanRequestObservation| requests.push(request.clone());

        run_repl_chat_with_reader_observed(
            endpoint.clone(),
            ChatCommandArgs {
                skill_names: vec!["skill.cli-second".to_owned()],
                ..ChatCommandArgs::default()
            },
            &mut reader,
            &mut stdout,
            &mut stderr,
            &mut observer,
        )
        .await?;
    }

    let stdout = String::from_utf8(stdout).expect("stdout utf-8");
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");

    assert!(!stdout.is_empty());
    assert!(stderr.contains("mode: skill.daily_plan.recommendation"));
    assert!(stderr.contains("skill: skill.cli-e2e"));
    assert!(stderr.contains("command_hint: /skill skill.cli-e2e"));
    assert!(stderr.contains("requires_confirmation: true"));
    assert_eq!(requests.len(), 1);
    assert_eq!(
        requests[0].prompt_preview.as_deref(),
        Some("review rust code")
    );
    assert_eq!(requests[0].focus_skill_name, None);
    assert!(requests[0].active_skill_names.is_empty());
    assert_eq!(requests[0].limit, 5);
    assert!(stderr.contains("legacy_turn_overrides"));
    assert!(stderr.contains("skills: skill.cli-second"));
    assert!(stderr.contains("active: skill.cli-e2e"));
    assert!(stderr.contains("active: none"));

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_daily_recommend_chat_recent_prompt_and_no_prompt_paths() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let recent_prompt = "界".repeat(4_097);
    let mut reader =
        VecChatLineReader::from_lines([recent_prompt.as_str(), "/skill recommend", "/quit"]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut requests = Vec::new();
    {
        let mut observer =
            |request: &ChatDailyPlanRequestObservation| requests.push(request.clone());

        run_repl_chat_with_reader_observed(
            endpoint.clone(),
            ChatCommandArgs::default(),
            &mut reader,
            &mut stdout,
            &mut stderr,
            &mut observer,
        )
        .await?;
    }
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");
    assert!(stderr.contains("mode: skill.daily_plan.recommendation"));
    assert_eq!(requests.len(), 1);
    let observed_prompt = requests[0].prompt_preview.as_ref().unwrap();
    assert!(observed_prompt.len() <= 4_096);
    assert!(observed_prompt.chars().all(|ch| ch == '界'));

    let mut reader = VecChatLineReader::from_lines(["/skill recommend", "/quit"]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut requests = Vec::new();
    {
        let mut observer =
            |request: &ChatDailyPlanRequestObservation| requests.push(request.clone());
        run_repl_chat_with_reader_observed(
            endpoint.clone(),
            ChatCommandArgs::default(),
            &mut reader,
            &mut stdout,
            &mut stderr,
            &mut observer,
        )
        .await?;
    }
    let stderr = String::from_utf8(stderr).expect("stderr utf-8");
    assert!(stderr.contains("usage: /skill recommend <prompt>"));
    assert!(!stderr.contains("mode: skill.daily_plan.recommendation"));
    assert!(requests.is_empty());

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_daily_chat_skills_and_explain_render_daily_plan() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_unified_skill_test_server().await?;
    let mut reader = VecChatLineReader::from_lines([
        "review rust code",
        "/skills",
        "/skill explain skill.cli-e2e",
        "/quit",
    ]);
    let mut stdout = Vec::new();
    let mut stderr = Vec::new();
    let mut requests = Vec::new();
    {
        let mut observer =
            |request: &ChatDailyPlanRequestObservation| requests.push(request.clone());

        run_repl_chat_with_reader_observed(
            endpoint.clone(),
            ChatCommandArgs::default(),
            &mut reader,
            &mut stdout,
            &mut stderr,
            &mut observer,
        )
        .await?;
    }

    let stderr = String::from_utf8(stderr).expect("stderr utf-8");
    assert!(stderr.contains("skills: none"));
    assert!(stderr.contains("mode: skill.daily_plan.recommendation"));
    assert!(stderr.contains("mode: skill.daily_plan.focus"));
    assert!(stderr.contains("skill: skill.cli-e2e"));
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0].prompt_preview.as_deref(),
        Some("review rust code")
    );
    assert_eq!(requests[0].focus_skill_name, None);
    assert_eq!(
        requests[1].focus_skill_name.as_deref(),
        Some("skill.cli-e2e")
    );
    assert_eq!(requests[1].prompt_preview, None);

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn skill_usage_rejects_mixed_daily_plan_and_usage_queries() -> anyhow::Result<()> {
    use zen_agent_proto::control::{
        skill_control_client::SkillControlClient, GetSkillUsageRequest, SkillDailyPlanQuery,
    };
    let (endpoint, shutdown, task) = support::spawn_unified_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let mut client = SkillControlClient::connect(endpoint).await?;
    let plan = SkillDailyPlanQuery {
        focus_skill_name: Some("skill.cli-e2e".into()),
        limit: 1,
        ..Default::default()
    };
    for query in [
        GetSkillUsageRequest {
            session_id: Some(session),
            ..Default::default()
        },
        GetSkillUsageRequest {
            page_size: 1,
            ..Default::default()
        },
        GetSkillUsageRequest {
            page_token: Some("cursor".into()),
            ..Default::default()
        },
        GetSkillUsageRequest {
            refresh: true,
            ..Default::default()
        },
    ] {
        let error = client
            .get_skill_usage(GetSkillUsageRequest {
                workspace_id: Some("default".into()),
                daily_plan: Some(plan.clone()),
                ..query
            })
            .await
            .unwrap_err();
        assert_eq!(error.code(), tonic::Code::InvalidArgument);
    }
    support::shutdown_test_server(shutdown, task).await?;
    Ok(())
}

#[test]
fn daily_skill_parser_preserves_literal_names() {
    assert_eq!(
        format!(
            "{:?}",
            parse_chat_slash_command("/skill use skill.safe-execution")
        ),
        "Some(SkillUse(\"skill.safe-execution\"))"
    );
    assert_eq!(
        format!("{:?}", parse_chat_slash_command("/skill confirm")),
        "Some(SkillConfirmCurrent)"
    );
    assert!(matches!(
        parse_chat_slash_command("/skill use"),
        Some(ChatSlashCommand::Skill(_))
    ));
    assert!(matches!(
        parse_chat_slash_command("/skill remove"),
        Some(ChatSlashCommand::Skill(_))
    ));
}

#[tokio::test]
async fn daily_skill_chat_confirm_cancel_reject_and_scope() -> anyhow::Result<()> {
    let (endpoint, tx, task) = support::spawn_unified_skill_test_server().await?;
    let skills = zen_agent_client::SkillClient::connect(&endpoint).await?;
    for (middle, revision, proposal_status) in [
        (vec!["/skill confirm", "/skill confirm"], 1, "accepted"),
        (vec!["/cancel", "/skill confirm"], 0, "pending"),
        (vec!["hello", "/skill confirm"], 0, "pending"),
        (vec!["/new", "/skill confirm"], 0, "pending"),
        (vec!["/skill reject", "/skill confirm"], 0, "rejected"),
    ] {
        let session = support::start_session(endpoint.clone()).await?;
        let mut lines = vec!["/skill use skill.safe-execution"];
        lines.extend(middle);
        lines.push("/quit");
        let mut reader = VecChatLineReader::from_lines(lines);
        let mut out = Vec::new();
        let mut err = Vec::new();
        run_repl_chat_with_reader(
            endpoint.clone(),
            ChatCommandArgs {
                session_id: Some(session.clone()),
                ..Default::default()
            },
            &mut reader,
            &mut out,
            &mut err,
        )
        .await?;
        let current = skills.get_session_skill_state(session).await?;
        assert_eq!(
            current.revision,
            revision,
            "{}",
            String::from_utf8_lossy(&err)
        );
        assert_eq!(current.active.len(), revision as usize);
        // Accepted/rejected proposals leave the pending collection; local cancel retains pending.
        assert_eq!(
            current.pending.len(),
            usize::from(proposal_status == "pending")
        );
    }
    support::shutdown_test_server(tx, task).await?;
    Ok(())
}

#[tokio::test]
async fn daily_skill_chat_other_approval_prevents_skill_confirmation() -> anyhow::Result<()> {
    let (endpoint, tx, task) = support::spawn_daily_skill_test_server().await?;
    let session = support::start_session(endpoint.clone()).await?;
    let reply = zen_agent_client::submit_prompt(
        endpoint.clone(),
        session.clone(),
        "approval:deploy prod".into(),
    )
    .await?;
    assert!(!reply.approval_request_id.is_empty());
    let mut reader = VecChatLineReader::from_lines([
        "/skill use skill.safe-execution",
        "/skill use skill.cli-second",
        "/skill confirm",
        "/quit",
    ]);
    let mut out = Vec::new();
    let mut err = Vec::new();
    run_repl_chat_with_reader(
        endpoint.clone(),
        ChatCommandArgs {
            session_id: Some(session.clone()),
            ..Default::default()
        },
        &mut reader,
        &mut out,
        &mut err,
    )
    .await?;
    let current =
        zen_agent_client::get_session_skill_state(endpoint.clone(), session.clone()).await?;
    assert!(current.active.is_empty());
    assert!(
        current.pending.is_empty(),
        "pending tool approval must prevent creating skill proposals"
    );
    assert_eq!(current.revision, 0);
    let diagnostics =
        zen_agent_client::get_session_diagnostics(endpoint.clone(), session, 0, 8).await?;
    let approval = diagnostics
        .latest_approval
        .expect("pending approval still exists");
    assert_eq!(approval.approval_request_id, reply.approval_request_id);
    assert_eq!(approval.approval_state.to_lowercase(), "pending");
    assert!(String::from_utf8_lossy(&err).contains("no current skill review"));
    let messages = String::from_utf8_lossy(&err);
    assert!(messages.contains("A tool approval is pending"));
    assert!(!messages.contains("confirmation_required"));
    assert!(!messages.contains("/skill confirm to use from the next turn"));
    support::shutdown_test_server(tx, task).await?;
    Ok(())
}
