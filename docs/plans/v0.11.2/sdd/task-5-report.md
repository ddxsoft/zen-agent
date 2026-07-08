STATUS: DONE

Commit(s)
- Pending controller commit.

Files changed
- `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs`
- `docs/plans/v0.11.2/2026-07-07-zen-agent-v0.11.2-m4-implementation-evidence.md`
- `docs/architecture/v0.11/v0.11.2/2026-07-07-zen-agent-v0.11.2-development-milestones.md`

Implementation
- Added `feishu_channeld_closed_loop_keeps_delivery_atomic_when_streaming_disabled`.
- The carry-forward test asserts service `channel_streaming.enabled` defaults false and that channeld closed loop still reaches an atomic queued/sent delivery path.
- Created M4 implementation evidence with acceptance gate summaries and scan classifications.
- Marked M4 completed in the v0.11.2 development milestones document.

Verification
- `cargo test -p zen-agent-domain --test channel_domain_smoke channel_delivery_source_supports_stream_terminal_reasons -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-domain --test channel_domain_smoke channel_delivery_source_supports_stream_terminal_reasons -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke -- --list`
  - Passed; listed 10 tests.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_draft_update_finalize_records_sent_attempt -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_finalize_success_does_not_queue_atomic_duplicate -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_edit_failure_latches_and_falls_back_to_outbox -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_disabled_or_unsupported_uses_atomic_outbox -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke interrupt_abandons_draft_without_partial_reply -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke empty_final_text_skips_channel_delivery_with_redaction_safe_reason -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_stream_delivery_smoke stream_handle_and_outcome_do_not_render_provider_secrets -q`
  - Passed.
- `cargo test -p zen-agent-app --test channel_delivery_smoke task_completion_delivery_idempotency_covers_stream_sent -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-app --test channel_delivery_smoke task_completion_delivery_idempotency_covers_stream_sent -q`
  - Passed.
- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_closed_loop_keeps_delivery_atomic_when_streaming_disabled -- --list`
  - Passed; listed 1 test.
- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_closed_loop_keeps_delivery_atomic_when_streaming_disabled -q`
  - Passed.
- Secret/raw scan completed with no unacceptable leak; matches were classified in the evidence doc.
- False-claim scan completed with no unacceptable positive claim; matches were classified in the evidence doc.
- `git diff --check`
  - Passed with exit code 0; only LF->CRLF working-copy warnings were emitted.

Known verification note
- Earlier during Task 4, `cargo fmt -p zen-agent-app` failed with Windows access-denied errors on several files. Task 5 did not rerun formatting; `git diff --check` passed.
