# v0.19.2 M5-T14 DeepSeek Timeout Policy-v6 Design

## Decision

Adopt qualification policy v6 for
`openai-compatible / deepseek-ai/DeepSeek-V4-Flash` with two bounded changes:

1. Increase the semantic runtime timeout from `30000 ms` to `45000 ms`.
2. Preserve a sanitized `summary.json.blocked` diagnostic when the formal runner
   fails before all 32 terminals have been collected.

Formal P95 remains `18000 ms`. Policy v6 does not relax any usage, cost,
retention, safety, range, source-binding, canonical-byte or release-default gate.

The policy-v5 batch bound to source
`9fc0fc1260bb515f863c9e6da94609139aa04baf` remains invalid. It produced 17
successful terminals before terminal 18 exceeded the 30-second semantic timeout;
the timeout fallback had no usage, so the runner stopped with
`invalid_usage_timeout`. No prior sample is reusable.

## Options Considered

1. **Increase timeout to 45000 ms and add bounded diagnostics — selected.** A
   single long-tail request may finish with complete usage while the unchanged
   18-second nearest-rank P95 still rejects a slow distribution. The diagnostic
   change closes the observed mid-loop evidence gap without weakening gates.
2. **Keep 30000 ms and retry a timeout.** Rejected because the timed-out request
   has unknown usage and cost; dispatching another request would hide an
   unaccounted Provider attempt and violate the one-attempt contract.
3. **Change Provider/model.** This preserves the 30-second deadline but reopens
   route, response-shape, usage and cost qualification. It is not selected while
   the operator explicitly continues the DeepSeek route.

## Runtime Boundary

`SemanticFoldPolicy::v0192_canary().timeout_ms` and the frozen policy fixture both
become exactly `45000`. The coordinator continues to use Tokio's single bounded
timeout around one semantic render attempt. There is no application retry,
Provider retry, fallback route, second attempt or change to the breaker threshold.

The formal latency tuple is exactly:

```text
runtime timeout = 45000 ms
formal P50 maximum = 8000 ms
formal P95 maximum = 18000 ms
preflight per-request maximum = 12000 ms
formal terminal count = 32
```

An individual observation may exceed 18 seconds without independently failing;
the exact nearest-rank P95 over all 32 observations remains authoritative. Any
request that exceeds 45 seconds still falls back with `timeout`, has no usage and
invalidates the complete batch under the existing usage requirement.

## Diagnostic Component

Create `scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1` as a small,
dot-sourced helper with one public function:

```powershell
Write-V0192M5BlockedDiagnostic(
  [string]$Path,
  [string]$SourceSha,
  [string]$FailureReason,
  [uint32]$RequiredTerminalAttempts,
  [uint32]$CompletedTerminalAttempts,
  [uint32]$FailedOrdinal
)
```

The function writes UTF-8 without BOM and LF-only JSON with exactly these fields:

```json
{
  "schema_revision": 1,
  "status": "BLOCKED",
  "canary_source_sha": "0123456789abcdef0123456789abcdef01234567",
  "failure_reason": "invalid_usage_timeout",
  "required_terminal_attempts": 32,
  "completed_terminal_attempts": 17,
  "failed_ordinal": 18,
  "partial_events_persisted": false
}
```

The helper rejects malformed SHA values, unsafe reason strings, any required count
other than 32, completed counts greater than or equal to required, and a failed ordinal
other than `completed + 1`. It never accepts records, prompts, summaries,
credentials, headers, Provider bodies or arbitrary exception text.

The runner tracks only the completed count and current ordinal. Its catch boundary
maps exceptions matching
`^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$` to the captured canonical
reason; every other exception becomes `internal_failure`. If a complete-pair
validation failure already created `summary.json.blocked`, the catch boundary does
not overwrite it. Otherwise a mid-loop failure writes the bounded diagnostic and
rethrows the original failure. The existing `finally` cleanup still removes the
temporary service, database and logs.

No partial events file is retained. This deliberately preserves the minimum facts
needed to diagnose progress while eliminating content-leak and incomplete-evidence
risks.

## Source And Byte Binding

The new helper is a qualification input. Add it to:

- `.gitattributes` with `text eol=lf`;
- the runner candidate digest path list;
- the validator candidate digest path list;
- the negative test's candidate digest and Git-attribute contract.

Any helper, timeout, runner, validator or policy change therefore changes the
candidate digest and requires a new source-bound batch. Policy-v5 observations and
its console-only failure cannot qualify policy v6.

## Test-first Verification

Before implementation:

- change Rust and PowerShell expectations to `45000/8000/18000` and observe RED
  against the current 30-second policy;
- extend the negative test to require the new helper path in the candidate digest
  and `eol=lf`, observing RED while the helper is absent;
- add an offline helper test that writes the exact bounded diagnostic, verifies
  LF/no-BOM/exact fields, and rejects a reason containing `Bearer` or punctuation;
- add a runner integration-source assertion requiring the sanitized catch mapping,
  no-overwrite guard and helper call, observing RED before runner integration.

Then make the minimum domain, fixture, helper, runner, validator and attribute
changes. Run only the characterization, semantic timeout/runtime, negative,
rollback and runner diagnostic tests before source freeze. Full package/workspace
regression and Clippy remain deferred to M6.

## Live Execution And Failure Handling

After all no-cost gates pass, commit a clean policy-v6 source. A new paid batch is
not implied by this design approval: obtain explicit Provider-cost authorization
for one new 0/3 and conditional 0/32 after the source SHA is known.

The paid sequence remains:

1. exactly three sequential preflight requests, each `<=12000 ms`;
2. exactly 32 formal terminals only if all three preflights pass;
3. no resume, replacement, trimming, append, combination or automatic retry;
4. evidence publication only after exact-source validation succeeds;
5. committed-byte and clean-checkout validation before T15;
6. exact focused T15 closure before any M5 PASS statement.

If policy v6 fails, publish no evidence and do not run T15. Preserve only the
sanitized blocked diagnostic defined above, record the actual result and require a
new route/SLO decision.

## Completion Boundary

A passing T14 plus focused T15 may mark only the M5 development milestone PASS:

```text
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

Only M6 may run full serialized workspace recertification and make a release
decision.
