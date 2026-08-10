#[allow(dead_code)]
mod support;

use support::compatibility::{equivalence_cases, parse_and_normalize};
use zen_agent_cli::dispatch::{
    ColorMode, CommandOutcome, CommandPayload, CommandResult, OutputMode,
};
use zen_agent_cli::output::OutputSink;

#[test]
fn every_manifest_row_preserves_human_and_json_stream_contracts() {
    for case in equivalence_cases() {
        for mode in [OutputMode::Human, OutputMode::Json] {
            let normalized = parse_and_normalize(&case.legacy_argv, &[]);
            let notice = normalized.notice;
            let result: CommandResult = Ok(CommandOutcome::success(CommandPayload::text(
                serde_json::json!({"canonical_path": &case.canonical_path}),
                format!("canonical_path: {}\n", case.canonical_path),
            )));
            let (mut stdout, mut stderr) = (Vec::new(), Vec::new());
            let mut sink = OutputSink::new(&mut stdout, &mut stderr, mode, ColorMode::Never, false);
            if let Some(notice) = notice {
                sink.write_notice(notice).expect("write notice");
            }
            assert_eq!(sink.write_result(&result).expect("write result"), 0);
            let stderr = String::from_utf8(stderr).expect("stderr utf8");
            let expected_warning_count = usize::from(case.expected_warning);
            assert_eq!(
                stderr.matches("ZEN0183_DEPRECATED_COMMAND").count(),
                expected_warning_count,
                "warning count drifted for {}",
                case.historical_variant
            );
            if mode == OutputMode::Json {
                serde_json::from_slice::<serde_json::Value>(&stdout).expect("one JSON document");
                assert!(!String::from_utf8_lossy(&stdout).contains("ZEN0183_DEPRECATED_COMMAND"));
            } else {
                assert!(String::from_utf8_lossy(&stdout).contains(&case.canonical_path));
            }
        }
    }
}
