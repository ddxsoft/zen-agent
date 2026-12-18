use anyhow::Result;
use zen_agent_adapters::load_execpolicy;
use zen_agent_domain::{ExecPolicy, ExecPolicyDecision};

const HEADER: &str = "schema_version = 1\n";

fn write_config(source: &str) -> tempfile::TempDir {
    let dir = tempfile::tempdir().expect("profile dir");
    std::fs::write(dir.path().join("execpolicy.toml"), source).expect("write execpolicy.toml");
    dir
}

fn family(cmd: &str, loaded: &zen_agent_adapters::LoadedExecPolicy) -> Option<String> {
    match loaded.policy.evaluate(cmd) {
        ExecPolicyDecision::ReadOnly(matched) => Some(matched.family),
        ExecPolicyDecision::Opaque(_) => None,
    }
}

#[test]
fn missing_file_means_builtin_defaults_enabled() {
    let dir = tempfile::tempdir().expect("profile dir");
    let loaded = load_execpolicy(dir.path());
    assert_eq!(loaded.policy, ExecPolicy::builtin());
    assert_eq!(loaded.digest, ExecPolicy::builtin().digest());
    assert!(loaded.diagnostic.is_none());
    assert_eq!(family("git rev-parse HEAD", &loaded).as_deref(), Some("git_read"));
}

#[test]
fn valid_toml_disables_families_and_adds_custom_rule() -> Result<()> {
    let source = format!(
        "{HEADER}enabled = true\ndisabled_families = [\"build_inspect\"]\n\n[[custom_rules]]\nfamily = \"custom_docs_read\"\nexecutable = \"Pandoc.EXE\"\nsubcommand_prefix = [\"--version\"]\ndenied_flags = [\"-o\", \"--output\", \"--lua-filter\", \"--filter\"]\n"
    );
    let dir = write_config(&source);
    let loaded = load_execpolicy(dir.path());
    assert!(loaded.policy.enabled);
    assert!(loaded.diagnostic.is_none());
    assert_eq!(family("git rev-parse HEAD", &loaded).as_deref(), Some("git_read"));
    assert!(family("cargo check", &loaded).is_none());
    assert_eq!(
        family("pandoc --version", &loaded).as_deref(),
        Some("custom_docs_read")
    );
    assert_eq!(
        family("PANDOC.EXE --version", &loaded).as_deref(),
        Some("custom_docs_read")
    );
    assert!(family("pandoc --version README.md", &loaded).is_none());
    assert!(family("pandoc --output x.md", &loaded).is_none());

    let baseline = ExecPolicy::builtin().digest();
    assert_ne!(loaded.digest, baseline);

    let changed_family = load_execpolicy(
        write_config(&source.replace("custom_docs_read", "custom_docs_view")).path(),
    );
    let changed_executable = load_execpolicy(
        write_config(&source.replace("Pandoc.EXE", "docs-tool")).path(),
    );
    let changed_prefix = load_execpolicy(
        write_config(&source.replace("[\"--version\"]", "[\"--help\"]")).path(),
    );
    let changed_denied = load_execpolicy(
        write_config(&source.replace("\"--filter\"", "\"--template\"")).path(),
    );
    let changed_disabled = load_execpolicy(
        write_config(&source.replace("[\"build_inspect\"]", "[\"build_inspect\", \"fs_inspect\"]"))
            .path(),
    );
    for other in [
        changed_family,
        changed_executable,
        changed_prefix,
        changed_denied,
        changed_disabled,
    ] {
        assert!(other.diagnostic.is_none(), "{:?}", other.diagnostic);
        assert_ne!(other.digest, loaded.digest);
    }
    let disabled = load_execpolicy(
        write_config(&source.replace("enabled = true", "enabled = false")).path(),
    );
    assert!(!disabled.policy.enabled);
    assert_ne!(disabled.digest, loaded.digest);
    Ok(())
}

