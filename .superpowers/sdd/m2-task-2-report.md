# v0.11.2 M2 Task 2 Report

## Implemented

- Added `delivery_target` to `ChannelPromptEvidenceSnapshot`.
- Built `delivery_target` from structured `adapter_id`, `channel_kind`, and `external_thread_id` with domain helpers.
- Made channel evidence snapshot construction fallible and propagated errors through submit evidence recording.
- Preserved target in `ChannelPromptEvidenceRecordedPayload`.
- Hydrated target from runtime events into task diagnostics.
- Rendered target inside the existing `CHANNEL SOURCE EVIDENCE` block.
- Added prompt smoke coverage for single-block render, redaction boundaries, and ingress capture.

## TDD Evidence

- RED:
  - `cargo test -p zen-agent-app --test submit_prompt_smoke channel_prompt_evidence_ -- --list`
  - Failed first because app code did not yet construct/render `delivery_target`; compilation also surfaced required payload initializers after Task 1.
- GREEN:
  - `cargo test -p zen-agent-app --test submit_prompt_smoke channel_prompt_evidence_ -- --list`: listed 2 tests.
  - `cargo test -p zen-agent-app --test submit_prompt_smoke channel_prompt_evidence_block_renders_source_without_changing_plain_prompts -q`: 1 passed.
  - `cargo test -p zen-agent-app --test submit_prompt_smoke channel_prompt_evidence_capture_builds_delivery_target -q`: 1 passed.

## Files Changed

- `crates/zen-agent-app/src/app/boundaries/model.rs`
- `crates/zen-agent-app/src/app/composition.rs`
- `crates/zen-agent-app/src/channel/snapshot.rs`
- `crates/zen-agent-app/src/session/workflow/prompt_execution.rs`
- `crates/zen-agent-app/src/session/workflow/prompt_sections.rs`
- `crates/zen-agent-app/src/task/diagnostics.rs`
- `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

## Self-Review

- `delivery_target` is rendered inside the existing prompt block.
- Routing behavior is not changed in this task.
- Test output still shows existing unrelated `zen-agent-app` warnings.
