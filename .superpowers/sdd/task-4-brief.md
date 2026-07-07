### Task 4: Publish Operator Guide, Known Limitations, And Rollback Boundary

**Files:**
- Create: `docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md`
- Create: `docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md`
- Create: `docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md`

**Interfaces:**
- Consumes: design, milestones, M1-M4 evidence.
- Produces: operator-facing docs that satisfy Task 1 release smoke.

- [ ] **Step 1: Create operator guide**

Include these exact sections and facts:

```markdown
# Zen Agent v0.11.1 Channeld Operator Guide

> Date: 2026-07-07
> Status: in-progress

## Scope

V0.11.1 closes Channel Daemon And Transport Registry for a co-located channeld + service topology.

## Recommended Topology

Feishu callback or fixture Email transport -> zen-agent-channeld -> zen-agent-service gRPC -> ChannelService -> service-owned binding/task/outbox truth -> service-owned delivery ticker.

## Channeld Responsibilities

- Feishu webhook listener.
- Fixture Email poll supervision.
- Service gRPC bridge.
- Reconnect/backoff and graceful shutdown.
- Local loopback health.

## Service Responsibilities

- ForwardFeishuCallback verification/decryption/dedupe.
- SubmitChannelIngress truth.
- Binding, task, outbox, SQLite, LLM, and delivery ticker.
- Feishu outbound delivery and transport checks through ChannelTransportRegistry.

## Public Ingress Rule

The same adapter_id must expose a single public callback URL. Shared deployment config validation returns DUAL_INGRESS_WARNING when legacy service HTTP and channeld webhook are both public-enabled for the same adapter_id.

This is explicit shared-config validation, no automatic live peer discovery.

## Health And Evidence

Operators inspect channeld process health, service connection state, listener state, poll state, last success/error, checkpoint summary, registry resolution status, and dual_ingress_warning when shared config is visible. Health is local process scoped and redaction-safe.

## Redaction

Operator evidence must not expose raw callback payload, raw email body, raw response, tenant access token, app secret, verification token, encrypt key, bearer token, secret, or credential content.
```

Add links to design, milestones, M1-M5 plans, M1-M4 evidence, and this M5 evidence path.

- [ ] **Step 2: Create known limitations**

Required content:

- `no channeld runtime truth`
- `no channeld SQLite`
- `no channeld LLM`
- `no channeld delivery ticker`
- `no production Email`
- `no production IMAP`
- `no production SMTP`
- `no streaming egress`
- `no worker lease`
- `no pairing UX`
- `no SubmitIngress facade`; include lowercase `no submitingress facade` for smoke stability
- `no new channel family production-ready`
- `no cross-host TLS productization`
- `single public callback URL`
- `explicit shared-config validation`
- `no automatic live peer discovery`
- `legacy service HTTP` remains compatibility path
- `cargo test -q -j 1` is required release gate
- redaction list from Step 1

- [ ] **Step 3: Create rollback boundary**

Required content:

- Disable channeld listener/poll first to stop new ingress.
- Keep service running if queued outbox delivery should continue.
- Disable service delivery ticker only if outbound delivery must stop.
- Keep service HTTP callback disabled or not public when channeld is public for the same `adapter_id`.
- Preserve service SQLite truth: bindings, tasks, outbox, delivery attempts, ingress diagnostics, Feishu callback evidence, registry config evidence.
- Do not delete local channeld checkpoint unless operator explicitly accepts replay of fixture Email batch.
- Rollback does not rewrite task terminal truth or outbox state.
- Reverting to legacy service HTTP is allowed only after channeld public URL is removed for that `adapter_id`.
- Include non-goals and redaction list.

- [ ] **Step 4: Run release smoke**

```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Expected: still fails until release closure, validation notes, evidence, and coverage matrix rows exist.

- [ ] **Step 5: Commit**

```powershell
git add docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md
git commit -m "docs: add v0.11.1 channeld operator surfaces"
```

---

