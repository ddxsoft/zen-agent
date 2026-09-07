use zen_agent_client::chat_session::{
    format_skill_status, parse_skill_directive, ActiveSkillSet, ChatEventLoopConfig, ChatEventMode,
    ChatSessionDriver, SkillDirective, SkillDirectiveAction, SkillDirectiveParseResult,
};

#[tokio::test]
async fn watcher_establish_stream_attempts_connection_before_first_batch() {
    let driver = ChatSessionDriver::new("http://127.0.0.1:1", "session-1");
    let mut watcher = driver
        .watch_events(17, ChatEventLoopConfig::default())
        .await
        .expect("construct watcher");

    assert_eq!(watcher.cursor(), 17);
    watcher
        .establish()
        .await
        .expect_err("stream establishment must connect eagerly");
    assert_eq!(watcher.cursor(), 17);
}

#[tokio::test]
async fn watcher_establish_poll_is_immediate_and_idempotent() {
    let driver = ChatSessionDriver::new("http://127.0.0.1:1", "session-1");
    let config = ChatEventLoopConfig {
        event_mode: ChatEventMode::Poll,
        ..ChatEventLoopConfig::default()
    };
    let mut watcher = driver
        .watch_events(23, config)
        .await
        .expect("construct watcher");

    watcher.establish().await.expect("establish poll watcher");
    watcher
        .establish()
        .await
        .expect("establish poll watcher twice");
    assert_eq!(watcher.cursor(), 23);
}

#[test]
fn active_skill_set_trims_dedupes_and_preserves_order() {
    let skills = ActiveSkillSet::from_names([
        " skill.safe-execution ",
        "",
        "skill.codegen",
        "skill.safe-execution",
    ]);

    assert_eq!(
        skills.to_vec(),
        vec![
            "skill.safe-execution".to_owned(),
            "skill.codegen".to_owned()
        ]
    );
}

#[test]
fn skill_directive_adds_and_removes_names() {
    let add = match parse_skill_directive("/skill skill.safe-execution") {
        SkillDirectiveParseResult::Directive(directive) => directive,
        other => panic!("add directive should parse, got {other:?}"),
    };
    assert_eq!(
        add,
        SkillDirective {
            action: SkillDirectiveAction::Add,
            name: Some("skill.safe-execution".to_owned()),
        }
    );

    let remove = match parse_skill_directive(" /skill -skill.safe-execution ") {
        SkillDirectiveParseResult::Directive(directive) => directive,
        other => panic!("remove directive should parse, got {other:?}"),
    };
    assert_eq!(remove.action, SkillDirectiveAction::Remove);
    assert_eq!(remove.name.as_deref(), Some("skill.safe-execution"));

    let mut skills = ActiveSkillSet::default();
    let outcome = skills.apply_directive(add);
    assert!(outcome.changed);
    assert_eq!(skills.to_vec(), vec!["skill.safe-execution".to_owned()]);

    let outcome = skills.apply_directive(remove);
    assert!(outcome.changed);
    assert!(skills.as_slice().is_empty());
}

#[test]
fn bare_skill_directive_lists_without_changing() {
    let directive = match parse_skill_directive("/skill") {
        SkillDirectiveParseResult::Directive(directive) => directive,
        other => panic!("bare directive should parse, got {other:?}"),
    };
    assert_eq!(directive.action, SkillDirectiveAction::List);
    assert_eq!(directive.name, None);

    let mut skills = ActiveSkillSet::from_names(["skill.safe-execution"]);
    let outcome = skills.apply_directive(directive);
    assert!(!outcome.changed);
    assert_eq!(
        outcome.active_skills,
        vec!["skill.safe-execution".to_owned()]
    );
}

#[test]
fn skill_remove_with_empty_name_is_noop() {
    let directive = match parse_skill_directive("/skill -") {
        SkillDirectiveParseResult::Directive(directive) => directive,
        other => panic!("dash-only should parse, got {other:?}"),
    };
    assert_eq!(directive.action, SkillDirectiveAction::Remove);
    assert_eq!(directive.name, None);

    let mut skills = ActiveSkillSet::from_names(["skill.safe-execution"]);
    let outcome = skills.apply_directive(directive);
    assert!(!outcome.changed);
    assert_eq!(skills.to_vec(), vec!["skill.safe-execution".to_owned()]);
}

#[test]
fn normal_prompt_is_not_skill_directive() {
    assert_eq!(
        parse_skill_directive("please use /skill in text"),
        SkillDirectiveParseResult::NotADirective
    );
    assert_eq!(
        parse_skill_directive("/skills skill.safe-execution"),
        SkillDirectiveParseResult::NotADirective
    );
}

#[test]
fn parse_skill_directive_rejects_prompt_tail() {
    let parsed = parse_skill_directive("/skill docx \"convert this\"");
    assert!(
        matches!(
            parsed,
            SkillDirectiveParseResult::InvalidUsage(ref message)
                if message.contains("usage:") && message.contains("/skill")
        ),
        "unexpected parse result: {parsed:?}"
    );

    let mut skills = ActiveSkillSet::default();
    if let SkillDirectiveParseResult::Directive(directive) =
        parse_skill_directive("/skill docx convert please")
    {
        skills.apply_directive(directive);
    }
    assert!(
        skills.as_slice().is_empty(),
        "prompt-tail /skill must not add a skill name"
    );

    assert_eq!(
        parse_skill_directive("/skill docx"),
        SkillDirectiveParseResult::Directive(SkillDirective {
            action: SkillDirectiveAction::Add,
            name: Some("docx".to_owned()),
        })
    );
}

#[test]
fn format_skill_status_truncates_long_lists() {
    let long_name = "skill.".to_owned() + &"a".repeat(100);
    let status = format_skill_status(&[long_name]);
    assert!(status.starts_with("skills: "));
    assert!(status.ends_with("..."));
    let names_part = status.trim_start_matches("skills: ");
    let without_ellipsis = names_part.trim_end_matches("...");
    assert_eq!(without_ellipsis.chars().count(), 80);
}

#[test]
fn chat_event_mode_parses_stream_and_poll() {
    assert_eq!(
        "stream".parse::<ChatEventMode>().unwrap(),
        ChatEventMode::Stream
    );
    assert_eq!(
        "poll".parse::<ChatEventMode>().unwrap(),
        ChatEventMode::Poll
    );
    assert!("STREAM".parse::<ChatEventMode>().is_err());
}

#[test]
fn chat_event_loop_config_defaults_to_stream() {
    let config = ChatEventLoopConfig::default();
    assert_eq!(config.event_mode, ChatEventMode::Stream);
    assert_eq!(config.replay_limit, 64);
    assert_eq!(config.batch_limit, 16);
}

#[test]
fn submit_prompt_passes_skill_names() {
    let driver = ChatSessionDriver::new("http://127.0.0.1:50051", "session-1")
        .with_active_skills(["skill.safe-execution", "skill.codegen"]);

    let command = driver.submit_command("hello");

    assert_eq!(command.session_id, "session-1");
    assert_eq!(command.prompt_text, "hello");
    assert_eq!(
        command.skill_names,
        vec![
            "skill.safe-execution".to_owned(),
            "skill.codegen".to_owned()
        ]
    );
}

#[test]
fn chat_session_source_uses_skill_aware_submit_path() {
    let source = include_str!("../src/chat_session.rs");

    assert!(source.contains("submit_prompt_with_skills"));
    assert!(source.contains("command.skill_names"));
    assert!(
        !source.contains("submit_prompt(endpoint") && !source.contains("skill_names: Vec::new()"),
        "chat_session must not use a skill-blind submit path"
    );
}
