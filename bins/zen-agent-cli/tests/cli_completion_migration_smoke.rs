use std::process::{Command, Output};

use zen_agent_cli::compatibility::{MigrationDisposition, COMMAND_MIGRATIONS};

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

#[test]
fn every_manifest_row_is_in_the_migration_guide_and_removal_inventory() {
    let guide = include_str!(
        "../../../docs/operations/2026-08-10-zen-agent-v0.18.3-command-migration-guide.md"
    );
    let removal = include_str!(
        "../../../docs/plans/v0.18.3/2026-08-10-zen-agent-v0.18.3-m3-v0.18.4-removal-inventory.md"
    );

    for row in COMMAND_MIGRATIONS {
        assert!(
            guide.contains(row.historical_path),
            "migration guide omits {}",
            row.historical_path
        );
        assert!(
            guide.contains(row.canonical_path),
            "migration guide omits canonical path {}",
            row.canonical_path
        );
        if matches!(row.disposition, MigrationDisposition::Deprecated(_)) {
            assert!(
                removal.contains(row.historical_path),
                "removal inventory omits {}",
                row.historical_path
            );
            assert!(removal.contains("v0.18.4"));
        }
    }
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
        for row in COMMAND_MIGRATIONS {
            if matches!(row.disposition, MigrationDisposition::Deprecated(_))
                && !row.historical_path.contains([' ', '<'])
            {
                assert!(
                    !root_scope.contains(&root_marker(shell, row.historical_path)),
                    "{shell} completion advertises deprecated root {}",
                    row.historical_path
                );
            }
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
