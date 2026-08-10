use clap::Parser;
use serde::Deserialize;
use zen_agent_cli::args::Cli;
use zen_agent_cli::compatibility::{normalize, NormalizedCommand};

#[derive(Debug, Deserialize)]
pub struct EquivalenceCase {
    pub historical_variant: String,
    pub legacy_argv: Vec<String>,
    pub canonical_argv: Vec<String>,
    pub canonical_path: String,
    pub expected_warning: bool,
}

pub fn equivalence_cases() -> Vec<EquivalenceCase> {
    serde_json::from_str(include_str!(
        "../fixtures/cli_v0_18_3/legacy_equivalence.json"
    ))
    .expect("valid legacy equivalence fixture")
}

pub fn parse_and_normalize(argv: &[String], global: &[&str]) -> NormalizedCommand {
    let mut effective = vec![argv[0].clone()];
    effective.extend(global.iter().map(|value| (*value).to_owned()));
    effective.extend(argv.iter().skip(1).cloned());
    let cli = Cli::try_parse_from(effective).expect("fixture argv parses");
    normalize(cli.command.expect("fixture argv has a command")).expect("fixture argv normalizes")
}
