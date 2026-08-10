use clap::Parser;
use zen_agent_cli::args::Cli;
use zen_agent_cli::compatibility::normalize;

#[test]
fn prompt_normalizes_to_ask_with_one_static_notice() {
    let cli = Cli::try_parse_from(["zen", "prompt", "session-secret", "token=never-print"])
        .expect("legacy argv parses");
    let normalized = normalize(cli.command).expect("legacy argv normalizes");
    let notice = normalized.notice.expect("deprecated command has notice");
    assert_eq!(notice.code, "ZEN0183_DEPRECATED_COMMAND");
    assert_eq!(notice.legacy_path, "prompt");
    assert_eq!(notice.canonical_path, "ask");
    assert_eq!(notice.removal, "v0.18.4");
    assert_eq!(
        notice.render(),
        "warning[ZEN0183_DEPRECATED_COMMAND]: `zen prompt` is deprecated; use `zen ask`; removal: v0.18.4"
    );
    assert!(!notice.render().contains("session-secret"));
    assert!(!notice.render().contains("token=never-print"));
}

#[test]
fn canonical_ask_has_no_notice() {
    let cli = Cli::try_parse_from(["zen", "ask", "--session-id", "s", "hello"])
        .expect("canonical argv parses");
    assert!(normalize(cli.command).expect("normalize").notice.is_none());
}
