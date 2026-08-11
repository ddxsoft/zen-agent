#[allow(dead_code)]
mod support;

use clap::Parser;
use zen_agent_cli::args::{into_canonical, Cli};
use zen_agent_cli::dispatch::{route_command, DispatchRoute};

#[derive(Debug, PartialEq, Eq)]
struct DispatchCapture {
    route: Option<DispatchRoute>,
    canonical_debug: String,
}

fn capture(argv: &[String]) -> DispatchCapture {
    let cli = Cli::try_parse_from(argv).expect("canonical fixture argv parses");
    let canonical = into_canonical(cli.command.expect("canonical command"));
    DispatchCapture {
        route: route_command(&canonical),
        canonical_debug: format!("{canonical:?}"),
    }
}

#[test]
fn every_v0_18_4_replacement_has_a_stable_typed_dispatch_capture() {
    for case in support::removal::cases() {
        let first = capture(&case.canonical_argv);
        let second = capture(&case.canonical_argv);
        assert_eq!(first, second, "{}", case.canonical_path);
        assert!(first.route.is_some(), "{}", case.canonical_path);
    }
}
