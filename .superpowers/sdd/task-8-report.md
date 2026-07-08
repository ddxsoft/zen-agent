# Task 8 Report: Channel Domain Migration

Status: DONE

Commit:
- `refactor(client): migrate channel RPC to zen-agent-client`

Summary:
- Created `crates/zen-agent-client/src/channel.rs` with 19 channel RPC functions migrated from `bins/zen-agent-cli/src/client.rs`.
- Each RPC uses `connect_channel` + `ChannelControlClient::new` + `map_status`; shared mappers from `mapping.rs` for 10 snapshot types.
- Inline snapshots: `ChannelTestResultSnapshot`, `ChannelIngressSubmitSnapshot`, `ChannelBindingResetSnapshot`, `FeishuCheckSnapshot`.
- `fetch_channel_delivery_worker_status` and `run_feishu_transport_check` convert missing fields to `ClientError::RpcFailed { code: "MISSING_FIELD", ... }`.
- Updated `crates/zen-agent-client/src/lib.rs` with `pub mod channel` and `pub use channel::*`.
- Removed migrated RPC bodies and duplicate `map_channel_*` helpers from CLI `client.rs`; added `pub use zen_agent_client::channel::*;`.
- Fixed `fetch_channel_delivery_worker_status` wrapper in `lib.rs` for `ClientError` → `anyhow` conversion.
- Added channel re-export smoke test in `client_mapping_smoke.rs`.

Verification:
- `cargo test -p zen-agent-cli --test cli_smoke channel -q` — PASS: 7 passed
- `cargo test -p zen-agent-cli -q` — PASS: 129 total
- `cargo test -p zen-agent-client -q` — PASS: 28 total
- `rg "ChannelControlClient::connect" bins/zen-agent-cli/src` — PASS: no matches

Files changed:
- Created `crates/zen-agent-client/src/channel.rs`
- Modified `crates/zen-agent-client/src/lib.rs`
- Modified `crates/zen-agent-client/tests/client_mapping_smoke.rs`
- Modified `bins/zen-agent-cli/src/client.rs`
- Modified `bins/zen-agent-cli/src/lib.rs`

Migrated functions (19):
1. `list_channels`
2. `set_channel_enabled`
3. `test_channel`
4. `test_channel_transport`
5. `poll_channel_transport`
6. `submit_channel_ingress`
7. `list_channel_bindings`
8. `approve_channel_binding`
9. `reject_channel_binding`
10. `reset_channel_binding`
11. `rebind_channel_thread`
12. `list_channel_binding_decisions`
13. `list_channel_ingress_diagnostics`
14. `list_channel_thread_bindings`
15. `list_channel_delivery_attempts`
16. `fetch_channel_delivery_worker_status`
17. `tick_channel_delivery`
18. `tick_channel_transport_delivery`
19. `run_feishu_transport_check`
