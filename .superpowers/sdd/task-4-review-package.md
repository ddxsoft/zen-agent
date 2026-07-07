# Review Package Task 4

## Commit List
d76d974 docs: add v0.11.1 channeld operator surfaces

## Diff Stat
 ...07-zen-agent-v0.11.1-channeld-operator-guide.md | 70 ++++++++++++++++++++++
 ...26-07-07-zen-agent-v0.11.1-known-limitations.md | 51 ++++++++++++++++
 ...26-07-07-zen-agent-v0.11.1-rollback-boundary.md | 58 ++++++++++++++++++
 3 files changed, 179 insertions(+)

## Diff
diff --git a/docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md b/docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md
new file mode 100644
index 0000000..9ff87c5
--- /dev/null
+++ b/docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md
@@ -0,0 +1,70 @@
+# Zen Agent v0.11.1 Channeld Operator Guide
+
+> Date: 2026-07-07
+> Status: in-progress
+
+## Scope
+
+V0.11.1 closes Channel Daemon And Transport Registry for a co-located channeld + service topology.
+
+## Recommended Topology
+
+Feishu callback or fixture Email transport -> zen-agent-channeld -> zen-agent-service gRPC -> ChannelService -> service-owned binding/task/outbox truth -> service-owned delivery ticker.
+
+## Channeld Responsibilities
+
+- Feishu webhook listener.
+- Fixture Email poll supervision.
+- Service gRPC bridge.
+- Reconnect/backoff and graceful shutdown.
+- Local loopback health.
+
+## Service Responsibilities
+
+- ForwardFeishuCallback verification/decryption/dedupe.
+- SubmitChannelIngress truth.
+- Binding, task, outbox, SQLite, LLM, and delivery ticker.
+- Feishu outbound delivery and transport checks through ChannelTransportRegistry.
+
+## Public Ingress Rule
+
+The same adapter_id must expose a single public callback URL. Shared deployment config validation returns DUAL_INGRESS_WARNING when legacy service HTTP and channeld webhook are both public-enabled for the same adapter_id.
+
+This is explicit shared-config validation, no automatic live peer discovery.
+
+## Health And Evidence
+
+Operators inspect channeld process health, service connection state, listener state, poll state, last success/error, checkpoint summary, registry resolution status, and dual_ingress_warning when shared config is visible. Health is local process scoped and redaction-safe.
+
+## Redaction
+
+Operator evidence must not expose raw callback payload, raw email body, raw response, tenant access token, app secret, verification token, encrypt key, bearer token, secret, or credential content.
+
+## Source Links
+
+- Design: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-channel-daemon-transport-registry-design.md`
+- Milestones: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-development-milestones.md`
+- V0.11.1-M1 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-channeld-binary-config-implementation-plan.md`
+- V0.11.1-M2 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-service-bridge-contracts-implementation-plan.md`
+- V0.11.1-M3 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-channel-transport-registry-implementation-plan.md`
+- V0.11.1-M4 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-channeld-listener-poll-supervision-implementation-plan.md`
+- V0.11.1-M5 plan: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-release-closure-implementation-plan.md`
+- V0.11.1-M1 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m1-implementation-evidence.md`
+- V0.11.1-M2 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m2-implementation-evidence.md`
+- V0.11.1-M3 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m3-implementation-evidence.md`
+- V0.11.1-M4 evidence: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m4-implementation-evidence.md`
+- V0.11.1-M5 evidence path: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
+
+## Release Boundary Reminder
+
+- no channeld runtime truth
+- no channeld SQLite
+- no channeld LLM
+- no channeld delivery ticker
+- no production Email / no production IMAP / no production SMTP
+- no streaming egress
+- no worker lease
+- no pairing UX
+- no SubmitIngress facade / no submitingress facade
+- no new channel family production-ready
+- no cross-host TLS productization
diff --git a/docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md b/docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md
new file mode 100644
index 0000000..ca0c6f6
--- /dev/null
+++ b/docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md
@@ -0,0 +1,51 @@
+# Zen Agent v0.11.1 Known Limitations
+
+> Date: 2026-07-07
+> Status: in-progress
+
+V0.11.1 closes Channel Daemon And Transport Registry for a co-located channeld + service topology. M5 remains release closure work and does not widen runtime scope.
+
+## Release Boundary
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
+Channeld owns listener and poll supervision only. Service remains the owner of binding, task, outbox, SQLite, LLM, SubmitChannelIngress truth, and the service-owned delivery ticker.
+
+Fixture Email poll is the only Email bridge in scope for v0.11.1. No production Email, no production IMAP, and no production SMTP are part of this release closure.
+
+Cross-host deployments are not productized in v0.11.1. The supported operator posture is a co-located channeld + service topology with a single public callback URL per adapter_id and explicit shared-config validation for dual-ingress conflicts.
+
+## Compatibility Boundary
+
+Legacy service HTTP remains a compatibility path, but it must not be public-enabled at the same time as the channeld webhook for the same adapter_id. Shared deployment config validation surfaces DUAL_INGRESS_WARNING rather than automatic live peer discovery.
+
+## Redaction Boundary
+
+Operator evidence and docs must not expose raw callback payload, raw email body, raw response, tenant access token, app secret, verification token, encrypt key, bearer token, secret, or credential content.
+
+## Release Gate
+
+Serialized regression is required before release closure is complete:
+
+```powershell
+cargo test -q -j 1
+```
+
+Until release closure docs, validation notes, evidence, and coverage rows exist, Task 4 release smoke is expected to remain incomplete.
diff --git a/docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md b/docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md
new file mode 100644
index 0000000..af59d25
--- /dev/null
+++ b/docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md
@@ -0,0 +1,58 @@
+# Zen Agent v0.11.1 Rollback Boundary
+
+> Date: 2026-07-07
+> Status: in-progress
+
+Rollback for v0.11.1 is operator-controlled, config-based, and non-destructive. It must not rewrite or delete service truth.
+
+## Preferred Rollback
+
+Apply rollback in this order:
+
+```text
+disable channeld listener/poll first
+keep service running if queued outbox delivery should continue
+disable service delivery ticker only if outbound delivery must stop
+remove channeld public URL before reverting to legacy service HTTP for the same adapter_id
+```
+
+Disable channeld listener/poll first to stop new ingress.
+
+Keep service running if queued outbox delivery should continue.
+
+Disable service delivery ticker only if outbound delivery must stop.
+
+Keep service HTTP callback disabled or not public when channeld is public for the same `adapter_id`.
+
+Reverting to legacy service HTTP is allowed only after channeld public URL is removed for that `adapter_id`.
+
+## Preserve Truth
+
+Preserve service SQLite truth: bindings, tasks, outbox, delivery attempts, ingress diagnostics, Feishu callback evidence, registry config evidence.
+
+Do not delete local channeld checkpoint unless operator explicitly accepts replay of fixture Email batch.
+
+Rollback does not rewrite task terminal truth or outbox state.
+
+## Non-Goals During Rollback
+
+- no channeld runtime truth
+- no channeld SQLite
+- no channeld LLM
+- no channeld delivery ticker
+- no production Email / no production IMAP / no production SMTP
+- no streaming egress
+- no worker lease
+- no pairing UX
+- no SubmitIngress facade / no submitingress facade
+- no new channel family production-ready
+- no cross-host TLS productization
+- single public callback URL
+- explicit shared-config validation
+- no automatic live peer discovery
+
+Rollback does not turn channeld into runtime truth, does not add channeld SQLite, does not add channeld LLM, and does not add a channeld delivery ticker. Rollback also does not widen the release into production Email, production IMAP, production SMTP, streaming egress, worker lease, pairing UX, SubmitIngress facade, a new channel family production-ready path, or cross-host TLS productization.
+
+## Redaction Boundary
+
+Rollback diagnostics and operator notes must not expose raw callback payload, raw email body, raw response, tenant access token, app secret, verification token, encrypt key, bearer token, secret, or credential content.
