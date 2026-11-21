//! M2 dispatch boundary smoke.

use std::path::{Path, PathBuf};

fn read(path: &str) -> String {
    let full = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(path);
    std::fs::read_to_string(&full).unwrap_or_else(|err| panic!("read {}: {err}", full.display()))
}

#[test]
fn dispatch_module_exists_and_main_is_the_entry_facade() {
    let main = read("src/bin/zen.rs");
    assert!(
        !main.contains("async fn run_cli_command"),
        "run_cli_command must leave main.rs"
    );
    assert!(
        !main.contains("async fn run_cli("),
        "run_cli must leave main.rs"
    );
    assert!(main.contains("fn main()"));
    assert!(main.contains("zen_agent_cli::entry::run()"));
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
    let main = read("src/bin/zen.rs");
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
    let main = read("src/bin/zen.rs");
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

fn rust_source_paths(candidate: &Path) -> Vec<PathBuf> {
    if candidate.is_file() {
        return vec![candidate.to_owned()];
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(candidate)
        .unwrap_or_else(|err| panic!("read {}: {err}", candidate.display()))
    {
        let entry = entry.expect("directory entry");
        let path = entry.path();
        if entry.file_type().expect("source entry type").is_dir() {
            paths.extend(rust_source_paths(&path));
        } else if path.extension().and_then(|value| value.to_str()) == Some("rs") {
            paths.push(path);
        }
    }
    paths
}

fn input_capture_offenders(root: &Path) -> Vec<String> {
    let mut offenders = Vec::new();
    for relative in ["dispatch", "launch", "output", "args"] {
        let candidate = root.join(relative);
        let paths = rust_source_paths(&candidate);
        for path in paths {
            let source = std::fs::read_to_string(&path).expect("read Rust source");
            for needle in ["IsTerminal", "stdin()", "read_to_string"] {
                if source.contains(needle) {
                    offenders.push(format!("{} contains {needle}", path.display()));
                }
            }
        }
    }
    offenders.sort();
    offenders
}

#[test]
fn only_root_input_capture_may_probe_terminal_or_read_stdin() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let offenders = input_capture_offenders(&root);
    assert!(
        offenders.is_empty(),
        "only root input capture may probe terminal/stdin:\n{}",
        offenders.join("\n")
    );
}

fn input_capture_fixture() -> tempfile::TempDir {
    let fixture = tempfile::tempdir().expect("boundary fixture");
    for relative in ["dispatch", "launch", "output", "args"] {
        std::fs::create_dir(fixture.path().join(relative)).expect("guarded source directory");
    }
    fixture
}

fn write_fixture(root: &Path, relative: &str, body: &str) {
    let path = root.join(relative);
    std::fs::create_dir_all(path.parent().expect("fixture parent")).expect("fixture directory");
    std::fs::write(path, body).expect("fixture source");
}

#[test]
fn input_capture_guard_rejects_nested_sources_in_every_guarded_subtree() {
    let fixture = input_capture_fixture();
    let cases = [
        ("dispatch/deep/handler.rs", "std::io::stdin()", "stdin()"),
        (
            "output/json/deep.rs",
            "use std::io::IsTerminal;",
            "IsTerminal",
        ),
        (
            "launch/terminal/deep.rs",
            "input.read_to_string(&mut buffer)",
            "read_to_string",
        ),
        ("args/deep/input.rs", "std::io::stdin()", "stdin()"),
    ];
    let mut expected = Vec::new();
    for (relative, source, needle) in cases {
        write_fixture(fixture.path(), relative, source);
        let native_path = relative
            .split('/')
            .fold(fixture.path().to_owned(), |root, component| {
                root.join(component)
            });
        expected.push(format!("{} contains {needle}", native_path.display()));
    }
    expected.sort();
    assert_eq!(input_capture_offenders(fixture.path()), expected);
}

#[test]
fn input_capture_guard_allows_root_capture_and_ignores_non_rust_files() {
    let fixture = input_capture_fixture();
    write_fixture(
        fixture.path(),
        "input_capture.rs",
        "stdin() IsTerminal read_to_string",
    );
    write_fixture(
        fixture.path(),
        "dispatch/deep/allowed.rs",
        "fn route() {}\n",
    );
    write_fixture(
        fixture.path(),
        "output/deep/notes.txt",
        "stdin() IsTerminal read_to_string",
    );
    assert!(input_capture_offenders(fixture.path()).is_empty());
}

#[test]
fn args_commands_and_dispatch_contain_no_comment_only_placeholders_and_keep_active_entries() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut comment_only_files = Vec::new();
    for subdir in ["args", "commands", "dispatch"] {
        let dir = root.join(subdir);
        for path in rust_source_paths(&dir) {
            let source = std::fs::read_to_string(&path).expect("read CLI source");
            let has_code = source.lines().any(|line| {
                let trimmed = line.trim();
                !trimmed.is_empty() && !trimmed.starts_with("//")
            });
            if !has_code {
                comment_only_files.push(path.display().to_string());
            }
        }
    }
    comment_only_files.sort();
    assert!(
        comment_only_files.is_empty(),
        "comment-only CLI placeholder files must be retired:\n{}",
        comment_only_files.join("\n")
    );

    // Active dispatch handlers and command re-exports must remain intact.
    for active in [
        "dispatch/channels.rs",
        "dispatch/stewardship.rs",
        "commands/channels.rs",
        "commands/mcp.rs",
        "commands/scheduler.rs",
    ] {
        let source = std::fs::read_to_string(root.join(active))
            .unwrap_or_else(|err| panic!("missing active CLI module {active}: {err}"));
        assert!(
            source.lines().any(|line| {
                let trimmed = line.trim();
                !trimmed.is_empty() && !trimmed.starts_with("//")
            }),
            "active CLI module {active} must contain real code"
        );
    }
    let lib = read("src/lib.rs");
    assert!(
        lib.contains("pub use commands::"),
        "lib.rs must keep commands compatibility re-exports"
    );
}
