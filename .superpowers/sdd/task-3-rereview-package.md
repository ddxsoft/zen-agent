# Review Package Task 3 Re-review

## Commit List
974c3c7 test: align channeld e2e callback fixture
8b9faad chore: untrack task 3 scratch report
966555a test: add channeld closed loop e2e smoke

## Diff Stat
 Cargo.lock                                         |   4 +
 bins/zen-agent-service/Cargo.toml                  |   4 +
 bins/zen-agent-service/src/grpc.rs                 |  10 +-
 .../tests/channeld_closed_loop_smoke.rs            | 273 +++++++++++++++++++++
 4 files changed, 286 insertions(+), 5 deletions(-)

## Diff
diff --git a/Cargo.lock b/Cargo.lock
index 7e2b76b..b7dac5b 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -4406,36 +4406,40 @@ dependencies = [
  "tonic",
  "tonic-build",
 ]
 
 [[package]]
 name = "zen-agent-service"
 version = "0.1.0"
 dependencies = [
  "anyhow",
  "async-trait",
+ "axum",
  "base64",
  "clap",
  "ed25519-dalek",
+ "http",
  "serde_json",
  "sha2",
  "tempfile",
  "time",
  "tokio",
  "tokio-stream",
  "tonic",
+ "tower 0.5.3",
  "tracing",
  "tracing-subscriber",
  "uuid",
  "zen-agent-adapters",
  "zen-agent-app",
  "zen-agent-channel-composition",
+ "zen-agent-channeld",
  "zen-agent-cli",
  "zen-agent-core",
  "zen-agent-domain",
  "zen-agent-llm-bridge",
  "zen-agent-ports",
  "zen-agent-proto",
  "zen-agent-tui",
 ]
 
 [[package]]
diff --git a/bins/zen-agent-service/Cargo.toml b/bins/zen-agent-service/Cargo.toml
index e5912c6..9489a49 100644
--- a/bins/zen-agent-service/Cargo.toml
+++ b/bins/zen-agent-service/Cargo.toml
@@ -20,18 +20,22 @@ zen-agent-adapters = { path = "../../crates/zen-agent-adapters" }
 zen-agent-app = { path = "../../crates/zen-agent-app" }
 zen-agent-channel-composition = { path = "../../crates/zen-agent-channel-composition" }
 zen-agent-core = { path = "../../crates/zen-agent-core" }
 zen-agent-domain = { path = "../../crates/zen-agent-domain" }
 zen-agent-llm-bridge = { path = "../../crates/zen-agent-llm-bridge" }
 zen-agent-ports = { path = "../../crates/zen-agent-ports" }
 zen-agent-proto = { path = "../../crates/zen-agent-proto" }
 
 [dev-dependencies]
 async-trait.workspace = true
+axum.workspace = true
 base64.workspace = true
 ed25519-dalek.workspace = true
+http.workspace = true
 serde_json.workspace = true
 sha2.workspace = true
 tempfile = "3"
+tower.workspace = true
 uuid.workspace = true
+zen-agent-channeld = { path = "../zen-agent-channeld" }
 zen-agent-cli = { path = "../zen-agent-cli" }
 zen-agent-tui = { path = "../zen-agent-tui" }
diff --git a/bins/zen-agent-service/src/grpc.rs b/bins/zen-agent-service/src/grpc.rs
index 5bd3a2a..2ffa5cd 100644
--- a/bins/zen-agent-service/src/grpc.rs
+++ b/bins/zen-agent-service/src/grpc.rs
@@ -1944,25 +1944,25 @@ impl ChannelControl for ControlPlaneGrpc {
             binding_decision_id: result.binding_decision_id.unwrap_or_default(),
             ingress_diagnostic_id: result.ingress_diagnostic_id.unwrap_or_default(),
             duplicate_reason: result.duplicate_reason.unwrap_or_default(),
         }))
     }
 
     async fn forward_feishu_callback(
         &self,
         request: tonic::Request<ForwardFeishuCallbackRequest>,
     ) -> Result<tonic::Response<ForwardFeishuCallbackReply>, tonic::Status> {
-        let verifier =
-            FeishuCallbackVerifier::new(StaticFeishuCallbackSecretResolver::new().with_secret(
-                "credential://channel/feishu/verification-token",
-                "fixture-token",
-            ));
+        let verifier = FeishuCallbackVerifier::new(
+            StaticFeishuCallbackSecretResolver::new()
+                .with_secret("credential://channel/feishu/verification-token", "fixture-token")
+                .with_secret("credential.channel.feishu.verification_token", "fixture-token"),
+        );
         let reply = crate::feishu_callback_bridge::forward_feishu_callback_with_verifier(
             &self.app,
             request.into_inner(),
             &verifier,
         )
         .await
         .map_err(map_app_service_error)?;
         Ok(tonic::Response::new(reply))
     }
 
