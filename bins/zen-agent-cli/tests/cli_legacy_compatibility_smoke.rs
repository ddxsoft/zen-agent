#[allow(dead_code)]
mod support;

use clap::Parser;
use support::compatibility::{equivalence_cases, parse_and_normalize};
use zen_agent_cli::args::Cli;
use zen_agent_cli::compatibility::{normalize, COMMAND_MIGRATIONS};

#[test]
fn prompt_normalizes_to_ask_with_one_static_notice() {
    let cli = Cli::try_parse_from(["zen", "prompt", "session-secret", "token=never-print"])
        .expect("legacy argv parses");
    let normalized =
        normalize(cli.command.expect("legacy argv has a command")).expect("legacy argv normalizes");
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
    assert!(
        normalize(cli.command.expect("canonical argv has a command"))
            .expect("normalize")
            .notice
            .is_none()
    );
}

#[test]
fn every_manifest_row_has_the_declared_static_warning_posture() {
    let cases = equivalence_cases();
    assert_eq!(cases.len(), COMMAND_MIGRATIONS.len());

    for (case, row) in cases.iter().zip(COMMAND_MIGRATIONS) {
        for output_args in [Vec::<&str>::new(), vec!["--output", "json"]] {
            let legacy = parse_and_normalize(&case.legacy_argv, &output_args);
            let canonical = parse_and_normalize(&case.canonical_argv, &output_args);
            assert_eq!(
                format!("{:?}", legacy.command),
                format!("{:?}", canonical.command),
                "typed command drifted for {}",
                case.historical_variant
            );
            assert_eq!(
                legacy.notice.is_some(),
                case.expected_warning,
                "warning posture drifted for {}",
                case.historical_variant
            );
            assert!(canonical.notice.is_none());
            assert_eq!(row.canonical_path, case.canonical_path);

            if let Some(notice) = legacy.notice {
                let rendered = notice.render();
                for sentinel in case
                    .legacy_argv
                    .iter()
                    .filter(|value| value.contains("SECRET_SENTINEL"))
                {
                    assert!(
                        !rendered.contains(sentinel),
                        "warning leaked argument sentinel for {}",
                        case.historical_variant
                    );
                }
            }
        }
    }
}
