use std::process::{Command as ProcessCommand, Output};

#[allow(dead_code)]
mod support;

const CANONICAL_ROOTS: [&str; 13] = [
    "chat",
    "ask",
    "session",
    "task",
    "skill",
    "mcp",
    "channel",
    "knowledge",
    "scheduler",
    "ops",
    "config",
    "call",
    "completions",
];

fn zen_command() -> ProcessCommand {
    ProcessCommand::new(env!("CARGO_BIN_EXE_zen"))
}

fn generate(shell: &str) -> Output {
    zen_command()
        .args(["completions", shell])
        .output()
        .expect("run zen completions")
}

fn successful_stdout(output: Output) -> String {
    assert!(
        output.status.success(),
        "completion command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "successful generation must be quiet"
    );
    String::from_utf8(output.stdout).expect("completion output must be UTF-8")
}

fn assert_contains_command_contract(shell: &str, script: &str) {
    for required in [
        "zen",
        "chat",
        "ask",
        "session",
        "task",
        "skill",
        "mcp",
        "channel",
        "knowledge",
        "scheduler",
        "ops",
        "config",
        "call",
        "completions",
    ] {
        assert!(
            script.contains(required),
            "missing completion token {required}"
        );
    }
    let global_flags = if shell == "fish" {
        ["-l endpoint", "-l profile-dir"]
    } else {
        ["--endpoint", "--profile-dir"]
    };
    for required in global_flags {
        assert!(
            script.contains(required),
            "missing completion token {required}"
        );
    }
    for required in ["backend", "json"] {
        assert!(
            script.contains(required),
            "missing completion option {required}"
        );
    }

    for retired in [
        "--ui",
        "legacy",
        "--view",
        "zen-agent-tui",
        "zen-m3-next-rehearsal",
    ] {
        assert!(
            !script.contains(retired),
            "{shell} completion advertises retired UI token {retired}"
        );
    }
}

fn root_command_marker(shell: &str, command: &str) -> String {
    match shell {
        "bash" => format!("zen,{command})"),
        "zsh" => format!("\n'{command}:' {}", '\\'),
        "fish" => format!("__fish_zen_needs_command\" -f -a \"{command}\""),
        "powershell" => format!("'zen;{command}' {{"),
        _ => unreachable!("unsupported test shell"),
    }
}

fn root_completion_scope<'a>(shell: &str, script: &'a str) -> &'a str {
    if shell != "zsh" {
        return script;
    }
    let root = script
        .split_once("_zen_commands() {")
        .expect("zsh completion has root command function")
        .1;
    root.split_once("\n    )")
        .expect("zsh root command list terminates")
        .0
}

#[test]
fn bash_completion_is_non_empty() {
    let script = successful_stdout(generate("bash"));
    assert!(!script.trim().is_empty());
    assert!(script.contains("_zen"));
    assert!(script.contains("ops"));
    assert!(script.contains("completions"));
}

#[test]
fn completion_generation_bypasses_endpoint_and_profile_resolution() -> anyhow::Result<()> {
    let invalid_endpoint = zen_command()
        .args(["--endpoint", "://invalid", "completions", "bash"])
        .output()?;
    assert!(
        invalid_endpoint.status.success(),
        "endpoint must not be parsed: {}",
        String::from_utf8_lossy(&invalid_endpoint.stderr)
    );

    let temp = tempfile::tempdir()?;
    let profile = temp.path().join("profile");
    std::fs::create_dir_all(&profile)?;
    std::fs::write(profile.join("client_config.json"), "{not json")?;
    let invalid_profile = zen_command()
        .arg("--profile-dir")
        .arg(&profile)
        .args(["completions", "bash"])
        .output()?;
    assert!(
        invalid_profile.status.success(),
        "profile must not be read: {}",
        String::from_utf8_lossy(&invalid_profile.stderr)
    );
    Ok(())
}

#[test]
fn zsh_completion_is_non_empty() {
    let script = successful_stdout(generate("zsh"));
    assert!(!script.trim().is_empty());
    assert!(script.contains("#compdef zen"));
    assert!(script.contains("ops"));
    assert!(script.contains("completions"));
}

#[test]
fn fish_completion_is_non_empty() {
    let script = successful_stdout(generate("fish"));
    assert!(!script.trim().is_empty());
    assert!(script.contains("complete -c zen"));
    assert!(script.contains("ops"));
    assert!(script.contains("completions"));
}

#[test]
fn powershell_completion_is_non_empty() {
    let script = successful_stdout(generate("powershell"));
    assert!(!script.trim().is_empty());
    assert!(script.contains("Register-ArgumentCompleter"));
    assert!(script.contains("zen"));
    assert!(script.contains("ops"));
    assert!(script.contains("completions"));
}

#[test]
fn completion_output_tracks_global_flags_and_nested_commands() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = successful_stdout(generate(shell));
        assert_contains_command_contract(shell, &script);
    }
}

#[test]
fn removed_root_commands_are_not_advertised() {
    let removed_roots = support::removal::cases()
        .into_iter()
        .filter_map(|case| case.removed_argv.get(1).cloned())
        .filter(|name| !CANONICAL_ROOTS.contains(&name.as_str()))
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(removed_roots.len(), 45);
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = successful_stdout(generate(shell));
        let root_scope = root_completion_scope(shell, &script);
        for removed_root in &removed_roots {
            let marker = root_command_marker(shell, removed_root);
            assert!(
                !root_scope.contains(&marker),
                "{shell} completion advertises removed root {removed_root}"
            );
        }
    }
}

#[test]
fn unsupported_or_missing_shell_is_rejected() {
    for args in [
        vec!["completions"],
        vec!["completions", "elvish"],
        vec!["completions", "nu"],
        vec!["completions", "unknown"],
    ] {
        let output = zen_command()
            .args(args)
            .output()
            .expect("run invalid command");
        assert!(!output.status.success());
        assert!(!output.stderr.is_empty());
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn completions_source_and_output_respect_safety_boundary() -> anyhow::Result<()> {
    let entry_source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/entry.rs"),
    )?;
    let completion_branch = entry_source
        .find("if let Some(Command::Completions")
        .expect("entry must contain synchronous completion branch");
    let runtime_builder = entry_source
        .find("std::thread::Builder::new")
        .expect("entry must contain the CLI runtime builder");
    assert!(completion_branch < runtime_builder);

    let source = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/completions.rs"),
    )?;
    for forbidden in [
        "zen_agent_client",
        "service_endpoint_with_profile",
        "tokio",
        "TcpListener",
        "std::process::Command",
    ] {
        assert!(
            !source.contains(forbidden),
            "forbidden dependency {forbidden}"
        );
    }

    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = successful_stdout(generate(shell));
        assert!(!script.contains(env!("CARGO_MANIFEST_DIR")));
        assert!(!script.contains(env!("CARGO_BIN_EXE_zen")));
        for forbidden in [
            "tenant_access_token=",
            "app_secret=",
            "verification_token=",
            "encrypt_key=",
            "Bearer ",
            "raw_payload",
            "raw_response",
        ] {
            assert!(
                !script.contains(forbidden),
                "unsafe output token {forbidden}"
            );
        }
    }
    Ok(())
}
