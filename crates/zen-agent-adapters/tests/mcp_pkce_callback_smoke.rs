use anyhow::Result;
use std::time::Duration;
use zen_agent_adapters::McpPkceLoopbackCallbackListener;

#[tokio::test]
async fn pkce_callback_listener_binds_loopback_random_port() -> Result<()> {
    let listener = McpPkceLoopbackCallbackListener::bind_random_loopback().await?;

    assert!(listener.redirect_uri().starts_with("http://127.0.0.1:"));
    assert!(listener.redirect_uri().ends_with("/callback"));
    assert!(listener.callback_address().starts_with("127.0.0.1:"));
    assert!(!listener.callback_address().ends_with(":0"));
    Ok(())
}

#[tokio::test]
async fn pkce_callback_listener_rejects_non_loopback_bind() {
    let err = McpPkceLoopbackCallbackListener::bind("0.0.0.0:0")
        .await
        .expect_err("non-loopback callback bind must be rejected");

    assert!(err
        .to_string()
        .contains("mcp.authorization.redirect_uri_invalid"));
}

#[tokio::test]
async fn pkce_callback_listener_returns_sanitized_callback_once() -> Result<()> {
    let listener = McpPkceLoopbackCallbackListener::bind_random_loopback().await?;
    let redirect_uri = listener.redirect_uri().to_owned();
    let callback = reqwest::get(format!(
        "{redirect_uri}?code=CODE_SENTINEL&state=STATE_SENTINEL"
    ))
    .await?;
    assert!(callback.status().is_success());

    let observed = listener.wait_for_callback(Duration::from_secs(2)).await?;
    assert_eq!(observed.code.as_deref(), Some("CODE_SENTINEL"));
    assert_eq!(observed.state.as_deref(), Some("STATE_SENTINEL"));
    assert_eq!(observed.error.as_deref(), None);
    assert!(!format!("{observed:?}").contains("code=CODE_SENTINEL"));
    Ok(())
}

#[tokio::test]
async fn pkce_callback_listener_times_out_without_raw_query_leak() -> Result<()> {
    let listener = McpPkceLoopbackCallbackListener::bind_random_loopback().await?;
    let err = listener
        .wait_for_callback(Duration::from_millis(10))
        .await
        .expect_err("missing callback must time out");

    let message = err.to_string();
    assert!(message.contains("mcp.authorization.callback_timeout"));
    assert!(!message.contains("code="));
    assert!(!message.contains("state="));
    Ok(())
}
