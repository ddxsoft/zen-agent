# Task 3 Report: Add Channeld Closed-Loop E2E Smoke

## Status

DONE_WITH_CONCERNS

## Requirement Summary

Added a new service integration test proving the explicit Feishu closed loop:

`Feishu HTTP -> zen-agent-channeld webhook router -> service ForwardFeishuCallback gRPC -> service-owned ingress/task/outbox -> service-owned delivery ticker -> SENT`

The ticker remains service-owned. No channeld dependency was added on service internals, app internals, sqlx, or LLM code.

## Implementation Details

### Files changed

- `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs`
- `bins/zen-agent-service/Cargo.toml`
- `Cargo.lock`

### New test surface

Created `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs` with:

- `GrpcForwarder`, implementing `zen_agent_channeld::feishu_webhook::FeishuCallbackForwarder`
- `feishu_channeld_path_closes_loop_under_explicit_config`
- local helper copies for:
  - `spawn_service_with_feishu_channel_delivery_ticker`
  - `spawn_service_with_resolved_config`
  - `wait_for_health`
  - `seed_default_skill_descriptors`
  - `feishu_delivery_config`

### Fixture alignment

The initial RED confirmed the new test target existed but could not compile because:

- `zen-agent-service` test target did not have access to `axum`, `http`, `tower`, or `zen-agent-channeld`
- the new test file was intentionally missing the local helper wiring

After wiring the test surface, I aligned the callback fixture to the existing service parser by:

- using a real text-event callback body with:
  - `header.token = "fixture-token"`
  - `event.message.create_time`
  - text payload JSON in `event.message.content`
- removing the temporary explicit `submit_channel_ingress` fallback before closing the task
- using a callback-compatible config in the test path by overriding only `verification_token_ref` to `credential://channel/feishu/verification-token`

That override is necessary because the service gRPC bridge currently seeds only that fixture secret ref in its test verifier, while outbound Feishu delivery still uses `credential.channel.feishu.app_secret`.

### Manifest change

Added minimal `dev-dependencies` to `bins/zen-agent-service/Cargo.toml`:

- `axum.workspace = true`
- `http.workspace = true`
- `tower.workspace = true`
- `zen-agent-channeld = { path = "../zen-agent-channeld" }`

This was required for the new integration test target to compile against the channeld router and request helpers.

## RED / GREEN Evidence

### RED

Ran exactly:

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
```

Observed:

- the test target listed `feishu_channeld_path_closes_loop_under_explicit_config`
- the focused run failed because the new test surface was incomplete:
  - unresolved `axum`
  - unresolved `http`
  - unresolved `tower`
  - unresolved `zen_agent_channeld`
  - missing local helpers like `spawn_service_with_feishu_channel_delivery_ticker`

This was the expected TDD RED: not zero tests, but missing wiring for the new E2E surface.

### GREEN

Ran exactly:

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
```

Observed:

- test list still contained the single E2E case
- focused test passed
- the channeld HTTP callback path closed through the service-owned ticker and reached delivery attempt state `SENT`

## Verification

Ran exactly:

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
cargo check -p zen-agent-service --all-targets
cargo check -p zen-agent-channeld --all-targets
```

Results:

- all four commands succeeded
- there are pre-existing warnings in `zen-agent-app` during test/check builds, but no new task-specific failures

## Commit

Created commit:

- `test: add channeld closed loop e2e smoke`

## Self-Review

- The final test proves the closed loop from channeld HTTP ingress through service delivery `SENT`.
- The fallback ingress path requested for RED stabilization was removed before completion.
- Helper logic stayed local to the new test file as required.
- The manifest delta was kept to the minimum needed for the new integration test target.

## Concerns

- `cargo check -p zen-agent-service --all-targets` still emits existing `zen-agent-app` warnings unrelated to this task.
- The test currently needs a local callback-only override for `verification_token_ref` because the service gRPC test bridge hardcodes the `credential://channel/feishu/verification-token` fixture secret, while the shared delivery helper uses the non-URI ref form.

Follow-up note: this scratch report was untracked in the follow-up commit.

---

## 2026-07-07 Review Fix Follow-Up

### Requested fixture change

Updated `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs` to:

- call `upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))` directly
- remove `feishu_callback_delivery_config` entirely
- keep the closed-loop path as `Feishu HTTP -> channeld router -> ForwardFeishuCallback -> service ingress -> task -> hook -> outbox -> service ticker -> SENT`

No `submit_channel_ingress` fallback was added.

### Verification commands run

```powershell
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
cargo check -p zen-agent-service --all-targets
cargo check -p zen-agent-channeld --all-targets
```

### Results

- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list`: passed, listed `feishu_channeld_path_closes_loop_under_explicit_config`
- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q`: failed
- `cargo check -p zen-agent-service --all-targets`: passed
- `cargo check -p zen-agent-channeld --all-targets`: passed

### Exact failing output

```text
running 1 test
feishu_channeld_path_closes_loop_under_explicit_config --- FAILED

failures:

---- feishu_channeld_path_closes_loop_under_explicit_config stdout ----

thread 'feishu_channeld_path_closes_loop_under_explicit_config' (27624) panicked at bins\zen-agent-service\tests\channeld_closed_loop_smoke.rs:91:5:
unexpected channeld webhook response: 503 Service Unavailable
```

### Root cause and blocker

This cannot be fixed by changing only the callback request body or headers:

- the test now stores `verification_token_ref: "credential.channel.feishu.verification_token"` in `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs:250`
- the gRPC bridge verifier is hardcoded to seed only `"credential://channel/feishu/verification-token"` in `bins/zen-agent-service/src/grpc.rs:1954-1959`
- the callback verifier resolves `request.config.verification_token_ref` before any `token_matches(...)` body check in `crates/zen-agent-adapters/src/channels/feishu_callback.rs:103-107`, with token comparison happening later at `:163` and `:188`

Because secret resolution fails first for the non-URI ref, request alignment alone cannot make this E2E path pass without changing service-side verifier wiring. Per review instructions, I did not reintroduce the override.

## Review follow-up: callback fixture alignment

Removed the callback-specific `verification_token_ref` override from the E2E test and restored `upsert_feishu_channel_config(feishu_delivery_config("feishu.default"))` as required by the brief.

To keep the existing delivery helper config compatible with the service-owned gRPC callback verifier, `bins/zen-agent-service/src/grpc.rs` now seeds the fixture verifier with both existing test credential-ref spellings:

- `credential://channel/feishu/verification-token`
- `credential.channel.feishu.verification_token`

Covering commands after the fix:

- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list`: passed, listed `feishu_channeld_path_closes_loop_under_explicit_config`
- `cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q`: passed, `1 passed; 0 failed`
- `cargo check -p zen-agent-service --all-targets`: passed with pre-existing `zen-agent-app` warnings
- `cargo check -p zen-agent-channeld --all-targets`: passed
