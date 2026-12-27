//! v0.33.0 CLI smoke tests for `zen workbench open` / `zen ops workbench open`:
//! argument parsing, fail-closed checks when disabled or static UI unavailable,
//! zero-token-echo `--no-browser` mode, and non-shell OS browser argv builder.

use std::path::Path;

use clap::Parser;
use zen_agent_cli::args::{Cli, Command, OpsCommand, OpsWorkbenchCommand};
use zen_agent_cli::dispatch::{run_cli_typed, RootOutcome};
use zen_agent_cli::input::InvocationInput;
use zen_agent_cli::launch::TerminalFacts;
use zen_agent_cli::workbench_open::build_browser_launch_spec;

fn write_service_config(
    profile: &Path,
    enabled: bool,
    static_dir: Option<&str>,
) -> anyhow::Result<()> {
    std::fs::create_dir_all(profile)?;
    let mut wb = serde_json::json!({
        "enabled": enabled,
        "listen_address": "127.0.0.1:43123",
        "allowed_origins": [],
        "max_sse_connections": 8
    });
    if let Some(dir) = static_dir {
        wb["static_dir"] = serde_json::json!(dir);
    } else {
        wb["allowed_origins"] = serde_json::json!(["http://127.0.0.1:5173"]);
    }
    let config = serde_json::json!({
        "bind_address": "127.0.0.1:50051",
        "chat_model": {
            "provider": "stub",
            "api_key_env": "OPENAI_API_KEY"
        },
        "local_workbench": wb
    });
    std::fs::write(profile.join("service.json"), serde_json::to_vec(&config)?)?;
    Ok(())
}

fn write_live_runtime_doc(
    profile: &Path,
    listen_address: &str,
    static_ui_enabled: bool,
    token: &str,
) -> anyhow::Result<()> {
    let runtime_dir = profile.join("runtime");
    std::fs::create_dir_all(&runtime_dir)?;
    let path = runtime_dir.join("workbench.json");
    let mut doc = serde_json::json!({
        "schema_version": "zen.workbench.runtime/v1",
        "pid": std::process::id(),
        "listen_address": listen_address,
        "base_url": format!("http://{listen_address}/api/workbench/v1"),
        "static_ui_enabled": static_ui_enabled,
        "allowed_origins": [],
        "bootstrap_token": token,
        "started_at": "2026-12-27T01:00:00Z"
    });
    if static_ui_enabled {
        doc["ui_url"] = serde_json::json!(format!("http://{listen_address}/"));
    }
    std::fs::write(&path, serde_json::to_vec_pretty(&doc)?)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&runtime_dir, std::fs::Permissions::from_mode(0o700))?;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[test]
fn cli_parses_workbench_open_and_ops_workbench_open() {
    let top = Cli::try_parse_from(["zen", "--profile-dir", "/tmp/p", "workbench", "open", "--no-browser"])
        .expect("parse zen workbench open");
    assert!(matches!(
        top.command,
        Some(Command::Workbench {
            command: OpsWorkbenchCommand::Open { no_browser: true }
        })
    ));

    let ops = Cli::try_parse_from(["zen", "ops", "workbench", "open"])
        .expect("parse zen ops workbench open");
    assert!(matches!(
        ops.command,
        Some(Command::Ops {
            command: OpsCommand::Workbench {
                command: OpsWorkbenchCommand::Open { no_browser: false }
            }
        })
    ));
}

