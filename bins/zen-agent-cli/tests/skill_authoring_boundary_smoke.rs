use std::fs;
use std::path::PathBuf;

fn get_workspace_root() -> PathBuf {
    let mut path = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    path.pop();
    path.pop();
    path
}

fn read_cli_src_files() -> String {
    let root = get_workspace_root();
    let paths = [
        "bins/zen-agent-cli/src/bin/zen.rs",
        "bins/zen-agent-cli/src/entry.rs",
        "bins/zen-agent-cli/src/lib.rs",
        "bins/zen-agent-cli/src/args/mod.rs",
        "bins/zen-agent-cli/src/commands/mod.rs",
    ];
    paths
        .iter()
        .map(|path| fs::read_to_string(root.join(path)).unwrap())
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn v0132_m4_cli_authoring_is_typed_and_has_no_local_authoring_capability() {
    let src = read_cli_src_files();

    // Assert required client calls exist
    assert!(
        src.contains("client::create_skill_package"),
        "Missing client::create_skill_package call"
    );
    assert!(
        src.contains("client::check_skill_package"),
        "Missing client::check_skill_package call"
    );
    assert!(
        src.contains("client::dry_run_skill_package"),
        "Missing client::dry_run_skill_package call"
    );

    // Forbid local authoring capabilities and heavy dependencies
    let forbidden = [
        "zen_agent_app",
        "zen_agent_adapters",
        "SkillPackageWriterPort",
        "FilesystemSkill",
        "std::fs::",
        "remove_dir_all",
        "Command::new",
        "McpClientPort",
        "ToolExecutorPort",
    ];

    for item in forbidden {
        assert!(
            !src.contains(item),
            "Found forbidden item in CLI authoring boundaries: {}",
            item
        );
    }
}

#[test]
fn v0132_m4_keeps_tui_chat_and_power_flags_out_of_authoring() {
    let root = get_workspace_root();
    let args = fs::read_to_string(root.join("bins/zen-agent-cli/src/args/mod.rs")).unwrap();
    let tui = fs::read_to_string(root.join("bins/zen-agent-cli/src/tui.rs")).unwrap_or_default();

    // Check args module around SkillsCommand definition
    // It should not contain power flags for Create/Check/DryRun
    let power_flags = [
        "--force",
        "--fix",
        "--execute",
        "--remote-template",
        "--overwrite",
    ];

    // Just search the clap SkillsCommand variants.
    // They shouldn't be added back.
    let skills_command_enum = &args[args.find("enum SkillsCommand").unwrap()..];
    let enum_end = skills_command_enum
        .find("enum SkillPackageCommand")
        .unwrap_or(skills_command_enum.len());
    let skills_enum = &skills_command_enum[..enum_end];

    for flag in power_flags {
        let arg_line = format!("long = \"{}\"", flag.trim_start_matches("--"));
        assert!(
            !skills_enum.contains(&arg_line) && !skills_enum.contains(flag),
            "Found forbidden power flag in SkillsCommand: {}",
            flag
        );
    }

    // TUI shouldn't be making authoring client calls
    let authoring_calls = [
        "create_skill_package",
        "check_skill_package",
        "dry_run_skill_package",
    ];
    for call in authoring_calls {
        assert!(!tui.contains(call), "TUI contains authoring call: {}", call);
    }
}
