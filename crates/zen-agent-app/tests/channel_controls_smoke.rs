use anyhow::Result;
use zen_agent_app::{ConfigureChannelImControlsRequest, RuntimeTestBuilder};

#[tokio::test]
async fn configure_controls_updates_channel_local_default_off_policy() -> Result<()> {
    let app = RuntimeTestBuilder::sqlite().build_app().await?;
    let channels = app.channel().ensure_builtin_channel_seeds().await?;
    let feishu = channels
        .into_iter()
        .find(|channel| channel.adapter_id == "feishu.default")
        .expect("feishu seed");
    assert!(!feishu.im_controls_enabled);

    let configured = app
        .channel()
        .configure_channel_im_controls(ConfigureChannelImControlsRequest {
            adapter_id: "feishu.default".to_owned(),
            enabled: true,
        })
        .await?;
    assert!(configured.im_controls_enabled);
    Ok(())
}
