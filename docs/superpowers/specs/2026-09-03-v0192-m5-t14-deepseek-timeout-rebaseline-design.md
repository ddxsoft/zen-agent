# v0.19.2 M5-T14 DeepSeek Timeout Rebaseline Design

## Decision

T14 continues to qualify the exact route `deepseek-ai/DeepSeek-V4-Flash`. Increase only the semantic fold runtime timeout from `15000 ms` to `30000 ms`. Keep the formal canary at exactly 32 terminal attempts and retain the existing P50 `8000 ms` and P95 `12000 ms` qualification limits.

This is an explicit policy v3 rebaseline. It replaces the earlier decision to reject the route after its 15-second timeout, but it does not reuse or reinterpret any prior preflight or formal sample.

## Rationale

Two independent formal batches stopped after 21 and 10 successful attempts. The second failure was conclusively classified as `invalid_usage_timeout`: the semantic provider future crossed the 15-second coordinator deadline and was cancelled before a completion response and usage were available.

Reducing the sample count would weaken the stability claim and could merely truncate the run before the observed long-tail failure. Raising the runtime deadline addresses the measured boundary while preserving the 32-attempt evidence strength. Keeping P50 and P95 unchanged prevents the runtime allowance from becoming a latency-performance promotion.

With the existing nearest-rank calculation over 32 samples, P95 is the 31st ordered sample. At most one completed request may exceed `12000 ms` without failing P95; a second such request makes the batch fail. Every request must still finish before `30000 ms` because a timeout has no complete provider usage and remains an immediate fail-closed condition.

## Contract Changes

Change these source-controlled values together:

- `SemanticFoldPolicy::v0192_canary().timeout_ms`: `15000` to `30000`.
- Characterization policy fixture `timeout_ms`: `15000` to `30000`.
- Characterization assertions and route-qualification documentation: require `30000/8000/12000` for timeout/P50/P95.

Do not change:

- `required_terminal_attempts = 32`;
- P50 `8000 ms` or P95 `12000 ms`;
- one semantic attempt per invocation/candidate;
- per-attempt or total cost limits;
- complete and consistent provider usage requirements;
- fact retention, payload safety, leakage, rollback, source-binding, breaker, workspace allowlist, or release-default gates;
- the exact provider/model identity or its approved USD rates.

The profile's provider request timeout remains `120 s`, so the 30-second semantic coordinator timeout is the effective semantic boundary and does not race a narrower transport timeout.

## Execution Flow

1. Add a failing characterization assertion for `30000 ms` before changing production policy.
2. Update the runtime constant, fixture and qualification documentation, then run only the affected M5 core tests.
3. Commit the policy-v3 source before any paid observation; require a clean frozen HEAD.
4. Rebuild release binaries and run the negative qualification gate plus rollback gate.
5. Reconfirm the ignored profile binds primary, semantic route and rate manifest to `deepseek-ai/DeepSeek-V4-Flash` at USD `130000/280000` microdollars per million input/output tokens.
6. Run a new non-persisted 0/3 preflight with the exact production system contract and representative `runtime_history` input.
7. Only after 3/3 passes, start a new formal 0/32 batch. Do not reuse the earlier 21 or 10 successes.
8. Publish and commit sanitized evidence only if all 32 samples and the validator pass.

## Failure Handling

Any preflight schema, marker, summary-shape, usage, cost or `12000 ms` latency failure stops before the formal run. During the formal run, any timeout, provider failure, incomplete/inconsistent usage, safety rejection, cost breach or final validator failure invalidates the complete batch. There is no 33rd replacement attempt and no continuation after a failed ordinal.

The runner's existing `invalid_usage_<canonical reason>` diagnostic remains mandatory. A 30-second timeout must surface as `invalid_usage_timeout`; unknown/non-canonical states remain `invalid_usage_unknown`. Raw prompts, responses, credentials and provider error messages are never persisted.

## Verification

The implementation is accepted only when:

- the characterization test proves the exact `30000/8000/12000` policy tuple;
- semantic runtime, renderer, assembler and fault-safety focused tests pass;
- the negative canary script rejects stale 15-second policy and malformed evidence;
- rollback passes on the frozen source;
- release service and CLI binaries build successfully;
- preflight passes exactly 3/3;
- the formal runner reaches exactly 32/32 and the exact-source validator prints `PASS`;
- committed-evidence validation passes and release default remains disabled.

Full workspace regression remains deferred to the final M6 milestone task.
