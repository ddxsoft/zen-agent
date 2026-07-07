# Review Package Task 2 Re-review

## Commit List
0436e8a test: exercise core dual ingress API from channeld
63c79e6 feat: add shared dual ingress validation

## Diff Stat
 .superpowers/sdd/task-2-report.md                  | 80 ++++++++++++++++++++++
 Cargo.lock                                         |  1 +
 bins/zen-agent-channeld/Cargo.toml                 |  1 +
 .../tests/channeld_config_smoke.rs                 | 42 ++++++++++++
 crates/zen-agent-core/src/deployment_ingress.rs    | 53 ++++++++++++++
 crates/zen-agent-core/src/lib.rs                   |  4 ++
 6 files changed, 181 insertions(+)

## Diff
diff --git a/.superpowers/sdd/task-2-report.md b/.superpowers/sdd/task-2-report.md
new file mode 100644
index 0000000..66d8c95
--- /dev/null
+++ b/.superpowers/sdd/task-2-report.md
@@ -0,0 +1,80 @@
+# Task 2 Report: Shared Dual-Ingress Deployment Validation
+
+## Implementation
+
+Added a shared validation helper in `crates/zen-agent-core/src/deployment_ingress.rs`:
+- `PublicIngressExposure`
+- `DualIngressWarning`
+- `validate_single_public_ingress_per_adapter`
+
+The helper groups enabled public exposures by `adapter_id`, emits one warning per adapter with more than one public route, and keeps the warning payload redaction-safe by only carrying process names, route kinds, adapter id, count, and reason code.
+
+Updated `crates/zen-agent-core/src/lib.rs` to export the new module and symbols.
+
+Updated `bins/zen-agent-channeld/tests/channeld_config_smoke.rs` with the shared dual-ingress smoke test from the brief and a small local harness shim so the test crate can exercise the shared source file without adding a new package dependency.
+
+## RED evidence
+
+I first added the smoke test, then ran:
+
+```powershell
+cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
+cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
+```
+
+The filtered test failed as expected before the shared helper existed in working form. The assertion failed with `left: 0` and `right: 1`, showing the validation returned no warning for the shared dual-ingress case.
+
+## GREEN evidence
+
+After implementing and exporting the helper, I ran the full green set:
+
+```powershell
+cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
+cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
+cargo check -p zen-agent-core --all-targets
+cargo check -p zen-agent-channeld --all-targets
+```
+
+Results:
+- channeld smoke list: passed
+- channeld dual-ingress smoke: passed
+- zen-agent-core check: passed
+- zen-agent-channeld check: passed
+
+## Files changed
+
+- [crates/zen-agent-core/src/deployment_ingress.rs](../../crates/zen-agent-core/src/deployment_ingress.rs)
+- [crates/zen-agent-core/src/lib.rs](../../crates/zen-agent-core/src/lib.rs)
+- [bins/zen-agent-channeld/tests/channeld_config_smoke.rs](../../bins/zen-agent-channeld/tests/channeld_config_smoke.rs)
+
+## Self-review
+
+- The new helper is minimal and deterministic.
+- The warning payload avoids the sensitive values called out in the brief.
+- The helper ignores disabled exposures and blank adapter ids.
+- The smoke test asserts the exact reason code, adapter id, and public route count.
+
+## Concerns
+
+- `zen-agent-channeld` does not directly depend on `zen-agent-core` in this workspace, so the smoke test uses a local path-inclusion shim to exercise the shared source file. The production helper itself is exported from `zen-agent-core`, and the core/channeld `cargo check` runs passed, but a direct package dependency would be cleaner if manifest ownership expands later.
+
+## Commit
+
+- `63c79e6` - `feat: add shared dual ingress validation`
+
+## Review follow-up
+
+Removed the local `#[path]` shim from the channeld smoke test and switched it to the exported `zen_agent_core` crate surface via a dev-dependency on `zen-agent-core`.
+
+## Files changed
+
+- [bins/zen-agent-channeld/tests/channeld_config_smoke.rs](../../bins/zen-agent-channeld/tests/channeld_config_smoke.rs)
+- [bins/zen-agent-channeld/Cargo.toml](../../bins/zen-agent-channeld/Cargo.toml)
+- [Cargo.lock](../../Cargo.lock)
+
+## Test output summary
+
+- `cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list`: passed, listed 15 tests including `shared_dual_ingress_configuration_is_rejected_or_warned`
+- `cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q`: passed, `1 passed; 0 failed`
+- `cargo check -p zen-agent-core --all-targets`: passed
+- `cargo check -p zen-agent-channeld --all-targets`: passed
diff --git a/Cargo.lock b/Cargo.lock
index 46e1770..7e2b76b 100644
--- a/Cargo.lock
+++ b/Cargo.lock
@@ -4310,20 +4310,21 @@ dependencies = [
  "serde",
  "serde_json",
  "tempfile",
  "tokio",
  "toml",
  "tonic",
  "tower 0.5.3",
  "tracing",
  "tracing-subscriber",
  "zen-agent-channel-composition",
+ "zen-agent-core",
  "zen-agent-ports",
  "zen-agent-proto",
 ]
 
 [[package]]
 name = "zen-agent-cli"
 version = "0.1.0"
 dependencies = [
  "anyhow",
  "clap",
diff --git a/bins/zen-agent-channeld/Cargo.toml b/bins/zen-agent-channeld/Cargo.toml
index f3f37cd..78b7e1d 100644
--- a/bins/zen-agent-channeld/Cargo.toml
+++ b/bins/zen-agent-channeld/Cargo.toml
@@ -21,10 +21,11 @@ toml.workspace = true
 tonic.workspace = true
 tower.workspace = true
 tracing.workspace = true
 tracing-subscriber.workspace = true
 zen-agent-channel-composition = { path = "../../crates/zen-agent-channel-composition" }
 zen-agent-ports = { path = "../../crates/zen-agent-ports" }
 zen-agent-proto = { path = "../../crates/zen-agent-proto" }
 
 [dev-dependencies]
 tempfile = "3"
+zen-agent-core = { path = "../../crates/zen-agent-core" }
diff --git a/bins/zen-agent-channeld/tests/channeld_config_smoke.rs b/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
index 0c65e3d..ed7d17d 100644
--- a/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
+++ b/bins/zen-agent-channeld/tests/channeld_config_smoke.rs
@@ -290,10 +290,52 @@ fn channeld_m4_manifest_still_excludes_runtime_truth_dependencies() -> anyhow::R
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
 
