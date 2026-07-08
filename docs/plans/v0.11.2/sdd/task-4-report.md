STATUS: DONE

Commit(s)
- Pending controller commit.

Files changed
- `crates/zen-agent-app/src/channel/workflow/stream.rs`
- `crates/zen-agent-app/tests/channel_stream_delivery_smoke.rs`

RED test results
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke interrupt_abandons_draft_without_partial_reply -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke interrupt_abandons_draft_without_partial_reply -q`
  - Failed before implementation: expected `stream_abandoned`, got `stream_finalized`.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke empty_final_text_skips_channel_delivery_with_redaction_safe_reason -q`
  - Failed before implementation: expected `skipped_empty_final_text`, got `stream_finalized`.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_handle_and_outcome_do_not_render_provider_secrets -q`
  - Passed before implementation; existing `DraftHandle` redaction already hid raw provider ids.

Implementation
- Added empty final text skip before capability and fallback routing.
- Added interrupt/cancel detection from:
  - `RuntimeEventKind::SessionInterrupted`
  - `RuntimeEventKind::TaskStateChanged` for matching task with `CANCELED` or `FAILED`
- Added abandon path after draft creation and before update/finalize:
  - calls `ChannelStreamDeliveryPort::abandon_draft`
  - returns `stream_abandoned`
  - does not queue fallback delivery
- Extended stream test fixture to inject raw provider draft ids for redaction assertions.

GREEN verification
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke interrupt_abandons_draft_without_partial_reply -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke empty_final_text_skips_channel_delivery_with_redaction_safe_reason -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_handle_and_outcome_do_not_render_provider_secrets -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -q`
  - Passed; 10 tests.
- `git diff --check`
  - Passed with exit code 0; only LF->CRLF working-copy warnings were emitted.

Formatting note
- `cargo fmt -p zen-agent-app` failed with Windows access-denied errors on several files.
- No formatting changes were produced by that command.
- The touched diff was manually reviewed for obvious formatting issues, and `git diff --check` passed.
