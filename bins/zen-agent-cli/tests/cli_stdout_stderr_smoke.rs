mod support;

use std::process::Command;

fn run(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_zen"))
        .args(args)
        .output()
        .expect("run zen")
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn status_modes_use_root_owned_stdout_and_stable_exit() -> anyhow::Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;

    let human = run(&["--endpoint", &endpoint, "ops", "status"]);
    assert_eq!(human.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&human.stdout).contains("zen-agent-service"));
    assert!(human.stderr.is_empty());

    let json = run(&["--endpoint", &endpoint, "--output", "json", "ops", "status"]);
    assert_eq!(json.status.code(), Some(0));
    assert!(json.stderr.is_empty());
    let document: serde_json::Value = serde_json::from_slice(&json.stdout)?;
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["ok"], true);
    assert_eq!(document["data"]["service"]["name"], "zen-agent-service");

    let quiet = run(&[
        "--endpoint",
        &endpoint,
        "--output",
        "quiet",
        "ops",
        "status",
    ]);
    assert_eq!(quiet.status.code(), Some(0));
    assert!(quiet.stdout.is_empty());
    assert!(quiet.stderr.is_empty());

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[test]
fn unreachable_and_invalid_endpoint_use_stable_protocol() {
    let unreachable = run(&[
        "--endpoint",
        "http://127.0.0.1:1",
        "--output",
        "json",
        "ops",
        "status",
    ]);
    assert_eq!(unreachable.status.code(), Some(4));
    assert!(unreachable.stderr.is_empty());
    let document: serde_json::Value = serde_json::from_slice(&unreachable.stdout).unwrap();
    assert_eq!(document["error"]["category"], "service_unreachable");
    assert_eq!(document["error"]["code"], "UNREACHABLE");

    let invalid = run(&[
        "--endpoint",
        "not a uri",
        "--output",
        "json",
        "ops",
        "status",
    ]);
    assert_eq!(invalid.status.code(), Some(3));
    assert!(invalid.stderr.is_empty());
    let document: serde_json::Value = serde_json::from_slice(&invalid.stdout).unwrap();
    assert_eq!(document["error"]["category"], "config");
}
