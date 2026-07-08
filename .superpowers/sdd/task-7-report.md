# Task 7 Report: Approval Domain Migration

Status: DONE

Commit:
- `TBD` `refactor(client): migrate approval RPC to zen-agent-client`

Summary:
- Created `crates/zen-agent-client/src/approval.rs` with 3 approval RPC functions migrated from `bins/zen-agent-cli/src/client.rs`.
- Each RPC uses `connect_channel` + `ApprovalControlClient::new` + `map_status`; `respond_approval` keeps inline `ApprovalResponseSnapshot` construction.
- `list_remembered_approvals` uses shared `map_remembered_approval_snapshot` from `mapping.rs`.
- Updated `crates/zen-agent-client/src/lib.rs` with `pub mod approval` and `pub use approval::*`.
- Removed migrated RPC bodies from CLI `client.rs`; added `pub use zen_agent_client::approval::*;`.
- Removed CLI duplicate `map_remembered_approval_snapshot` and approval-specific unused proto imports.
- Added `map_remembered_approval_snapshot_maps_proto_decision` unit test in `mapping.rs` and smoke re-export tests in `client_mapping_smoke.rs`.

Verification (Step 1, 3–4):
- `cargo test -p zen-agent-cli --test cli_smoke approval -q` — PASS: 8 passed
- `cargo test -p zen-agent-cli -q` — PASS: 129 total
- `cargo test -p zen-agent-client -q` — PASS: 27 total
- `rg -n "ApprovalControlClient::connect" bins/zen-agent-cli/src` — PASS: no matches

Files changed:
- Created `crates/zen-agent-client/src/approval.rs`
- Modified `crates/zen-agent-client/src/lib.rs`
- Modified `crates/zen-agent-client/src/mapping.rs`
- Modified `crates/zen-agent-client/tests/client_mapping_smoke.rs`
- Modified `bins/zen-agent-cli/src/client.rs`

Migrated functions:
1. `respond_approval`
2. `list_remembered_approvals`
3. `revoke_remembered_approval`
