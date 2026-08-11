//! M2 dispatch boundary smoke.

use std::path::PathBuf;

fn read(path: &str) -> String {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|err| panic!("read {}: {err}", full.display()))
}

#[test]
fn dispatch_module_exists_and_main_is_the_next_policy_facade() {
    let main = read("src/main.rs");
    assert!(
        !main.contains("async fn run_cli_command"),
        "run_cli_command must leave main.rs"
    );
    assert!(
        !main.contains("async fn run_cli("),
        "run_cli must leave main.rs"
    );
    assert!(main.contains("fn main()"));
    assert!(main.contains("run_with_policy"));
    assert!(main.contains("DefaultUiPolicy::Next"));
    assert!(
        !main.contains("Command::Completions"),
        "completion handling must live in entry.rs"
    );
    let entry = read("src/entry.rs");
    assert!(entry.contains("Command::Completions"));
}

#[test]
fn dispatch_sources_do_not_call_format_helpers_directly() {
    let dispatch_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/dispatch");
    assert!(dispatch_dir.is_dir(), "dispatch directory must exist");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&dispatch_dir).expect("dispatch dir") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read");
        for needle in [
            "format_diagnostics(",
            "format_readiness(",
            "format_runtime_event_line(",
            "format_operator_error(",
        ] {
            if text.contains(needle) {
                offenders.push(format!("{} contains {}", path.display(), needle));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "dispatch must not own formatting:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn main_no_longer_defines_subcommand_derive_on_command_tree() {
    let main = read("src/main.rs");
    assert!(
        !main.contains("#[derive(Debug, Subcommand)]"),
        "Subcommand derives must leave main.rs after args+dispatch extraction"
    );
}

#[test]
fn output_sources_do_not_initiate_client_rpc() {
    let output_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/output");
    let mut offenders = Vec::new();
    for entry in std::fs::read_dir(&output_dir).expect("output dir") {
        let entry = entry.expect("entry");
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).expect("read");
        for needle in [
            "client::get_",
            "client::list_",
            "client::start_",
            "client::submit_",
            "client::watch_",
            "client::respond_",
            "client::preview_",
            "client::fetch_",
            "connect(",
        ] {
            if text.contains(needle) {
                offenders.push(format!("{} contains {}", path.display(), needle));
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "output must not initiate RPC:\n{}",
        offenders.join("\n")
    );
}

#[test]
fn m2_root_responsibilities_match_fixture() {
    let fixture = include_str!("fixtures/boundary/v0.18.0-m2-cli-root-boundary.txt");
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for line in fixture
        .lines()
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
    {
        let parts: Vec<_> = line.splitn(3, " :: ").collect();
        assert_eq!(parts.len(), 3, "bad line: {line}");
        let source = std::fs::read_to_string(root.join(parts[0]))
            .unwrap_or_else(|err| panic!("{}: {err}", parts[0]));
        for symbol in parts[2].split(',') {
            let symbol = symbol.trim();
            assert!(
                source.contains(symbol),
                "missing `{symbol}` in {}",
                parts[0]
            );
        }
    }
}

#[test]
fn main_has_no_cfg_test_parsing_suite() {
    let main = read("src/main.rs");
    assert!(
        !main.contains("#[cfg(test)]"),
        "parsing tests must not remain in main.rs"
    );
}

#[test]
fn root_uses_canonical_dispatch_chain() {
    let dispatch = read("src/dispatch/mod.rs");
    assert!(dispatch.contains("args::into_canonical"));
    assert!(!dispatch.contains("compatibility::normalize"));
    assert!(!dispatch.contains("DeprecationNotice"));
    assert!(!dispatch.contains("legacy_outcome"));
    assert!(dispatch.contains("CommandContext::from_endpoint"));
    assert!(dispatch.contains("dispatch_typed(&context, canonical)"));
}

#[test]
fn only_root_input_capture_may_probe_terminal_or_read_stdin() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut offenders = Vec::new();
    for relative in ["dispatch", "launch", "output", "args"] {
        let candidate = root.join(relative);
        let paths = if candidate.is_file() {
            vec![candidate]
        } else {
            std::fs::read_dir(&candidate)
                .unwrap_or_else(|err| panic!("read {}: {err}", candidate.display()))
                .map(|entry| entry.expect("directory entry").path())
                .filter(|path| path.extension().and_then(|value| value.to_str()) == Some("rs"))
                .collect()
        };
        for path in paths {
            let source = std::fs::read_to_string(&path).expect("read Rust source");
            for needle in ["IsTerminal", "stdin()", "read_to_string"] {
                if source.contains(needle) {
                    offenders.push(format!("{} contains {needle}", path.display()));
                }
            }
        }
    }
    assert!(
        offenders.is_empty(),
        "only root input capture may probe terminal/stdin:\n{}",
        offenders.join("\n")
    );
}
