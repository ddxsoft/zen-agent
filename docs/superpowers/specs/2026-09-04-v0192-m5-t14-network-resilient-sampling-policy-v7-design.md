# v0.19.2 M5-T14 Network-resilient Sampling Policy-v7 Design

## Status and decision

**Status:** Approved design; implementation and any Provider calls remain out of
scope until a separate implementation plan, source freeze, no-cost gates and
explicit Provider-cost authorization are complete.

The policy-v6 batch on source `badd714ee494e6fbcab2c26a8d7c6db3672fa41a`
passed its fresh 0/3 preflight and stopped at formal dispatch 16 after 15 valid
records with `invalid_usage_timeout`. This is treated as a network/provider
availability observation, not evidence that a 15-record sample qualifies or
that the quality gates should be relaxed.

Policy v7 replaces the v6 all-or-nothing **32 dispatched terminal attempts**
rule with an explicitly bounded **32 valid qualification records** rule. It
does not change the model, policy identity, semantic timeout (`45000 ms`),
preflight threshold (`12000 ms`), P50/P95 thresholds (`8000/18000 ms`),
per-record quality/safety checks, release default, or source binding.

## Fixed policy tuple

```text
required_valid_terminal_attempts = 32
maximum_dispatched_attempts = 48
maximum_recoverable_failures = 16
semantic_timeout_ms = 45000
preflight_attempts = 3
preflight_max_latency_ms = 12000
maximum_p50_latency_ms = 8000
maximum_p95_latency_ms = 18000
maximum_estimated_cost_micros_per_dispatched_attempt = 5000
maximum_billing_exposure_micros = 240000
maximum_valid_evidence_cost_micros = 160000
```

`maximum_billing_exposure_micros` is a conservative authorization cap, computed
as `48 * 5000`; it applies even when a failed dispatched request has no usable
Provider usage and therefore cannot contribute an exact cost. The normal
`total_cost_micros` in publishable evidence remains the checked sum of its 32
valid records and must not exceed `160000`.

The runner dispatches sequentially. It stops on the first point at which 32
valid records have been collected, or after dispatch 48. It never changes the
source SHA, model, route, profile, fee manifest, public cases, policy digest or
thresholds mid-batch. A source or qualification-input change invalidates the
whole policy-v7 batch; records cannot be carried into another frozen source or
policy decision.

## Classification and control flow

A **valid qualification record** is an observation that passes every existing
record-level gate: exactly one terminal semantic observation, accepted output,
complete checked input/output/total usage, valid cost, exact route/policy/source
binding, no raw/secret leakage, stable frontier/range, and retention checks. It
is serialized into the canonical `events.jsonl` file and is the only type used
for latency and quality statistics.

The following narrowly bounded failures are **recoverable** and consume one of
the 16 replacement slots:

- a canonical provider transport/transient failure with a runner reason in the
  `provider_call_<bounded-code>` family;
- `invalid_usage_timeout`;
- `invalid_usage_unknown`, only when the terminal is a fallback and its canonical
  fallback reason is unknown or omitted; and
- an explicitly classified provider 408, 429 or 5xx response, once exposed as a
  bounded runner code by the implementation.

All other failures are **non-recoverable** and terminate the batch immediately.
This includes source/profile/policy/digest mismatch, credential/configuration
error, rollback failure, unsafe output, rejected schema/marker/retention/range
evidence, invalid or inconsistent known usage, cost overflow/excess, unexpected
terminal state, observer/projection failure, output-path violation and any
unclassified error. Thus retryability is never inferred from arbitrary exception
text and cannot turn a safety or correctness regression into an availability
retry.

The runner must create a fresh isolated session for every dispatch. There is no
second attempt inside one session or one semantic invocation: the existing
one-attempt runtime invariant remains unchanged. “Retry” means a subsequent,
independent canary session that attempts to fill the same fixed valid-record
quota.

## Sanitized artifacts

The normal publishable pair remains exactly two canonical-LF/no-BOM artifacts:

- `events.jsonl` contains exactly 32 valid qualification records, in successful
  collection order, and no failed-dispatch event.
