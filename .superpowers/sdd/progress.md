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
