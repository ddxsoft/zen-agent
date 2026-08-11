use std::process::{Command, Output};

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

fn generate(shell: &str) -> String {
    let output: Output = Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(["completions", shell])
        .output()
        .expect("run completion generator");
    assert!(
        output.status.success(),
        "{shell} generation failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("completion output is UTF-8")
}

fn root_marker(shell: &str, command: &str) -> String {
    match shell {
        "bash" => format!("zen,{command})"),
        "zsh" => format!("'{command}:'"),
        "fish" => format!("__fish_zen_needs_command\" -f -a \"{command}"),
        "powershell" => format!("'zen;{command}' {{"),
        _ => unreachable!("unsupported shell"),
    }
}

fn removed_root_names() -> std::collections::BTreeSet<String> {
    support::removal::cases()
        .into_iter()
        .filter_map(|case| case.removed_argv.get(1).cloned())
        .filter(|name| !CANONICAL_ROOTS.contains(&name.as_str()))
        .collect()
}

#[test]
fn every_removed_row_is_in_the_v0_18_4_migration_guide() {
    let guide = include_str!(
        "../../../docs/operations/2026-08-11-zen-agent-v0.18.4-command-migration-guide.md"
    );
    for case in support::removal::cases() {
        assert!(
            guide.contains(&case.canonical_path),
            "migration guide omits canonical path {}",
            case.canonical_path
        );
    }
    assert_eq!(support::removal::cases().len(), 46);
    assert_eq!(guide.matches("| Removed |").count(), 46);
    for fact in [
        "Status: Implemented in v0.18.4 M1",
        "Deprecated root runtime mapping: removed",
        "Removed invocation behavior: Clap usage error, exit 2",
        "Structured stdout on parse failure: empty",
        "Runtime deprecation warning: removed",
        "Canonical roots: 13",
        "Rollback: deploy the complete matching v0.18.3 binary set; no data/schema rollback",
    ] {
        assert!(guide.contains(fact), "migration guide omits {fact}");
    }
    assert!(guide.contains("`ops compatibility` remains supported"));
    assert!(guide.contains("root command `compatibility` is removed"));
}

#[test]
fn four_shells_advertise_only_canonical_roots_and_current_flags() {
    for shell in ["bash", "zsh", "fish", "powershell"] {
        let script = generate(shell);
        let root_scope = if shell == "zsh" {
            let root = script
                .split_once("_zen_commands() {")
                .expect("zsh completion has root command function")
                .1;
            root.split_once("\n    )")
                .expect("zsh root command list terminates")
                .0
        } else {
            script.as_str()
        };
        for root in CANONICAL_ROOTS {
            assert!(
                root_scope.contains(&root_marker(shell, root)),
                "{shell} completion omits canonical root {root}"
            );
        }
        for removed in removed_root_names() {
            assert!(
                !root_scope.contains(&root_marker(shell, &removed)),
                "{shell} completion advertises removed root {removed}"
            );
        }

        let flags = if shell == "fish" {
            [
                "-l ui",
                "-l output",
                "-l color",
                "-l endpoint",
                "-l profile-dir",
            ]
        } else {
            ["--ui", "--output", "--color", "--endpoint", "--profile-dir"]
        };
        for flag in flags {
            assert!(script.contains(flag), "{shell} completion omits {flag}");
        }
        // clap_complete's PowerShell generator advertises value-enum flags but
        // does not embed their possible values in the generated script.
        if shell != "powershell" {
            assert!(
                script.contains("legacy"),
                "{shell} completion omits --ui legacy"
            );
        }
    }
}