#[test]
fn fail_closed_on_bad_config() {
    let mut bad_sources = vec![
        format!("{HEADER}unknown_key = true\n"),
        "schema_version = \n".to_owned(),
        "schema_version = 2\n".to_owned(),
        format!(
            "{HEADER}disabled_families = [\"unknown_family\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"git_read\"\nexecutable = \"pandoc\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"Bad-Name\"\nexecutable = \"pandoc\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"bin/pandoc\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"bin\\\\pandoc\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"C:pandoc\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"pandoc\"\nsubcommand_prefix = []\n"
        ),
        format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"pandoc\"\nsubcommand_prefix = [\"--version\"]\n\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"other\"\nsubcommand_prefix = [\"--version\"]\n"
        ),
    ];
    for executable in [
        "git", "CARGO.EXE", "cat", "rg", "ls", "type", "pwd", "rustc", "ffmpeg",
        "npm", "pnpm", "NPM.CMD", "cargo.bat",
        "sh",
        "bash",
        "zsh",
        "dash",
        "fish",
        "cmd",
        "cmd.exe",
        "powershell",
        "pwsh",
        "python",
        "python3",
        "node",
        "perl",
        "ruby",
        "php",
        "lua",
        "eval",
        "exec",
        "env",
        "xargs",
        "busybox",
        "CMD.EXE",
        "PowerShell.exe",
        "PYTHON3",
    ] {
        bad_sources.push(format!(
            "{HEADER}\n[[custom_rules]]\nfamily = \"docs_read\"\nexecutable = \"{executable}\"\nsubcommand_prefix = [\"--version\"]\n"
        ));
    }
    for source in bad_sources {
        let dir = write_config(&source);
        let loaded = load_execpolicy(dir.path());
        assert!(
            !loaded.policy.enabled,
            "bad config must fail closed: {source}"
        );
        assert!(loaded.policy.rules.is_empty(), "{source}");
        assert_eq!(loaded.digest, ExecPolicy::disabled().digest(), "{source}");
        let diagnostic = loaded.diagnostic.clone().expect("diagnostic present");
        assert!(
            diagnostic.starts_with("execpolicy."),
            "diagnostic code expected: {diagnostic}"
        );
        assert!(
            !diagnostic.contains(dir.path().to_string_lossy().as_ref()),
            "diagnostic must not leak profile path: {diagnostic}"
        );
        assert!(family("git rev-parse HEAD", &loaded).is_none(), "{source}");
    }
}

#[test]
fn explicit_disable_turns_policy_off_without_diagnostic() {
    let dir = write_config("schema_version = 1\nenabled = false\n");
    let loaded = load_execpolicy(dir.path());
    assert!(!loaded.policy.enabled);
    assert!(loaded.policy.rules.is_empty());
    assert!(loaded.diagnostic.is_none());
    assert_eq!(loaded.digest, ExecPolicy::disabled().digest());
}

#[test]
fn oversized_or_linked_config_fails_closed() {
    let dir = tempfile::tempdir().expect("profile dir");
    let oversized = format!("{HEADER}#{}\n", "x".repeat(65 * 1024));
    std::fs::write(dir.path().join("execpolicy.toml"), oversized).expect("write oversized");
    let loaded = load_execpolicy(dir.path());
    assert!(!loaded.policy.enabled);
    assert_eq!(
        loaded.diagnostic.as_deref(),
        Some("execpolicy.config_too_large")
    );

    let dir = tempfile::tempdir().expect("profile dir");
    let target = dir.path().join("real-config.toml");
    std::fs::write(&target, format!("{HEADER}enabled = true\n")).expect("write target");
    create_file_link(&target, &dir.path().join("execpolicy.toml"));
    let loaded = load_execpolicy(dir.path());
    assert!(!loaded.policy.enabled);
    assert_eq!(
        loaded.diagnostic.as_deref(),
        Some("execpolicy.config_link_rejected")
    );
}

#[cfg(unix)]
fn create_file_link(target: &std::path::Path, link: &std::path::Path) {
    std::os::unix::fs::symlink(target, link).expect("symlink");
}

#[cfg(windows)]
fn create_file_link(target: &std::path::Path, link: &std::path::Path) {
    // A junction pointing at a directory is a reparse point on Windows and does
    // not require symlink privileges.
    let directory = target.parent().expect("parent").join("linked-target");
    std::fs::create_dir_all(&directory).expect("linked dir");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(link)
        .arg(&directory)
        .output()
        .expect("mklink junction");
    assert!(status.status.success(), "junction creation failed");
}