- `summary.json` binds the 32 valid records and includes the fixed policy tuple,
  `dispatched_attempt_count`, `valid_terminal_attempt_count`,
  `recoverable_failure_count`, `remaining_replacement_budget`, a fixed-key
  `recoverable_failure_reason_counts` object, `maximum_billing_exposure_micros`,
  and `valid_evidence_cost_micros`.

The reason-count object has only the implementation's enumerated recoverable
codes and non-negative decimal counts. It contains neither dynamic exception
strings nor request/response text. Its counts must sum exactly to
`recoverable_failure_count`; `dispatched_attempt_count` must equal valid records
plus recoverable failures. PASS counters must satisfy the `32/48/16` bounds;
a BLOCKED `retry_budget_exhausted` diagnostic may record the observed 17th
recoverable failure so the terminating dispatch is not hidden.

If a non-recoverable failure occurs or dispatch 48 finishes with fewer than 32
valid records, the runner publishes no normal summary or events. It writes only
one ignored, canonical-LF/no-BOM `.blocked` JSON document containing the frozen
source SHA, terminal status `BLOCKED`, bounded final reason, dispatch count,
valid-record count, recoverable-failure count, fixed reason counts, and
`partial_events_persisted=false`. It must never preserve partial valid records,
provider body, prompt, model output, credential, headers, runtime events or
arbitrary exception text.

## Validator and cost rules

The validator must reject both v6-shaped artifacts and ambiguous mixed shapes.
For a v7 PASS pair, it must prove all of the following:

1. policy/candidate/rollback/source/profile/rate digests match the frozen v7
   source;
2. exactly 32 event lines meet every existing per-record invariant;
3. only those 32 records are used for P50, P95, retention and `total_cost`;
4. dispatched, valid, recoverable and remaining-budget counters reconcile as
   `dispatched = valid + recoverable`, `valid = 32`,
   `recoverable <= 16`, `dispatched <= 48`, and
   `remaining = 16 - recoverable`;
5. the fixed reason histogram is exact, bounded and sums to recoverable failures;
6. each valid-record cost is at most `5000`, valid evidence cost is at most
   `160000`, and declared maximum billing exposure is exactly `240000`; and
7. the normal existing leakage, canonical-byte, exact-source, clean-checkout and
   release-default-false rules continue to pass.

The validator does not attempt to reconstruct charges for failed requests with
missing usage. The fixed 48-dispatch exposure cap is the authorization boundary
for that uncertainty.

## Required implementation and verification

Implementation must be test-first and alter only the qualification policy,
runner, validator, negative scripts, diagnostics helper, fixture hashes and
related documentation. It must not change production semantic retry behavior.

Required RED/GREEN coverage includes:

- one recoverable timeout followed by 32 valid records yields PASS with 33
  dispatches, correct histogram, and latency/cost statistics from only 32 valid
  events;
- 16 recoverable failures plus 32 valid records yields PASS at dispatch 48;
- 17 recoverable failures yields `retry_budget_exhausted`, no normal evidence,
  and only the fixed blocked diagnostic;
- a non-recoverable unsafe/schema/known-usage/configuration failure stops at its
  first dispatch and cannot consume a replacement slot;
- counter/histogram tampering, v6-shaped summary, partial-events publication,
  over-budget billing exposure, CR/BOM bytes, and raw/secret text are rejected;
- each dispatch still performs exactly one semantic attempt, and full/package/
  workspace/Clippy/serialized regression gates remain deferred to M6.

After no-cost gates pass on a newly committed v7 source, a single explicit
Provider-cost authorization covers one fresh 0/3 preflight and one policy-v7
batch of at most 48 sequential dispatches. No automatic second policy-v7 batch,
new model, new source, or threshold movement is authorized by that approval.

## Non-goals

This policy does not claim stable network quality from successful replacement
sampling, permit an unbounded retry loop, estimate missing usage, make semantic
fold release-default-on, alter production retry policy, or grant release
readiness. T15 remains conditional on a publishable v7 evidence pair.
