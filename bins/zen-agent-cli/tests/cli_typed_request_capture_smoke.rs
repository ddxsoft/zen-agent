#[allow(dead_code)]
mod support;

use support::compatibility::{equivalence_cases, parse_and_normalize};
use zen_agent_cli::compatibility::NormalizedCommand;
use zen_agent_cli::dispatch::{route_command, DispatchRoute};

#[derive(Debug, PartialEq, Eq)]
struct DispatchCapture {
    route: Option<DispatchRoute>,
    canonical_debug: String,
}

fn capture(normalized: NormalizedCommand) -> DispatchCapture {
    DispatchCapture {
        route: route_command(&normalized.command),
        canonical_debug: format!("{:?}", normalized.command),
    }
}

#[test]
fn every_legacy_and_canonical_pair_has_the_same_typed_dispatch_capture() {
    for case in equivalence_cases() {
        let legacy = capture(parse_and_normalize(&case.legacy_argv, &[]));
        let canonical = capture(parse_and_normalize(&case.canonical_argv, &[]));
        assert_eq!(
            legacy, canonical,
            "dispatch capture drifted for {}",
            case.historical_variant
        );
    }
}
