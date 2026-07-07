# Review Package Task 2

## Commit List
63c79e6 feat: add shared dual ingress validation

## Diff Stat
 .../tests/channeld_config_smoke.rs                 | 51 +++++++++++++++++++++
 crates/zen-agent-core/src/deployment_ingress.rs    | 53 ++++++++++++++++++++++
 crates/zen-agent-core/src/lib.rs                   |  4 ++
 3 files changed, 108 insertions(+)

## Diff
diff --git a/bins/zen-agent-channeld/tests/channeld_config_smoke.rs b/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
index 0c65e3d..6d63b63 100644
--- a/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
+++ b/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
@@ -1,10 +1,19 @@
+mod zen_agent_core {
+    #[path = "../../../../crates/zen-agent-core/src/deployment_ingress.rs"]
+    mod deployment_ingress;
+
+    pub use deployment_ingress::{
+        validate_single_public_ingress_per_adapter, PublicIngressExposure,
+    };
+}
+
 #[test]
 fn channeld_package_smoke_compiles() {
     assert_eq!(zen_agent_channeld::package_name(), "zen-agent-channeld");
 }
 
 #[test]
 fn defaults_disable_all_listeners_and_pollers() -> anyhow::Result<()> {
     let config = zen_agent_channeld::config::ChanneldConfig::default();
 
     assert_eq!(config.service.grpc_endpoint, "http://127.0.0.1:50051");
@@ -290,10 +299,52 @@ fn channeld_m4_manifest_still_excludes_runtime_truth_dependencies() -> anyhow::R
         "zen-agent-llm-bridge",
         "sqlx",
     ] {
         assert!(
             !manifest.contains(forbidden),
             "channeld manifest must not include forbidden dependency: {forbidden}"
         );
     }
     Ok(())
 }
+
+#[test]
+fn shared_dual_ingress_configuration_is_rejected_or_warned() {
+    let warnings = zen_agent_core::validate_single_public_ingress_per_adapter(&[
+        zen_agent_core::PublicIngressExposure {
+            process: "zen-agent-service".to_owned(),
+            adapter_id: "feishu.default".to_owned(),
+            route_kind: "legacy_service_http".to_owned(),
+            public_enabled: true,
+            public_url_summary: Some("https://agent.example.com/feishu/service".to_owned()),
+        },
+        zen_agent_core::PublicIngressExposure {
+            process: "zen-agent-channeld".to_owned(),
+            adapter_id: "feishu.default".to_owned(),
+            route_kind: "channeld_webhook".to_owned(),
+            public_enabled: true,
+            public_url_summary: Some("https://agent.example.com/feishu/channeld".to_owned()),
+        },
+        zen_agent_core::PublicIngressExposure {
+            process: "zen-agent-channeld".to_owned(),
+            adapter_id: "email.default".to_owned(),
+            route_kind: "fixture_email_poll".to_owned(),
+            public_enabled: false,
+            public_url_summary: None,
+        },
+    ]);
+
+    assert_eq!(warnings.len(), 1);
+    assert_eq!(warnings[0].reason_code, "DUAL_INGRESS_WARNING");
+    assert_eq!(warnings[0].adapter_id, "feishu.default");
+    assert_eq!(warnings[0].public_route_count, 2);
+    let rendered = format!("{warnings:?}");
+    assert!(rendered.contains("zen-agent-service"));
+    assert!(rendered.contains("zen-agent-channeld"));
+    assert!(!rendered.contains("app_secret"));
+    assert!(!rendered.contains("verification_token"));
+    assert!(!rendered.contains("encrypt_key"));
+    assert!(!rendered.contains("tenant_access_token"));
+    assert!(!rendered.contains("Bearer "));
+    assert!(!rendered.contains("raw_payload"));
+    assert!(!rendered.contains("raw_response"));
+}
diff --git a/crates/zen-agent-core/src/deployment_ingress.rs b/crates/zen-agent-core/src/deployment_ingress.rs
new file mode 100644
index 0000000..5be7b66
--- /dev/null
+++ b/crates/zen-agent-core/src/deployment_ingress.rs
@@ -0,0 +1,53 @@
+use serde::{Deserialize, Serialize};
+use std::collections::BTreeMap;
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
+pub struct PublicIngressExposure {
+    pub process: String,
+    pub adapter_id: String,
+    pub route_kind: String,
+    pub public_enabled: bool,
+    pub public_url_summary: Option<String>,
+}
+
+#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
+pub struct DualIngressWarning {
+    pub reason_code: String,
+    pub adapter_id: String,
+    pub public_route_count: usize,
+    pub process_summaries: Vec<String>,
+    pub route_kinds: Vec<String>,
+}
+
+pub fn validate_single_public_ingress_per_adapter(
+    exposures: &[PublicIngressExposure],
+) -> Vec<DualIngressWarning> {
+    let mut by_adapter: BTreeMap<&str, Vec<&PublicIngressExposure>> = BTreeMap::new();
+    for exposure in exposures.iter().filter(|exposure| exposure.public_enabled) {
+        if !exposure.adapter_id.trim().is_empty() {
+            by_adapter
+                .entry(exposure.adapter_id.as_str())
+                .or_default()
+                .push(exposure);
+        }
+    }
+
+    by_adapter
+        .into_iter()
+        .filter_map(|(adapter_id, routes)| {
+            if routes.len() <= 1 {
+                return None;
+            }
+            Some(DualIngressWarning {
+                reason_code: "DUAL_INGRESS_WARNING".to_owned(),
+                adapter_id: adapter_id.to_owned(),
+                public_route_count: routes.len(),
+                process_summaries: routes
+                    .iter()
+                    .map(|route| route.process.clone())
+                    .collect(),
+                route_kinds: routes.iter().map(|route| route.route_kind.clone()).collect(),
+            })
+        })
+        .collect()
+}
diff --git a/crates/zen-agent-core/src/lib.rs b/crates/zen-agent-core/src/lib.rs
index 79eb172..570e327 100644
--- a/crates/zen-agent-core/src/lib.rs
+++ b/crates/zen-agent-core/src/lib.rs
@@ -1,16 +1,20 @@
 mod compression;
+mod deployment_ingress;
 mod local_profile;
 
 pub use compression::{
     compress_transcript_for_context, ContextCompressionDecision, ContextCompressionPolicy,
 };
+pub use deployment_ingress::{
+    validate_single_public_ingress_per_adapter, DualIngressWarning, PublicIngressExposure,
+};
 pub use local_profile::{
     initialize_workspace_local_profile, load_client_profile_config, load_service_profile_config,
     BackgroundSchedulerProfileConfig, CapabilityName, CapabilitySupportProfileConfig,
     CapabilitySupportState, ChannelDeliveryTickerProfileConfig, ChatModelProfileConfig,
     ClientProfileConfig, LocalProfileLayout, MemoryArchivistThresholdProfileConfig,
     MemoryDepositionProfileConfig, ModelProfileEntry, ProviderCapabilityProfileConfig,
     ServiceProfileConfig, UnsupportedCapabilityReason,
 };
 use zen_agent_domain::WorkspaceId;
 
