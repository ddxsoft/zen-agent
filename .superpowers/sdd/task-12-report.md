# Task 12 Report: Autonomy, Stewardship, Memory, Compatibility Migration

**Branch:** `v0.12.0-m2-cli-client-migration`
**Commit:** `06cf498`
**Base:** `5b1928d`

## Files Changed

### Created
- `crates/zen-agent-client/src/autonomy.rs` — 7 RPC functions (autonomy level, delegation scopes, decide, audit events)
- `crates/zen-agent-client/src/stewardship.rs` — 28 RPC functions (goals, follow-ups, watch triggers, schedule intents, scheduled automation runs)
- `crates/zen-agent-client/src/memory.rs` — 7 RPC functions (goal memory links via StewardshipControlClient, memory evidence/recall/importance/quality via MemoryEvidenceControlClient)
- `crates/zen-agent-client/src/compatibility.rs` — 1 RPC function (`list_compatibility`)

### Modified
- `crates/zen-agent-client/src/lib.rs` — added `autonomy` / `stewardship` / `memory` / `compatibility` modules and root re-exports
- `bins/zen-agent-cli/src/client.rs` — re-exports from zen-agent-client; removed migrated RPC bodies and duplicate map_* helpers; cleaned migrated proto imports
- `crates/zen-agent-client/tests/client_mapping_smoke.rs` — added `autonomy_stewardship_memory_compatibility_reexports` smoke test

## Test Results

| Suite | Result |
|-------|--------|
| `cargo test -p zen-agent-client --test client_mapping_smoke -q` | **15 passed**, 0 failed |
| `cargo test -p zen-agent-cli -q` | **129 passed**, 0 failed (112 + 7 + 7 + 3) |

## rg Gate Results

```
rg "AutonomyControlClient::connect" bins/zen-agent-cli/src           → no hits
rg "StewardshipControlClient::connect" bins/zen-agent-cli/src        → no hits
rg "MemoryEvidenceControlClient::connect" bins/zen-agent-cli/src     → no hits
rg "CompatibilityControlClient::connect" bins/zen-agent-cli/src      → no hits
```

## Notes

- RPC pattern: `connect_channel` + `*ControlClient::new` + `map_err(map_status)`; missing proto fields → `ClientError::RpcFailed { code: "MISSING_FIELD", ... }`
- `list_goal_memory_links` lives in `memory.rs` (uses `StewardshipControlClient`) per brief domain grouping
- `draft_resume_follow_up` keeps local `map_draft_follow_up_resume_snapshot` helper (same pattern as `task.rs`)
- Smoke test uses `fn(String, String, usize)` for `list_goal_memory_links` (actual arity; brief snippet omitted `limit`)
- Remaining dead map_* helpers in CLI `client.rs` left for Task 13 thin re-export cleanup
