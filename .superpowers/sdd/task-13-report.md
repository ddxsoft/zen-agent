# Task 13 Report: CLI Client Thin Re-export And Dependency Cleanup

**Branch:** `v0.12.0-m2-cli-client-migration`
**Base:** `59eb523`

## Files Changed

### Modified
- `bins/zen-agent-cli/src/client.rs` — deleted all dead code (proto imports, map_* helpers); final thin re-export only (17 lines, alphabetical)
- `bins/zen-agent-cli/Cargo.toml` — removed `tonic` from `[dependencies]`; moved `zen-agent-proto` to `[dev-dependencies]`

### Created
- `docs/plans/v0.12.0/2026-07-07-zen-agent-v0.12.0-m2-implementation-evidence.md` — M2 acceptance gate evidence

## Test Results

| Suite | Result |
|-------|--------|
| `cargo check -p zen-agent-cli --all-targets` | **PASS** |
| `cargo test -p zen-agent-cli --test cli_smoke -- --list` | **112 tests** listed |
| `cargo test -p zen-agent-cli -q` | **129 passed**, 0 failed |
| `cargo test -p zen-agent-cli --test cli_config_smoke -q` | **3 passed**, 0 failed |
| `cargo test -p zen-agent-client -q` | **35 passed**, 0 failed |

## rg Gate Results

```
rg "zen_agent_proto|tonic::" bins/zen-agent-cli/src                              → no hits
rg "tonic::transport|Channel::builder|ControlClient::connect" bins/zen-agent-cli/src → no hits
rg "^pub struct (TaskSnapshot|...)" crates/zen-agent-client/src bins/zen-agent-cli/src/client.rs → 7 hits, all in snapshots.rs only
```

## cargo tree Gate

```
cargo tree -p zen-agent-client -e normal → no zen-agent-app / zen-agent-service
```

## Notes

- `zen-agent-proto` retained as CLI **dev-dependency** for `tests/cli_smoke.rs` proto fixture construction; not used in `src/`.
- `client.rs` line count: 17 (< 30 target).
- M2 milestone complete; evidence doc at `docs/plans/v0.12.0/2026-07-07-zen-agent-v0.12.0-m2-implementation-evidence.md`.
