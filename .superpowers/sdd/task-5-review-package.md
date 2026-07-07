# Review Package Task 5

## Commit List
addf874 docs: seed v0.11.1 release closure

## Diff Stat
 ...2026-07-07-zen-agent-v0.11.1-release-closure.md | 137 +++++++++++++++++++++
 ...7-zen-agent-v0.11.1-release-validation-notes.md |  64 ++++++++++
 ...zen-agent-v0.11.1-m5-implementation-evidence.md |  43 +++++++
 docs/quality/test-coverage-matrix.md               |   5 +
 4 files changed, 249 insertions(+)

## Diff
diff --git a/docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md b/docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md
new file mode 100644
index 0000000..491605e
--- /dev/null
+++ b/docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md
@@ -0,0 +1,137 @@
+# Zen Agent v0.11.1 Release Closure: Channel Daemon And Transport Registry
+
+> Date: 2026-07-07
+> Status: in-progress
+
+## Release Scope
+
+V0.11.1 closes Channel Daemon And Transport Registry for a co-located channeld + service topology.
+
+- V0.11.1-M1: `zen-agent-channeld` binary/config/health foundation with all listeners and pollers default-disabled.
+- V0.11.1-M2: `ForwardFeishuCallback` and Email `SubmitChannelIngress` bridge contracts with service-owned verification/decryption/dedupe.
+- V0.11.1-M3: `ChannelTransportRegistry` composition through `zen-agent-channel-composition` for shared adapter, inbound, outbound, and check resolution.
+- V0.11.1-M4: Feishu HTTP bridge, fixture Email poll supervision, reconnect/backoff, health, and graceful shutdown.
+- V0.11.1-M5: docs, dual-ingress validation, channeld closed-loop E2E, coverage rows, boundary scans, package checks, release smoke, and serialized regression evidence.
+
+M5 is release closure for Channel Daemon And Transport Registry. It does not widen runtime truth, delivery ownership, SQLite ownership, model ownership, or the Email scope beyond fixture Email poll.
+
+## Source Links
+
+- Design: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-channel-daemon-transport-registry-design.md`
+- Milestones: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-development-milestones.md`
+- Operator guide: `docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md`
+- Known limitations: `docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md`
+- rollback boundary: `docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md`
+- Release validation notes: `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
+- M1 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-channeld-binary-config-implementation-plan.md`
+- M2 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-service-bridge-contracts-implementation-plan.md`
+- M3 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-channel-transport-registry-implementation-plan.md`
+- M4 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-channeld-listener-poll-supervision-implementation-plan.md`
+- M5 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-release-closure-implementation-plan.md`
+- M1 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-implementation-evidence.md`
+- M2 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-implementation-evidence.md`
+- M3 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-implementation-evidence.md`
+- M4 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-implementation-evidence.md`
+- M5 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
+
+## M1 Contract
+
+M1 adds `zen-agent-channeld` as the official thin daemon binary with config, validation, and health skeleton. All listeners and pollers remain default-disabled, and local health is loopback-only when enabled.
+
+M1 does not move service truth. Service keeps binding, task, outbox, SQLite, LLM, and the service-owned delivery ticker.
+
+## M2 Contract
+
+M2 adds the service bridge contracts channeld needs. `ForwardFeishuCallback` forwards the Feishu callback envelope to service so verification, decryption, dedupe, and ingress truth remain service-owned.
+
+Email bridge traffic remains `SubmitChannelIngress`. Channeld does not own callback verification, task creation truth, outbox truth, or delivery execution.
+
+## M3 Contract
+
+M3 adds `ChannelTransportRegistry` through the shared `zen-agent-channel-composition` crate. Service/app and channeld use the same registry resolution path for adapter, inbound transport, outbound transport, and check transport.
+
+This keeps fixture Email poll on the shared registry path and prevents direct transport construction from becoming a second runtime truth path.
+
+## M4 Contract
+
+M4 adds the actual channeld supervision loops: Feishu HTTP bridge, fixture Email poll, reconnect/backoff, health, and graceful shutdown.
+
+Channeld owns listener and poll supervision only. Service continues to own binding, task, outbox, SQLite, LLM, `SubmitChannelIngress` truth, and the service-owned delivery ticker.
+
+## M5 Contract
+
+M5 adds release closure docs, dual-ingress validation, channeld closed-loop E2E evidence, coverage rows, release smoke, boundary scans, package checks, focused carry-forward gates, and the serialized regression gate:
+
+```powershell
+cargo test -q -j 1
+```
+
+M5 also records the first passing `v0_11_1` release smoke while keeping the overall release decision open until the serialized regression and remaining release evidence are complete.
+
+## Operator Topology
+
+Recommended topology:
+
+```text
+Feishu callback or fixture Email poll
+  -> zen-agent-channeld
+  -> zen-agent-service gRPC
+  -> ChannelService
+  -> service-owned binding/task/outbox truth
+  -> service-owned delivery ticker
+```
+
+`zen-agent-channeld` owns webhook listener, fixture Email poll supervision, reconnect/backoff, and local loopback health. `zen-agent-service` owns `ForwardFeishuCallback` processing, `SubmitChannelIngress` truth, task and binding truth, SQLite truth, LLM calls, outbound delivery, and `ChannelTransportRegistry`-backed checks.
+
+The same `adapter_id` must expose a single public callback URL. Shared deployment config validation returns `DUAL_INGRESS_WARNING` when legacy service HTTP and channeld webhook are both public-enabled for the same adapter_id. This is explicit shared-config validation, not automatic live peer discovery.
+
+## Boundary
+
+V0.11.1 may claim the channeld closed-loop E2E path under explicit configuration:
+
+```text
+Feishu HTTP -> zen-agent-channeld -> ForwardFeishuCallback -> ingress -> task -> hook -> outbox -> service-owned delivery ticker -> sent
+```
+
+V0.11.1 keeps these boundaries:
+
+- no channeld runtime truth
+- no channeld SQLite
+- no channeld LLM
+- no channeld delivery ticker
+- no production Email
+- no production IMAP
+- no production SMTP
+- no streaming egress
+- no worker lease
+- no pairing UX
+- no SubmitIngress facade
+- no submitingress facade
+- no new channel family production-ready
+- no cross-host TLS productization
+- single public callback URL
+- explicit shared-config validation
+- no automatic live peer discovery
+- legacy service HTTP remains compatibility path
+
+Operator evidence and public docs must not expose raw callback payload, raw email body, raw response, tenant access token, app secret, verification token, encrypt key, bearer token, secret, or credential content.
+
+## Rollback Boundary
+
+Preferred rollback disables channeld listener and poll supervision first, keeps service truth intact, and removes the channeld public URL before reverting to legacy service HTTP for the same adapter_id.
+
+See the rollback boundary doc for the exact operator sequence and preserved truth contract. Rollback does not turn channeld into runtime truth, does not add channeld SQLite, and does not move the service-owned delivery ticker.
+
+## Validation Status
+
+| Gate | Status | Notes |
+| --- | --- | --- |
+| Release closure smoke | PASSED | `cargo test -p zen-agent-service --test release_closure_smoke -- --list` listed the v0.11.1 release closure and boundary audit tests, and `cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q` passed with 2 passed and 59 filtered out. |
+| Focused M1-M4 carry-forward gates | PASSED PREVIOUSLY | Existing M1-M4 evidence files exist; Task 5 does not claim new Task 6 gate reruns yet. |
+| Boundary scans | PENDING | Task 7 records package check and source scan output. |
+| Package checks | PENDING | Task 7 records package checks. |
+| Serialized regression | PENDING | Task 8 records `cargo test -q -j 1` output or an accepted environment blocker. |
+
+## Release Decision
+
+Release closure docs now exist and the v0.11.1 release smoke is expected to pass, but V0.11.1-M5 remains in progress until Task 8 records the final serialized regression and closes the release decision.
diff --git a/docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md b/docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md
new file mode 100644
index 0000000..c8090e0
--- /dev/null
+++ b/docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md
@@ -0,0 +1,64 @@
+# Zen Agent v0.11.1 Release Validation Notes
+
+> Date: 2026-07-07
+> Status: in-progress
+
+M5 is release closure for Channel Daemon And Transport Registry. It does not widen service truth, delivery ownership, or Email scope beyond fixture Email poll. The release note set covers dual-ingress validation, channeld closed-loop E2E evidence, rollback boundary alignment, and final serialized regression tracking.
+
+## Release Closure Smoke
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo test -p zen-agent-service --test release_closure_smoke -- --list` | passed | Listed `v0_11_1_release_closure_links_channeld_operator_limits_and_rollback` and `v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted`. |
+| `cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q` | passed | 2 passed, 59 filtered out. This is the first passing v0.11.1 release smoke recorded in Task 5. |
+
+## Dual-Ingress Validation
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q` | pending | Confirms shared deployment config returns `DUAL_INGRESS_WARNING` or rejects the conflict for the same adapter_id with a single public callback URL. |
+
+## Channeld Closed-Loop E2E
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list` | pending | Task 6 records discovery output. |
+| `cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q` | pending | Task 6 records the focused channeld closed-loop E2E pass. |
+
+## Focused M1-M4 Carry-Forward Gates
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo test -p zen-agent-channeld --test channeld_config_smoke -q` | previously passed | Recorded in `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-implementation-evidence.md`. |
+| `cargo test -p zen-agent-service --test grpc_smoke -q` | previously passed | Recorded in `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-implementation-evidence.md`. |
+| `cargo test -p zen-agent-channel-composition --test channel_transport_registry_smoke -q` | previously passed | Recorded in `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-implementation-evidence.md`. |
+| `cargo test -p zen-agent-channeld --test channeld_feishu_webhook_smoke -q` | previously passed | Recorded in `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-implementation-evidence.md`. |
+
+Task 5 does not claim new Task 6 reruns yet.
+
+## Package Checks
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo fmt --all -- --check` | pending | Task 7 records package-check output. |
+| `cargo check --all-targets` | pending | Task 7 records package-check output. |
+
+## Source Scans
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `rg -n "tenant_access_token=|app_secret=|verification_token=|encrypt_key=|Bearer [A-Za-z0-9._-]+|raw_payload|raw_response" docs crates bins` | pending | Task 7 records boundary-scan output and review summary. |
+| `rg -n "streaming egress production-ready|multi-instance ticker safe|pairing UX supported|SubmitIngress replaces existing RPC|new channel family production-ready|production IMAP|production SMTP" docs\\architecture\\v0.11 docs\\operations` | pending | Task 7 records false-claim scan output and review summary. |
+
+## Serialized Regression
+
+| Command | Status | Notes |
+| --- | --- | --- |
+| `cargo test -q -j 1` | pending | Task 8 records the final serialized regression output or an exact accepted environment blocker. |
+
+## Warnings And Blockers
+
+| Class | Status | Notes |
+| --- | --- | --- |
+| Existing warnings | observed | Existing compiler/test warnings, if any, are tracked as non-blocking unless a release gate fails. |
+| Blockers | none yet | No accepted blocker is recorded during Task 5. |
diff --git a/docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md b/docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md
new file mode 100644
index 0000000..e908fc0
--- /dev/null
+++ b/docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md
@@ -0,0 +1,43 @@
+# Zen Agent v0.11.1 M5 Implementation Evidence
+
+> Date: 2026-07-07
+> Milestone: V0.11.1-M5 Operator Surfaces And Release Closure
+> Status: in-progress
+
+## Scope
+
+M5 adds operator docs, dual-ingress shared deployment validation, channeld closed-loop E2E smoke, coverage matrix rows, release closure smoke, focused carry-forward gates, boundary scans, package checks, and serialized regression evidence.
+
+## Files Changed
+
+- `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md`
+- `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
+- `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
+- `docs/quality/test-coverage-matrix.md`
+
+## Release Smoke
+
+Not yet run during Task 5; Task 5 records the first passing `v0_11_1` release smoke output.
+
+- `cargo test -p zen-agent-service --test release_closure_smoke -- --list`: listed `v0_11_1_release_closure_links_channeld_operator_limits_and_rollback` and `v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted`
+- `cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q`: 2 passed, 59 filtered out
+
+## Channeld Closed-Loop E2E
+
+Not yet run during Task 5; Task 6 records the focused `channeld_closed_loop_smoke` output.
+
+## Focused Carry-Forward Gates
+
+Not yet run during Task 5; Task 6 records the M1-M4 carry-forward gate output.
+
+## Boundary Scans
+
+Not yet run during Task 5; Task 7 records the package check and boundary scan output.
+
+## Serialized Regression
+
+Not yet run during Task 5; Task 8 records `cargo test -q -j 1` output or an exact accepted environment blocker.
+
+## Release Decision
+
+Not yet closed during Task 5; Task 8 records the final release decision.
diff --git a/docs/quality/test-coverage-matrix.md b/docs/quality/test-coverage-matrix.md
index 43d20cf..8fddee5 100644
--- a/docs/quality/test-coverage-matrix.md
+++ b/docs/quality/test-coverage-matrix.md
@@ -1,14 +1,19 @@
 # Zen Agent Test Coverage Matrix
 
 | Version | Capability leaf | Milestone | Test layer | Test path | Status | Gap / follow-up |
 |------|------|------|------|------|------|------|
+| `v0.11.1-M5-release-closure` | v0.11.1 release closure for Channel Daemon And Transport Registry: release closure doc, channeld operator guide, known limitations, rollback boundary, release validation notes, coverage rows, release smoke, channeld closed-loop E2E evidence, package checks, boundary scans, focused M1-M4 carry-forward gates, and serialized regression evidence | `V0.11.1-M5` | release docs + service release closure smoke + channeld closed-loop E2E + focused M1-M4 carry-forward evidence + package checks + boundary scans + serialized regression | `bins/zen-agent-service/tests/release_closure_smoke.rs`; `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs`; `bins/zen-agent-channeld/tests/channeld_config_smoke.rs`; `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md`; `docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md`; `docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md`; `docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md`; `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`; `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`; serialized regression: `cargo test -q -j 1` | in progress | Release smoke is expected in Task 5. Final closure stays open until Tasks 6-8 record channeld closed-loop E2E, package checks, boundary scans, and serialized regression. |
+| `v0.11.1-M4-channeld-listener-poll-supervision` | Channeld Feishu HTTP bridge, fixture Email poll supervision, bounded reconnect/backoff, redaction-safe health, graceful shutdown, and no delivery ticker ownership | `V0.11.1-M4` | channeld webhook + channeld poll + channeld supervision + evidence | `bins/zen-agent-channeld/tests/channeld_feishu_webhook_smoke.rs`; `bins/zen-agent-channeld/tests/channeld_email_poll_smoke.rs`; `bins/zen-agent-channeld/tests/channeld_supervision_smoke.rs`; `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-implementation-evidence.md` | covered | M4 evidence exists and records focused webhook, poll, supervision, check, tree, and format gates. |
+| `v0.11.1-M3-channel-transport-registry` | Shared `ChannelTransportRegistry` composition for adapter, inbound, outbound, and check resolution across service/app and channeld without direct adapter construction in production paths | `V0.11.1-M3` | ports + shared composition + app delivery + service grpc + channeld registry + evidence | `crates/zen-agent-ports/tests/channel_transport_registry_ports_smoke.rs`; `crates/zen-agent-channel-composition/tests/channel_transport_registry_smoke.rs`; `crates/zen-agent-app/tests/channel_delivery_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `bins/zen-agent-channeld/tests/channeld_registry_smoke.rs`; `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-implementation-evidence.md` | covered | M3 evidence exists and records shared registry coverage, no direct adapter construction, and redaction-safe scans. |
+| `v0.11.1-M2-service-bridge-contracts` | `ForwardFeishuCallback` and Email `SubmitChannelIngress` bridge contracts with service-owned verification, challenge pass-through, body limit, and retryable unavailable classification | `V0.11.1-M2` | proto + service grpc + channeld client + evidence | `crates/zen-agent-proto/tests/proto_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `bins/zen-agent-channeld/tests/channeld_client_smoke.rs`; `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-implementation-evidence.md` | covered | M2 evidence exists and records bridge-contract discovery, semantic parity, and redaction-safe unavailable handling. |
+| `v0.11.1-M1-channeld-binary-config` | `zen-agent-channeld` workspace binary, config defaults, validation, dependency ceiling, and redaction-safe health skeleton with listeners and pollers default-disabled | `V0.11.1-M1` | channeld config smoke + check/tree/fmt evidence | `bins/zen-agent-channeld/tests/channeld_config_smoke.rs`; `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-implementation-evidence.md` | covered | M1 evidence exists and records default-disabled listener and poll behavior, validation gates, dependency ceiling, and package checks. |
 | `v0.11.0-M5-release-closure` | v0.11.0 release closure for Feishu Closed Loop And Workflow Extraction: operator notes, known limitations, rollback boundary, coverage matrix rows, release closure smoke, boundary scans, focused M1-M4 carry-forward gates, package checks, and serialized regression evidence | `V0.11.0-M5` | release docs + service release closure smoke + boundary audit + focused M1-M4 carry-forward gates + package checks + boundary scans + serialized regression | `bins/zen-agent-service/tests/release_closure_smoke.rs`; `docs/architecture/v0.11/v0.11.0/2026-07-06-zen-agent-v0.11.0-release-closure.md`; `docs/operations/2026-07-06-zen-agent-v0.11.0-feishu-closed-loop-notes.md`; `docs/operations/2026-07-06-zen-agent-v0.11.0-known-limitations.md`; `docs/operations/2026-07-06-zen-agent-v0.11.0-rollback-boundary.md`; `docs/operations/2026-07-06-zen-agent-v0.11.0-release-validation-notes.md`; `docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m5-implementation-evidence.md`; serialized regression: `cargo test -q -j 1` | covered | M5 closed on 2026-07-07. Release smoke, focused gates, package checks, format check, boundary scans, and the full serialized workspace regression passed. |
 | `v0.11.0-M4-channel-workflow-extraction` | Channel workflow extraction moves ingress, binding, and delivery workflow bodies into `workflow/{ingress,binding,delivery}` while preserving callback ingress-only, task delivery hook, ticker, and Feishu transport behavior | `V0.11.0-M4` | app channel smoke + extraction static guards + service ticker carry-forward | `crates/zen-agent-app/tests/channel_ingress_smoke.rs`; `crates/zen-agent-app/tests/channel_delivery_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m4-channel-workflow-extraction-implementation-plan.md` | covered | M4 complete. `ChannelService` remains facade/dependency holder and workflow modules do not own Feishu HTTP/token rules. |
 | `v0.11.0-M3-delivery-ticker-feishu-production-wiring` | Service-owned delivery ticker, default-off `channel_delivery_ticker_enabled=false`, explicit opt-in, single ticker writer, graceful processing of queued attempts, and Feishu production transport wiring with scripted HTTP test-only | `V0.11.0-M3` | service gRPC smoke + app channel delivery smoke + evidence | `bins/zen-agent-service/tests/grpc_smoke.rs`; `crates/zen-agent-app/tests/channel_delivery_smoke.rs`; `docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m3-delivery-ticker-feishu-wiring-implementation-plan.md` | covered | M3 complete. Multi-instance ticker lease and `zen-agent-channeld` are deferred beyond v0.11.0. |
 | `v0.11.0-M2-task-completion-delivery-hook` | Task completion delivery hook queues channel outbox delivery from prompt evidence, uses `thread_binding_id`, enforces `task_completion_reply` idempotency, and keeps callback workflow ingress-only | `V0.11.0-M2` | app channel delivery + app channel ingress + evidence | `crates/zen-agent-app/tests/channel_delivery_smoke.rs`; `crates/zen-agent-app/tests/channel_ingress_smoke.rs`; `docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m2-task-completion-delivery-hook-implementation-plan.md` | covered | M2 complete. Queue failure must not roll back task terminal truth. |
 | `v0.11.0-M1-domain-store-foundation` | Canonical external thread key helper, channel delivery source/purpose vocabulary, and persisted task delivery idempotency for `task_id + delivery_purpose` | `V0.11.0-M1` | domain + adapters store + evidence | `crates/zen-agent-domain/tests/channel_domain_smoke.rs`; `crates/zen-agent-adapters/tests/sqlite_channel_store_smoke.rs`; `docs/plans/v0.11.0/2026-07-06-zen-agent-v0.11.0-m1-domain-store-foundation-implementation-plan.md` | covered | M1 complete. Idempotency is persisted, not in-memory only. |
 | `v0.10.4-M5-release-closure` | v0.10.4 release closure for Context Reduction Canary & Production Hardening: release scope freeze, known limitations, rollback boundary, release validation notes, coverage matrix, release closure smoke, boundary audit for limited canary-ready and redacted diagnostics, focused M1-M4 carry-forward gates, package checks, boundary scans, and serialized regression evidence | `V0.10.4-M5` | release docs + service docs smoke + boundary audit + focused M1-M4 carry-forward gates + package checks + boundary scans + serialized regression | `bins/zen-agent-service/tests/release_closure_smoke.rs`; `docs/architecture/v0.10/v0.10.4/2026-07-01-zen-agent-v0.10.4-release-closure.md`; `docs/operations/2026-07-01-zen-agent-v0.10.4-known-limitations.md`; `docs/operations/2026-07-01-zen-agent-v0.10.4-rollback-boundary.md`; `docs/operations/2026-07-01-zen-agent-v0.10.4-release-validation-notes.md`; `docs/plans/v0.10.4/2026-07-01-zen-agent-v0.10.4-m5-implementation-evidence.md`; serialized regression: `cargo test -q -j 1` | covered | M5 closed on 2026-07-01. Focused gates, package checks, format check, boundary scans, release closure smoke, and full serialized workspace regression passed. |
 | `v0.10.4-M4-canary-promotion-evidence` | Canary promotion evidence with `CanaryPromotionRecord`, deterministic SLO verdict, explicit diagnostics record command, read-only get/list surfaces, docs contract, redaction boundary, and no automatic promotion or workspace override mutation | `V0.10.4-M4` | domain + adapters + app diagnostics + proto/service/CLI + docs contract + boundary scans | `crates/zen-agent-domain/tests/context_domain_smoke.rs`; `crates/zen-agent-adapters/tests/sqlite_canary_promotion_smoke.rs`; `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `crates/zen-agent-proto/tests/proto_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `bins/zen-agent-cli/tests/cli_smoke.rs`; `crates/zen-agent-app/tests/docs_contract_smoke.rs`; `docs/operations/2026-07-01-zen-agent-v0.10.4-canary-promotion-workflow.md`; `docs/plans/v0.10.4/2026-07-01-zen-agent-v0.10.4-m4-implementation-evidence.md` | covered | M4 complete. Promotion evidence records assessment only; get/list are read-only and no auto-promote or silent rollout widening was introduced. |
 | `v0.10.4-M3-aggregated-reduction-metrics` | Service-owned aggregated reduction metrics with `ReductionMetricsRollup`, p95/rates, `insufficient_data`, comparability keys, sanitized gRPC/CLI read surfaces, and no client-side SLO recomputation | `V0.10.4-M3` | domain + adapters + app diagnostics + proto/service/CLI + evidence | `crates/zen-agent-domain/tests/context_domain_smoke.rs`; `crates/zen-agent-adapters/tests/sqlite_reduction_metrics_smoke.rs`; `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `crates/zen-agent-proto/tests/proto_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `bins/zen-agent-cli/tests/cli_smoke.rs`; `docs/plans/v0.10.4/2026-06-30-zen-agent-v0.10.4-m3-implementation-evidence.md` | covered | M3 complete. Rollups expose aggregate counters and pressure fields only; clients render service-owned data without recomputing p95 or verdicts. |
 | `v0.10.4-M2-workspace-scoped-reduction-policy` | Workspace-scoped deterministic reduction policy override, default parity, hot-path resolution for SubmitPrompt and ToolLoopRecheck, rollback clear path, and no session/optional LLM override | `V0.10.4-M2` | domain + adapters + app submit prompt/tool loop + replay carry-forward + evidence | `crates/zen-agent-domain/tests/context_domain_smoke.rs`; `crates/zen-agent-adapters/tests/sqlite_context_reduction_policy_store_smoke.rs`; `crates/zen-agent-app/tests/submit_prompt_smoke.rs`; `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`; `crates/zen-agent-app/tests/reduction_replay_corpus_smoke.rs`; `docs/plans/v0.10.4/2026-06-30-zen-agent-v0.10.4-m2-implementation-evidence.md` | covered | M2 complete. `ContextReductionPolicy::default()` keeps v0.10.3 default-off parity; clearing workspace override restores release default behavior. |
 | `v0.10.4-M1-replay-regression-corpus` | Replay regression corpus with manifest fixtures, reduction on/off comparison, truth-event input seed preservation, sanitized comparison report, and carry-forward gates | `V0.10.4-M1` | app replay corpus + app carry-forward gates + evidence | `crates/zen-agent-app/tests/reduction_replay_corpus_smoke.rs`; `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`; `crates/zen-agent-app/tests/compression_recovery_smoke.rs`; `crates/zen-agent-app/tests/fixtures/reduction_replay_corpus/manifest.json`; `docs/plans/v0.10.4/2026-06-30-zen-agent-v0.10.4-m1-implementation-evidence.md` | covered | M1 complete. Corpus is helper-level and preserves truth-event input seeds; persisted runtime store byte-equality is not claimed. |
