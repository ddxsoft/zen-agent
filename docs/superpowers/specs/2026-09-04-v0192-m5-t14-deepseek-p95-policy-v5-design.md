# v0.19.2 M5-T14 DeepSeek P95 Policy-v5 Design

## Decision

Adopt qualification policy v5 for `openai-compatible / deepseek-ai/DeepSeek-V4-Flash`.

Policy v5 changes exactly one formal-canary value:

- `maximum_p95_latency_ms`: `15000` -> `18000`

The following values and gates remain unchanged:

- semantic runtime timeout: `30000 ms`;
- formal P50 maximum: `8000 ms`;
- formal terminal sample count: exactly `32`;
- preflight count: exactly `3`;
- preflight per-request latency maximum: `12000 ms`;
- per-attempt and total cost limits: `5000` and `160000` microdollars;
- complete and arithmetically consistent usage;
- protected and critical retention: `10000 bps`;
- invalid-output acceptance, raw/secret leakage and frontier/range drift: zero;
- canonical UTF-8/no-BOM/LF evidence bytes and clean-checkout reproducibility;
- rollback/source binding and `release_default_enabled=false`.

The operator approved this configuration after canonical source
`7ae02cdec382b355dba54f0c368fdd1bb24c8258` completed all 32 formal requests
successfully but produced P95 `15047 ms`, exceeding policy v4 by `47 ms`. That
batch remains invalid and cannot be reused.

## Options Considered

1. **Set formal P95 to 18000 ms — selected.** This preserves the DeepSeek route,
   covers all observed batch-level P95 values (`13226/10719/15047 ms`) with
   meaningful headroom, and remains well below the unchanged `30000 ms` runtime
   deadline. It avoids repeatedly moving the threshold in sub-second increments.
2. **Set formal P95 to 16000 ms.** This is the smallest round threshold above the
   latest observation, but leaves only `953 ms` of headroom and is vulnerable to
   the already demonstrated long-tail variance.
3. **Keep 15000 ms and change the route or resample.** Changing route reopens
   model, cost, response-shape and usage qualification. Repeating the same policy
   would optimize for a favorable sample and is therefore rejected.

## Implementation Boundary

Update only the frozen qualification fixture, its Rust characterization assertion,
the PowerShell qualification-policy guard, and documents that define the active
new-evidence policy. Do not alter provider request behavior, semantic coordinator
timeout, production planner/assembler/projector logic, cost arithmetic, nearest-rank
percentile calculation, sample count, canonical evidence handling or release default.

Policy v5 supersedes policy v4 only for observations collected after the policy-v5
source commit. All earlier preflights, formal samples, published historical evidence
and ignored `.blocked` diagnostics remain non-qualifying historical records.

## Execution And Failure Handling

Use test-first implementation to prove the exact `30000/8000/18000` tuple. After
the focused RED/GREEN checks, commit and freeze a clean source, rebuild the release
service and CLI, and rerun the negative, rollback, clean-checkout and route-profile
gates. The operator's 2026-09-04 confirmation authorizes the new Provider-cost batch.

Then execute sequentially:

1. Run a fresh Node/OpenSSL 0/3 preflight, requiring every request to complete
   within `12000 ms`.
2. If and only if all three pass, run a fresh source-bound 0/32 formal canary.
3. Stop on the first failed preflight or formal gate. Never resume, replace, trim,
   combine or add samples.
4. Publish the sanitized evidence pair only after exact-source validation passes.
5. Commit the evidence and validate it from committed bytes and a clean checkout.
6. Run the exact T15 focused live-evidence closure only after committed-evidence
   validation succeeds.

If policy v5 fails, T14 and M5 remain blocked and another explicit route/SLO decision
is required. This authorization covers one fresh 0/3 plus one fresh 0/32 only; it
does not authorize automatic repeated paid batches.

## Focused Verification

The implementation must demonstrate:

- the Rust characterization test fails with actual `15000` versus expected `18000`
  before the fixture changes, then passes at `18000`;
- the negative qualification gate rejects any tuple other than
  `30000/8000/18000` with exactly 32 terminals;
- `P50 <= P95 <= timeout` remains true;
- canonical LF and candidate/evidence `eol=lf` contracts remain enforced;
- the semantic runtime, fact-projection and trusted-assembler focused tests remain
  green;
- rollback remains green and release default remains false;
- no full workspace regression or workspace Clippy runs in M5; those remain
  deferred to M6.

## Completion State

A passing T14 plus T15 live-evidence closure may mark the M5 development milestone
PASS, but it must still retain:

```text
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

Only M6 may perform full serialized workspace recertification and make a release
decision.
