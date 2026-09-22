use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn source(relative: &str) -> String {
    std::fs::read_to_string(manifest_dir().join(relative))
        .unwrap_or_else(|error| panic!("read {relative}: {error}"))
}

fn rust_files(relative: &str) -> Vec<PathBuf> {
    let root = manifest_dir().join(relative);
    let mut files = std::fs::read_dir(&root)
        .unwrap_or_else(|error| panic!("read {}: {error}", root.display()))
        .map(|entry| entry.expect("directory entry").path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "rs"))
        .collect::<Vec<_>>();
    files.sort();
    files
}

fn direct_output_violations(path: &Path, text: &str) -> Vec<String> {
    const FORBIDDEN: [&str; 5] = [
        "print!(",
        "println!(",
        "eprint!(",
        "eprintln!(",
        "std::process::exit(",
    ];
    text.lines()
        .enumerate()
        .flat_map(|(index, line)| {
            FORBIDDEN
                .into_iter()
                .filter(|needle| line.contains(needle))
                .map(|needle| format!("{}:{}:{needle}", path.display(), index.saturating_add(1)))
                .collect::<Vec<_>>()
        })
        .collect()
}

#[test]
fn handlers_do_not_own_stdout_stderr_or_process_exit() {
    let violations = ["src/dispatch", "src/commands"]
        .into_iter()
        .flat_map(rust_files)
        .flat_map(|path| {
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("read {}: {error}", path.display()));
            direct_output_violations(&path, &text)
        })
        .collect::<Vec<_>>();
    assert!(
        violations.is_empty(),
        "direct output owners: {violations:#?}"
    );
}

#[test]
fn root_exposes_global_output_and_color_modes() {
    use clap::CommandFactory;

    let mut command = zen_agent_cli::args::Cli::command();
    let help = command.render_long_help().to_string();
    assert!(help.contains("--output <OUTPUT>"), "root help:\n{help}");
    assert!(help.contains("--color <COLOR>"), "root help:\n{help}");
}

#[test]
fn entry_has_one_final_exit_conversion_and_root_stays_a_facade() {
    let main = source("src/bin/zen.rs");
    let entry = source("src/entry.rs");
    assert_eq!(
        entry.matches("ExitCode::from(").count(),
        1,
        "entry.rs:\n{entry}"
    );
    assert_eq!(
        main.matches("ExitCode::from(").count(),
        0,
        "main.rs:\n{main}"
    );
    assert_eq!(
        main.matches("std::process::exit(").count(),
        0,
        "main.rs:\n{main}"
    );
    assert_eq!(
        entry.matches("std::process::exit(").count(),
        0,
        "entry.rs:\n{entry}"
    );
}
