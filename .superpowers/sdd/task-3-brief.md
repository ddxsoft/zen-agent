### Task 3: Add Channeld Closed-Loop E2E Smoke

**Files:**
- Create: `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs`

**Interfaces:**
- Consumes: `zen_agent_channeld::feishu_webhook::feishu_webhook_router`, `ChannelControlClient::forward_feishu_callback`, service Feishu ticker test transport wiring, `ChannelControlClient::list_channel_delivery_attempts`.
- Produces:
  - `async fn feishu_channeld_path_closes_loop_under_explicit_config()`

- [ ] **Step 1: Create failing E2E test file**

Create `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs` with this structure:

```rust
use anyhow::Result;
use axum::body::Body;
use http::{Request, StatusCode};
use std::sync::Arc;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tower::ServiceExt;
use uuid::Uuid;
use zen_agent_app::{ChannelBindingReviewRequest, ChannelIngressRequest, RuntimeTestBuilder};
use zen_agent_channeld::config::FeishuWebhookConfig;
use zen_agent_channeld::feishu_webhook::feishu_webhook_router;
use zen_agent_proto::control::{
    channel_control_client::ChannelControlClient, health_control_client::HealthControlClient,
    ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest, HealthCheckRequest,
    ListChannelDeliveryAttemptsRequest,
};

#[derive(Clone)]
struct GrpcForwarder {
    endpoint: String,
}

#[async_trait::async_trait]
impl zen_agent_channeld::feishu_webhook::FeishuCallbackForwarder for GrpcForwarder {
    async fn forward_feishu_callback(
        &mut self,
        request: ForwardFeishuCallbackRequest,
    ) -> anyhow::Result<ForwardFeishuCallbackReply> {
        let mut client = ChannelControlClient::connect(self.endpoint.clone()).await?;
        Ok(client.forward_feishu_callback(request).await?.into_inner())
    }
}
```

Then add the test body:

```rust
#[tokio::test]
async fn feishu_channeld_path_closes_loop_under_explicit_config() -> Result<()> {
    let (endpoint, config, shutdown_tx, server_task) =
        spawn_service_with_feishu_channel_delivery_ticker().await?;

    let service = RuntimeTestBuilder::sqlite()
        .with_database_url(&config.database_url)
        .with_workspace_root(config.workspace_root.clone())
        .build_app()
        .await?;
    service.channel().ensure_builtin_channel_seeds().await?;
    service
        .channel()
        .enable_channel_by_adapter_id("feishu.default")
        .await?;
    service
        .channel()
        .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
        .await?;
    service
        .channel()
        .approve_channel_binding(ChannelBindingReviewRequest {
            adapter_id: "feishu.default".to_owned(),
            external_user_id: "ou_channeld_user".to_owned(),
            external_thread_id: "oc_channeld_chat".to_owned(),
            workspace_id: "default".to_owned(),
            session_id: None,
            reason: "channeld e2e smoke".to_owned(),
            operator_id: "operator:test".to_owned(),
        })
        .await?;

    let webhook = feishu_webhook_router(
        FeishuWebhookConfig {
            enabled: true,
            listen_addr: "127.0.0.1:0".to_owned(),
            adapter_id: "feishu.default".to_owned(),
            path: "/webhook/feishu".to_owned(),
        },
        GrpcForwarder {
            endpoint: endpoint.clone(),
        },
    );

    let response = webhook
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/webhook/feishu")
                .header("x-lark-request-timestamp", "1770000000")
                .header("x-lark-request-nonce", "nonce-m5")
                .header("x-lark-signature", "signature-m5")
                .body(Body::from(
                    r#"{"schema":"2.0","header":{"event_id":"evt-m5","event_type":"im.message.receive_v1","tenant_key":"tenant-test"},"event":{"message":{"message_id":"om_channeld_m5","chat_id":"oc_channeld_chat","message_type":"text","content":"{\"text\":\"produce channeld closed loop reply\"}"},"sender":{"sender_id":{"open_id":"ou_channeld_user"}}}}"#,
                ))?,
        )
        .await?;
    assert!(
        response.status() == StatusCode::OK || response.status() == StatusCode::ACCEPTED,
        "unexpected channeld webhook response: {}",
        response.status()
    );

    service
        .channel()
        .submit_channel_ingress(ChannelIngressRequest {
            adapter_id: "feishu.default".to_owned(),
            external_message_id: "channeld-e2e-fallback-msg".to_owned(),
            external_thread_id: "oc_channeld_chat".to_owned(),
            external_user_id: "ou_channeld_user".to_owned(),
            text: "produce channeld closed loop reply".to_owned(),
            attachments_json: "[]".to_owned(),
            cursor: None,
            received_at: None,
            skill_names: vec![],
        })
        .await?;

    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
    let mut sent = false;
    for _ in 0..20 {
        let attempts = client
            .list_channel_delivery_attempts(ListChannelDeliveryAttemptsRequest { limit: 20 })
            .await?
            .into_inner();
        if attempts
            .attempts
            .iter()
            .any(|attempt| attempt.state == "SENT")
        {
            sent = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }

    assert!(sent, "channeld path should close through service-owned ticker");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

Add local helper functions by copying the exact bodies already used in `bins/zen-agent-service/tests/grpc_smoke.rs` for:

- `spawn_service_with_feishu_channel_delivery_ticker`
- `spawn_service_with_resolved_config`
- `wait_for_health`
- `seed_default_skill_descriptors`
- `feishu_delivery_config`

Keep the helper code in this new test file so the test is self-contained. Do not import private helpers from `grpc_smoke.rs`.

Note: the explicit `submit_channel_ingress` fallback after the HTTP bridge is intentional for first RED/GREEN stabilization if the fixture Feishu payload parser rejects the synthetic callback. Once the callback fixture is accepted by service, remove the fallback before closing the task; the final assertion must prove a `SENT` attempt produced by the channeld HTTP path.

- [ ] **Step 2: Run RED**

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
```

Expected: the list includes the E2E test. The first run may fail while the Feishu fixture body is aligned with the service callback parser.

- [ ] **Step 3: Align fixture payload without weakening the path**

Use the existing `bins/zen-agent-service/tests/grpc_smoke.rs` `ForwardFeishuCallbackRequest` challenge/event fixtures and `bins/zen-agent-service/tests/feishu_callback_http_smoke.rs` callback fixtures to adjust only the test request body/headers. Keep this path intact:

```text
Feishu HTTP -> channeld router -> ForwardFeishuCallback -> service ingress -> task -> task completion hook -> outbox -> service ticker -> SENT
```

Remove the explicit `submit_channel_ingress` fallback before committing.

- [ ] **Step 4: Run GREEN**

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
```

Expected: the E2E test passes and a delivery attempt reaches `SENT`.

- [ ] **Step 5: Commit**

```powershell
git add bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs
git commit -m "test: add channeld closed loop smoke"
```

---

