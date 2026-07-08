STATUS: DONE

Commit(s)
- Pending controller commit.

Files changed
- `crates/zen-agent-app/src/app/boundaries/model.rs`
- `crates/zen-agent-app/src/app/composition.rs`
- `crates/zen-agent-app/src/app/runtime_builder.rs`
- `crates/zen-agent-app/src/app/services/channel.rs`
- `crates/zen-agent-app/src/app/services/model_assistant_completion.rs`
- `crates/zen-agent-app/src/channel/workflow/stream.rs`
- `crates/zen-agent-app/tests/channel_delivery_smoke.rs`
- `crates/zen-agent-app/tests/channel_stream_delivery_smoke.rs`

RED test
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke task_completion_hook_uses_stream_when_enabled_and_capable -- --list`
  - Failed before implementation because `RuntimeBuilder::with_channel_streaming_config_for_test` did not exist.

Implementation
- Added default-disabled `ChannelStreamSupervisorConfig::default`.
- Added `RuntimeOptions.channel_streaming` and `RuntimeBuilder::with_channel_streaming_config_for_test`.
- Added `ChannelService::run_channel_stream_supervisor_for_task`.
- Extended `ModelAssistantCompletionRuntimePort` with `channel_stream_supervisor_config`.
- Changed the model task-completion hook to run the stream supervisor first when channel streaming is enabled, then fall back to the existing atomic queue if the supervisor errors or does not handle the terminal state.
- Treated `stream_finalized`, `atomic_fallback`, `skipped_empty_final_text`, and `skipped_missing_thread_binding` as handled terminal outcomes.

GREEN verification
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke task_completion_hook_uses_stream_when_enabled_and_capable -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke task_completion_hook_uses_stream_when_enabled_and_capable -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_delivery_smoke task_completion_delivery_idempotency_covers_stream_sent -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-app --test channel_delivery_smoke task_completion_delivery_idempotency_covers_stream_sent -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -q`
  - Passed; 7 tests.
- `cargo test -p zen-agent-app --test channel_delivery_smoke task_completion_queues_channel_delivery_from_prompt_evidence -q`
  - Passed; confirms default-disabled channel streaming preserves existing atomic delivery behavior.
- `git diff --check`
  - Passed with exit code 0; only LF->CRLF working-copy warnings were emitted.

Debugging note
- The new hook test initially failed with `channel delivery target thread key must be redaction safe`.
- Root cause was a fixture thread key long enough to match the domain raw-secret heuristic.
- The fixture now uses short redaction-safe external message/thread keys.