#[tokio::test]
async fn workbench_open_fails_closed_when_disabled_or_static_ui_disabled() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join(".zen-agent");

    // 1. Disabled in config -> fail closed
    write_service_config(&profile, false, None)?;
    let cli = Cli::try_parse_from([
        "zen",
        "--profile-dir",
        profile.to_string_lossy().as_ref(),
        "workbench",
        "open",
        "--no-browser",
    ])?;
    let exec = run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), None),
    )
    .await;
    let RootOutcome::Command(result) = exec.outcome else {
        panic!("expected command outcome");
    };
    assert!(result.is_err(), "disabled workbench must fail closed");

    // 2. Enabled without static_dir -> fail closed
    write_service_config(&profile, true, None)?;
    let token = "deadbeef".repeat(8);
    write_live_runtime_doc(&profile, "127.0.0.1:43123", false, &token)?;
    let cli = Cli::try_parse_from([
        "zen",
        "--profile-dir",
        profile.to_string_lossy().as_ref(),
        "workbench",
        "open",
        "--no-browser",
    ])?;
    let exec = run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), None),
    )
    .await;
    let RootOutcome::Command(result) = exec.outcome else {
        panic!("expected command outcome");
    };
    assert!(result.is_err(), "static_ui_enabled=false must fail closed");
    Ok(())
}

#[tokio::test]
async fn workbench_open_no_browser_prints_redacted_ui_url_without_token() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let profile = temp.path().join(".zen-agent");
    let web_dir = temp.path().join("workbench-web");
    std::fs::create_dir_all(&web_dir)?;
    std::fs::write(web_dir.join("index.html"), "<html></html>")?;
    write_service_config(&profile, true, Some("./workbench-web"))?;

    let token = "0123456789abcdef".repeat(4);
    write_live_runtime_doc(&profile, "127.0.0.1:43123", true, &token)?;

    let cli = Cli::try_parse_from([
        "zen",
        "--profile-dir",
        profile.to_string_lossy().as_ref(),
        "workbench",
        "open",
        "--no-browser",
    ])?;
    let exec = run_cli_typed(
        cli,
        InvocationInput::for_test(TerminalFacts::non_terminal(), None),
    )
    .await;
    let RootOutcome::Command(result) = exec.outcome else {
        panic!("expected command outcome");
    };
    let outcome = result.expect("--no-browser with live workbench.json must succeed");
    assert!(
        outcome.payload.human.contains("http://127.0.0.1:43123/"),
        "human output: {}",
        outcome.payload.human
    );
    assert_eq!(outcome.payload.data["ui_url"], "http://127.0.0.1:43123/");
    assert_eq!(outcome.payload.data["static_ui_enabled"], true);
    assert_eq!(outcome.payload.data["opened_browser"], false);
    assert!(!outcome.payload.human.contains(&token));
    assert!(!outcome.payload.data.to_string().contains(&token));
    assert!(!outcome.payload.human.contains("zen_bootstrap"));
    assert!(!outcome.payload.data.to_string().contains("zen_bootstrap"));
    Ok(())
}

#[test]
fn browser_launch_spec_validates_loopback_and_uses_non_shell_argv() {
    let token = "a1b2c3d4e5f60718".repeat(4);
    let (program, args) = build_browser_launch_spec("http://127.0.0.1:54321/", &token)
        .expect("valid loopback ui_url + 64-hex token");
    let expected_url = format!("http://127.0.0.1:54321/#zen_bootstrap={token}");
    #[cfg(target_os = "windows")]
    {
        assert_eq!(program, "rundll32.exe");
        assert_eq!(args, vec!["url.dll,FileProtocolHandler", expected_url.as_str()]);
    }
    #[cfg(target_os = "macos")]
    {
        assert_eq!(program, "open");
        assert_eq!(args, vec![expected_url.as_str()]);
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        assert_eq!(program, "xdg-open");
        assert_eq!(args, vec![expected_url.as_str()]);
    }

    // Reject non-loopback, query string, or bad token
    for (bad_url, bad_tok) in [
        ("http://evil.example:54321/", token.as_str()),
        ("https://127.0.0.1:54321/", token.as_str()),
        ("http://127.0.0.1:54321/?token=abc", token.as_str()),
        ("http://127.0.0.1:54321/#frag", token.as_str()),
        ("http://127.0.0.1:54321/", "short-token"),
        ("http://127.0.0.1:54321/", &"z".repeat(64)),
    ] {
        assert!(
            build_browser_launch_spec(bad_url, bad_tok).is_err(),
            "expected rejection for ({bad_url:?}, {bad_tok:?})"
        );
    }
}
