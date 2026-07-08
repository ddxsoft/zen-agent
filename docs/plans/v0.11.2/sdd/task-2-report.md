STATUS: DONE

Commit(s)
- `010429d feat: add channel stream supervisor state machine`

Files changed
- `crates/zen-agent-app/src/app/boundaries/channel.rs`
- `crates/zen-agent-app/src/app/composition.rs`
- `crates/zen-agent-app/src/app/services/channel.rs`
- `crates/zen-agent-app/src/channel/mod.rs`
- `crates/zen-agent-app/src/channel/service.rs`
- `crates/zen-agent-app/src/channel/workflow/stream.rs`
- `crates/zen-agent-app/src/lib.rs`
- `crates/zen-agent-app/tests/channel_stream_delivery_smoke.rs`

RED test commands and observed failures
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Failed to compile.
  - Missing root exports: `ChannelStreamSupervisorConfig`, `ChannelStreamSupervisorInput`.
  - Missing `ChannelAppService` methods: `run_channel_stream_supervisor`, `queue_channel_task_completion_delivery`.
  - Test payload mismatch: `AssistantDeltaPayload` uses `delta_index` and `is_final_delta`, not `sequence_index` / `is_final`.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_draft_update_finalize_records_sent_attempt -q`
  - Failed with the same compile errors before implementation.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_disabled_or_unsupported_uses_atomic_outbox -q`
  - First post-implementation run failed at runtime with: `channel delivery source reason code must be redaction safe`.
  - Root cause: unsupported stream fallback was passing the long registry reason code directly into `ChannelDeliverySource::stream_fallback_reply(...)`.

GREEN verification commands and results
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Passed; listed 4 tests:
    - `stream_disabled_or_unsupported_uses_atomic_outbox`
    - `stream_draft_update_finalize_records_sent_attempt`
    - `stream_edit_failure_latches_and_falls_back_to_outbox`
    - `stream_finalize_success_does_not_queue_atomic_duplicate`
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_draft_update_finalize_records_sent_attempt -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_finalize_success_does_not_queue_atomic_duplicate -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_edit_failure_latches_and_falls_back_to_outbox -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_disabled_or_unsupported_uses_atomic_outbox -q`
  - Passed after fallback reason-code normalization.

`git diff --check` result
- Passed with exit code 0.
- Git emitted LF->CRLF working-copy warnings on several Rust files, but no whitespace or patch-shape errors were reported.

Self-review notes
- Supervisor only covers Task 2 scope:
  - success path: send/update/finalize then record terminal `SENT`
  - fallback path: disabled, unsupported, missing transport, draft failure, edit failure, finalize failure
- Finalize success uses Task 1 finalized helper, so later atomic queue attempts resolve to the existing task-delivery link instead of creating a duplicate queued attempt.
- Routing uses `thread_binding_id` from structured evidence; the tests keep an intentionally wrong `delivery_target` to verify prompt parsing is not used.
- No task completion hook wiring, interrupt/cancel/empty/redaction handling, channeld integration, or worker lease changes were added.

Concerns, if any
- Existing workspace warnings remain in `zen-agent-app` outside Task 2 scope (unused imports / dead code warnings already present on these test runs).