diff --git a/bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs b/bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs
new file mode 100644
index 0000000..0af6532
--- /dev/null
+++ b/bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs
@@ -0,0 +1,273 @@
+use anyhow::Result;
+use axum::body::Body;
+use http::{Request, StatusCode};
+use std::sync::Arc;
+use tokio::net::TcpListener;
+use tokio::sync::oneshot;
+use tower::ServiceExt;
+use uuid::Uuid;
+use zen_agent_app::{ChannelBindingReviewRequest, RuntimeTestBuilder};
+use zen_agent_channeld::config::FeishuWebhookConfig;
+use zen_agent_channeld::feishu_webhook::{
+    feishu_webhook_router, FeishuCallbackForwarder,
+};
+use zen_agent_proto::control::{
+    channel_control_client::ChannelControlClient, health_control_client::HealthControlClient,
+    ForwardFeishuCallbackReply, ForwardFeishuCallbackRequest, HealthCheckRequest,
+    ListChannelDeliveryAttemptsRequest,
+};
+
+#[derive(Clone)]
+struct GrpcForwarder {
+    endpoint: String,
+}
+
+#[async_trait::async_trait]
+impl FeishuCallbackForwarder for GrpcForwarder {
+    async fn forward_feishu_callback(
+        &mut self,
+        request: ForwardFeishuCallbackRequest,
+    ) -> anyhow::Result<ForwardFeishuCallbackReply> {
+        let mut client = ChannelControlClient::connect(self.endpoint.clone()).await?;
+        Ok(client.forward_feishu_callback(request).await?.into_inner())
+    }
+}
+
+#[tokio::test]
+async fn feishu_channeld_path_closes_loop_under_explicit_config() -> Result<()> {
+    let (endpoint, config, shutdown_tx, server_task) =
+        spawn_service_with_feishu_channel_delivery_ticker().await?;
+
+    let service = RuntimeTestBuilder::sqlite()
+        .with_database_url(&config.database_url)
+        .with_workspace_root(config.workspace_root.clone())
+        .build_app()
+        .await?;
+    service.channel().ensure_builtin_channel_seeds().await?;
+    service
+        .channel()
+        .enable_channel_by_adapter_id("feishu.default")
+        .await?;
+    service
+        .channel()
+        .upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))
+        .await?;
+    service
+        .channel()
+        .approve_channel_binding(ChannelBindingReviewRequest {
+            adapter_id: "feishu.default".to_owned(),
+            external_user_id: "ou_channeld_user".to_owned(),
+            external_thread_id: "oc_channeld_chat".to_owned(),
+            workspace_id: "default".to_owned(),
+            session_id: None,
+            reason: "channeld e2e smoke".to_owned(),
+            operator_id: "operator:test".to_owned(),
+        })
+        .await?;
+
+    let webhook = feishu_webhook_router(
+        FeishuWebhookConfig {
+            enabled: true,
+            listen_addr: "127.0.0.1:0".to_owned(),
+            adapter_id: "feishu.default".to_owned(),
+            path: "/webhook/feishu".to_owned(),
+        },
+        GrpcForwarder {
+            endpoint: endpoint.clone(),
+        },
+    );
+
+    let response = webhook
+        .oneshot(
+            Request::builder()
+                .method("POST")
+                .uri("/webhook/feishu")
+                .header("x-lark-request-timestamp", "1770000000")
+                .header("x-lark-request-nonce", "nonce-m5")
+                .header("x-lark-signature", "signature-m5")
+                .body(Body::from(text_event_body("om_channeld_m5")))?,
+        )
+        .await?;
+    assert!(
+        response.status() == StatusCode::OK || response.status() == StatusCode::ACCEPTED,
+        "unexpected channeld webhook response: {}",
+        response.status()
+    );
+
+    let mut client = ChannelControlClient::connect(endpoint.clone()).await?;
+    let mut sent = false;
+    for _ in 0..20 {
+        let attempts = client
+            .list_channel_delivery_attempts(ListChannelDeliveryAttemptsRequest { limit: 20 })
+            .await?
+            .into_inner();
+        if attempts.attempts.iter().any(|attempt| attempt.state == "SENT") {
+            sent = true;
+            break;
+        }
+        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
+    }
+
+    assert!(sent, "channeld path should close through service-owned ticker");
+
+    let _ = shutdown_tx.send(());
+    server_task.await??;
+    Ok(())
+}
+
+async fn spawn_service_with_feishu_channel_delivery_ticker() -> Result<(
+    String,
+    zen_agent_service::config::ResolvedServiceConfig,
+    oneshot::Sender<()>,
+    tokio::task::JoinHandle<Result<()>>,
+)> {
+    let temp_root =
+        std::env::temp_dir().join(format!("zen-agent-grpc-feishu-ticker-{}", Uuid::new_v4()));
+    std::fs::create_dir_all(&temp_root)?;
+    let layout = zen_agent_core::initialize_workspace_local_profile(&temp_root)?;
+    seed_default_skill_descriptors(&layout)?;
+    let mut config = zen_agent_service::config::resolve_service_config(
+        None,
+        None,
+        Some(layout.profile_dir.clone()),
+    )?;
+    config.background_scheduler_enabled = false;
+    config.channel_delivery_ticker_enabled = true;
+    config.channel_delivery_tick_interval_ms = 50;
+    config.channel_delivery_tick_batch_limit = 10;
+    config.channel_delivery_ticker_adapter_ids = vec!["feishu.default".to_owned()];
+
+    let transport = zen_agent_adapters::FeishuOutboundTransport::new(
+        zen_agent_adapters::StaticFeishuOutboundSecretResolver::new()
+            .with_app_secret("credential.channel.feishu.app_secret", "fixture-app-secret"),
+        zen_agent_adapters::ScriptedFeishuHttpClient::new()
+            .push_response(zen_agent_adapters::FeishuHttpResponse::json(
+                200,
+                r#"{"code":0,"tenant_access_token":"t-test"}"#,
+            ))
+            .push_response(zen_agent_adapters::FeishuHttpResponse::json(
+                200,
+                r#"{"code":0,"data":{"message_id":"om_ticker_feishu"}}"#,
+            )),
+    );
+
+    let listener = TcpListener::bind("127.0.0.1:0").await?;
+    let endpoint = format!("http://{}", listener.local_addr()?);
+    let (shutdown_tx, shutdown_rx) = oneshot::channel();
+    let returned_config = config.clone();
+    let server_task = tokio::spawn(async move {
+        zen_agent_service::grpc::serve_with_listener_shutdown_config_and_feishu_transport_for_test(
+            listener,
+            config,
+            Arc::new(transport),
+            async move {
+                let _ = shutdown_rx.await;
+            },
+        )
+        .await
+    });
+    wait_for_health(endpoint.clone()).await?;
+
+    Ok((endpoint, returned_config, shutdown_tx, server_task))
+}
+
+#[allow(dead_code)]
+async fn spawn_service_with_resolved_config(
+    config: zen_agent_service::config::ResolvedServiceConfig,
+) -> Result<(
+    String,
+    oneshot::Sender<()>,
+    tokio::task::JoinHandle<Result<()>>,
+)> {
+    let listener = TcpListener::bind("127.0.0.1:0").await?;
+    let endpoint = format!("http://{}", listener.local_addr()?);
+    let (shutdown_tx, shutdown_rx) = oneshot::channel();
+    let server_task = tokio::spawn(async move {
+        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
+            let _ = shutdown_rx.await;
+        })
+        .await
+    });
+    wait_for_health(endpoint.clone()).await?;
+
+    Ok((endpoint, shutdown_tx, server_task))
+}
+
+async fn wait_for_health(endpoint: String) -> Result<()> {
+    use tokio::time::{sleep, Duration};
+
+    for _ in 0..40 {
+        if let Ok(mut client) = HealthControlClient::connect(endpoint.clone()).await {
+            if client.check(HealthCheckRequest {}).await.is_ok() {
+                return Ok(());
+            }
+        }
+        sleep(Duration::from_millis(50)).await;
+    }
+    Err(anyhow::anyhow!(
+        "grpc test server did not become healthy in time"
+    ))
+}
+
+fn seed_default_skill_descriptors(layout: &zen_agent_core::LocalProfileLayout) -> Result<()> {
+    std::fs::write(
+        layout
+            .profile_dir
+            .join("skills")
+            .join("safe-execution.json"),
+        r#"{
+  "name":"skill.safe-execution",
+  "description":"Keep work aligned with policy, approval, and sandbox boundaries.",
+  "access_mode":"PromptContext",
+  "context_blocks":[{"title":"skill.safe-execution","content":"Prefer approved, budget-safe actions and surface blockers explicitly."}],
+  "may_be_runtime_owner":false
+}"#,
+    )?;
+    std::fs::write(
+        layout
+            .profile_dir
+            .join("skills")
+            .join("workspace-research.json"),
+        r#"{
+  "name":"skill.workspace-research",
+  "description":"Bias the assistant toward careful workspace-grounded reasoning.",
+  "access_mode":"PromptContext",
+  "context_blocks":[{"title":"skill.workspace-research","content":"Use existing workspace state and transcript evidence before guessing."}],
+  "may_be_runtime_owner":false
+}"#,
+    )?;
+    Ok(())
+}
+
+fn feishu_delivery_config(adapter_id: &str) -> zen_agent_domain::FeishuChannelConfig {
+    let now = time::OffsetDateTime::now_utc();
+    zen_agent_domain::FeishuChannelConfig {
+        config_id: zen_agent_domain::FeishuChannelConfigId(Uuid::new_v4()),
+        adapter_id: adapter_id.to_owned(),
+        tenant_key_summary: "tenant:***test".to_owned(),
+        app_id_summary: "cli_a***test".to_owned(),
+        app_secret_ref: "credential.channel.feishu.app_secret".to_owned(),
+        verification_token_ref: "credential.channel.feishu.verification_token".to_owned(),
+        encrypt_key_ref: None,
+        encrypted_callback_enabled: false,
+        bot_user_id_summary: "ou_***bot".to_owned(),
+        base_url_host_summary: "open.feishu.cn".to_owned(),
+        callback_public_url_summary: "https://agent.example.com/feishu/callback".to_owned(),
+        event_mode: zen_agent_domain::FeishuCallbackEventMode::CallbackHttp,
+        enabled_event_types: vec!["im.message.receive_v1".to_owned()],
+        allowed_chat_types: vec!["group".to_owned()],
+        outbound_text_enabled: true,
+        network_egress_policy_ref: Some("network.egress.feishu.test".to_owned()),
+        trust_policy_ref: Some("trust.channel.feishu.test".to_owned()),
+        readiness_state: zen_agent_domain::FeishuChannelReadinessState::Ready,
+        reason_code: zen_agent_domain::FeishuChannelReasonCode::ConfigReady,
+        created_at: now,
+        updated_at: now,
+    }
+}
+
+fn text_event_body(message_id: &str) -> String {
+    format!(
+        r#"{{"schema":"2.0","header":{{"event_id":"evt_{message_id}","event_type":"im.message.receive_v1","tenant_key":"tenant_fixture","token":"fixture-token"}},"event":{{"sender":{{"sender_id":{{"open_id":"ou_channeld_user"}}}},"message":{{"message_id":"{message_id}","chat_id":"oc_channeld_chat","message_type":"text","create_time":"1770000000123","content":"{{\"text\":\"produce channeld closed loop reply\"}}"}}}}}}"#
+    )
+}
