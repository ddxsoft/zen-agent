# v0.11.2 M2 Task 3 Report

## Implemented

- Added `delivery_target` to `ChannelPromptEvidenceSnapshot` proto.
- Mapped app snapshot `delivery_target` through service gRPC.
- Added CLI client field and rendered it in task diagnostics channel source output.
- Added TUI client field and included it in channel evidence summary rendering.
- Added proto/CLI/TUI coverage for the new field.

## TDD Evidence

- RED:
  - `cargo test -p zen-agent-proto --test proto_smoke channel_prompt_evidence_snapshot_carries_delivery_target -- --list`
  - Failed with missing `delivery_target` field on generated proto struct.
- GREEN:
  - `cargo test -p zen-agent-proto --test proto_smoke channel_prompt_evidence_snapshot_carries_delivery_target -- --list`: listed 1 test.
  - `cargo test -p zen-agent-proto --test proto_smoke channel_prompt_evidence_snapshot_carries_delivery_target -q`: 1 passed.
  - `cargo test -p zen-agent-tui --test tui_smoke tui_renders_channel_source_evidence_in_task_diagnostics -q`: 1 passed.
  - `cargo test -p zen-agent-cli --test cli_smoke cli_task_diagnostics_renders_channel_source_evidence -q`: 1 passed.
  - `cargo test -p zen-agent-service --test grpc_smoke channel -- --list`: listed 14 channel-related service tests.

## Files Changed

- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- `crates/zen-agent-proto/tests/proto_smoke.rs`
- `bins/zen-agent-service/src/grpc.rs`
- `bins/zen-agent-cli/src/client.rs`
- `bins/zen-agent-cli/src/lib.rs`
- `bins/zen-agent-cli/tests/cli_smoke.rs`
- `bins/zen-agent-tui/src/client.rs`
- `bins/zen-agent-tui/src/ui.rs`
- `bins/zen-agent-tui/tests/tui_smoke.rs`

## Self-Review

- Field is additive and uses proto field number 14.
- CLI/TUI only render the field read-only.
- Test output still shows existing unrelated `zen-agent-app` warnings.
