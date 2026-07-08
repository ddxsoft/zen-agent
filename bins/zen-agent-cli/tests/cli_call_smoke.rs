mod support;

use anyhow::Result;
use uuid::Uuid;

#[tokio::test]
async fn health_check_via_call_subcommand() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let endpoint_for_command = endpoint.clone();
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint_for_command)
            .arg("call")
            .arg("--method")
            .arg("HealthControl.Check")
            .output()
            .expect("run zen call health check")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "call should emit JSON to stdout only: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["method"], "HealthControl.Check");
    assert_eq!(value["data"]["service_name"], "zen-agent-service");

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn get_session_via_call_with_params() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = support::spawn_test_server().await?;
    let session_id = support::start_session(endpoint.clone()).await?;
    let endpoint_for_command = endpoint.clone();
    let params = format!(r#"{{"session_id":"{session_id}"}}"#);
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg(&endpoint_for_command)
            .arg("call")
            .arg("--method")
            .arg("SessionControl.GetSession")
            .arg("--params")
            .arg(&params)
            .output()
            .expect("run zen call get session")
    })
    .await?;

    assert!(
        output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], true);
    assert_eq!(value["data"]["method"], "SessionControl.GetSession");
    assert_eq!(value["data"]["session_id"], session_id);
    assert_eq!(value["data"]["workspace_id"], "default");
    assert!(
        output.stderr.is_empty(),
        "call should emit JSON to stdout only: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    support::shutdown_test_server(shutdown_tx, server_task).await?;
    Ok(())
}

#[tokio::test]
async fn call_profile_config_error_uses_json_envelope() -> Result<()> {
    let temp_root = std::env::temp_dir().join(format!("zen-agent-cli-call-{}", Uuid::new_v4()));
    let profile_dir = temp_root.join("profile");
    let layout = zen_agent_core::LocalProfileLayout::from_profile_dir(profile_dir.clone());
    std::fs::create_dir_all(&layout.profile_dir)?;
    std::fs::write(&layout.client_config_path, "{not json")?;

    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--profile-dir")
            .arg(&profile_dir)
            .arg("call")
            .arg("--method")
            .arg("HealthControl.Check")
            .output()
            .expect("run zen call with bad profile")
    })
    .await?;

    assert!(
        !output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "call should emit JSON errors to stdout only: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "INVALID_ENDPOINT");

    Ok(())
}

#[tokio::test]
async fn unknown_method_is_rejected_before_params_shape() -> Result<()> {
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg("http://127.0.0.1:1")
            .arg("call")
            .arg("--method")
            .arg("SessionControl.StartSession")
            .arg("--params")
            .arg("[]")
            .output()
            .expect("run zen call unknown method with invalid params shape")
    })
    .await?;

    assert!(
        !output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "UNKNOWN_METHOD");

    Ok(())
}

#[tokio::test]
async fn call_rejects_invalid_json_and_non_object_params() -> Result<()> {
    for (params, expected_message) in [
        ("{not-json", "--params must be valid JSON"),
        ("[]", "--params must be a JSON object"),
        (
            r#"{"unexpected":true}"#,
            "HealthControl.Check does not accept params",
        ),
    ] {
        let params = params.to_owned();
        let output = tokio::task::spawn_blocking(move || {
            std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
                .arg("--endpoint")
                .arg("http://127.0.0.1:1")
                .arg("call")
                .arg("--method")
                .arg("HealthControl.Check")
                .arg("--params")
                .arg(&params)
                .output()
                .expect("run zen call with invalid params")
        })
        .await?;

        assert!(
            !output.status.success(),
            "status={:?}\nstdout={}\nstderr={}",
            output.status.code(),
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            output.stderr.is_empty(),
            "call should emit JSON errors to stdout only: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
        assert_eq!(value["ok"], false);
        assert_eq!(value["error"]["code"], "INVALID_PARAMS");
        assert!(
            value["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(expected_message)),
            "unexpected error message for {expected_message}: {value}"
        );
    }

    Ok(())
}

#[tokio::test]
async fn unknown_method_is_rejected() -> Result<()> {
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new(env!("CARGO_BIN_EXE_zen"))
            .arg("--endpoint")
            .arg("http://127.0.0.1:1")
            .arg("call")
            .arg("--method")
            .arg("SessionControl.StartSession")
            .output()
            .expect("run zen call unknown method")
    })
    .await?;

    assert!(
        !output.status.success(),
        "status={:?}\nstdout={}\nstderr={}",
        output.status.code(),
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "call should emit JSON errors to stdout only: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout)?;
    assert_eq!(value["ok"], false);
    assert_eq!(value["error"]["code"], "UNKNOWN_METHOD");
    assert!(
        value["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("not allowed")),
        "unexpected error message: {value}"
    );

    Ok(())
}
