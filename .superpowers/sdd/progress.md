# v0.12.0-M2 subagent-driven progress

Plan: docs/plans/v0.12.0/2026-07-07-zen-agent-v0.12.0-m2-cli-client-migration-implementation-plan.md
Branch: v0.12.0-m2-cli-client-migration (from master @ 07eddc0)

Task 1 (connect helper): complete (3cd2466..e7613d5, review clean)
Task 2 (shared snapshots): complete (07eddc0, snapshots + mapping.rs + client_mapping_smoke)
Task 3 (health/runtime RPC): complete (73cf33b, rg gate clean)
Task 4 (session RPC): complete (19df27b, rg gate: only watch_session_events_until connect remains)
Task 5 (events watch): complete (4d5b0c5, rg gate: no SessionControlClient::connect in CLI)
Task 6 (task RPC): complete (e9a4bf9)
Task 7 (approval RPC): complete

---

# v0.11.2-M4 subagent-driven progress

Plan: docs/plans/v0.11.2/2026-07-07-zen-agent-v0.11.2-m4-stream-supervisor-atomic-fallback-implementation-plan.md
Branch: v0.11.2-m4-stream-supervisor (from master @ 2438a98)

Task 1: complete (commits 1a8f366..328d7ea, review clean)
Task 2: complete (commits 295d00c..4bf8e89, worker implementation + local post-review fix clean)
Task 3: complete (commit 1e48582, local batch review clean)
Task 4: complete (commit e681756, local batch review clean)
Task 5: complete (commit 97e6b9c, M4 evidence and carry-forward gates clean)

# v0.23-m0 closure (2026-11-12)
Base: d55d30da, branch v0.23-m0. User authorized existing plan closure in order.
- [in progress] T3: scheduled scoped Once, readonly history dependency injection, default authority convergence; implementer t3_close.
- [pending] T3 independent review.
- [pending] T4: move count helper to test support, semantic constructor aliases, regression.
- [in progress] Acceptance investigation: stale presentation limit fixture; deadline/cancellation/diagnostic failures.
- [pending] Offline gates and final review.
- [blocked environment] Docker live: docker version reports Server=null and missing dockerDesktopLinuxEngine pipe; no live PASS claimed.
- [pending] m0-implementation-evidence and plan status synchronization (preserve existing user changes).

2026-11-12 steering: user prohibits subagents; both stopped. Root continues all work and review alone. Schedule RED reproduced (missing scoped projection), first GREEN passed. Readonly/default authority closure in validation.

2026-11-12 closure update: T3 schedule/read-only/default authority implemented; shared policy/process routing regression reproduced orphaned continuation and fixed. App lib: 276 passed, 2 Docker-live ignored, 0 failed. Adapter integration: 54 passed. T4 implementation complete; count target verification in progress. User requires no redundant/excessive tests: broad pending integration queue stopped; only new memory case and directly changed count target retained. No new M0 hard-exit or Docker-live PASS claim.

Final focused checks: default memory runtime 1 passed; T4 count parser 4 passed. Broad pending tests remain unexecuted by user direction; M0 hard exit remains pending.
