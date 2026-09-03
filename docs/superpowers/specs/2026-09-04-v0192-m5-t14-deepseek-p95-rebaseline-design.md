# v0.19.2 M5-T14 DeepSeek P95 Rebaseline Design

## Decision

Adopt qualification policy v4 for `openai-compatible / deepseek-ai/DeepSeek-V4-Flash`.

Policy v4 changes exactly one formal-canary value:

- `maximum_p95_latency_ms`: `12000` → `15000`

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
- rollback/source binding and `release_default_enabled=false`.

The operator approved this configuration after the valid source `8580612b29cb8083b3823dafeaacbf4f71e06bc9` batch completed 32/32 successful terminals with P50 `2492 ms`, P95 `13226 ms`, and three observations above 12 seconds (`14555/13226/12658 ms`). That batch remains invalid under policy v3 and cannot be reused.

## Options Considered

1. **Rebaseline formal P95 to 15000 ms — selected.** This is the smallest evidence-backed policy change. It covers the observed `13226 ms` nearest-rank P95 while retaining a margin below the unchanged 30-second runtime deadline and leaving the 12-second preflight gate strict.
2. **Keep P95 at 12000 ms and change provider/model.** This preserves the previous SLO but reopens route selection, cost approval and shape/usage qualification. It is not selected because the current route passed every non-P95 gate.
3. **Keep P95 at 12000 ms and repeat batches.** Rejected because it would optimize qualification by sampling until a favorable tail appears and would not resolve the observed route distribution.

## Implementation Boundary

Update only the frozen qualification fixture, its Rust characterization assertion, the PowerShell qualification-policy guard, and documents that define the active new-evidence policy. Do not alter provider request behavior, semantic coordinator timeout, production planner/assembler/projector logic, cost arithmetic, percentile calculation, sample count or release default.

Policy v4 supersedes policy v3 only for observations collected after the policy-v4 source commit. All prior preflights, formal samples and ignored `.blocked` diagnostics remain historical records and are never qualification inputs.

## Execution And Failure Handling

After the policy-v4 files pass RED/GREEN focused tests, commit and freeze a clean source, rebuild the release service and CLI, and rerun the negative and rollback gates. Obtain explicit Provider-cost confirmation for the new source. Then:

1. Run a new Node/OpenSSL 0/3 preflight, still requiring every request to complete within `12000 ms`.
2. If and only if all three pass, run a new source-bound 0/32 formal canary.
3. Stop on the first failed preflight or formal observation. Never resume, replace, trim or combine samples.
4. Publish only the two sanitized evidence files after exact-source validation succeeds.
5. Run T15 live-evidence closure only after committed-evidence validation succeeds.

If policy v4 fails, T14 and M5 remain blocked and another route/SLO decision is required. No automatic repeated paid batch is authorized.

## Focused Verification

The implementation must demonstrate:

- the characterization test fails at `12000` before the fixture is changed and passes at `15000` afterward;
- the negative qualification gate rejects any tuple other than `30000/8000/15000` with exactly 32 terminals;
- `P50 <= P95 <= timeout` remains true;
- the semantic runtime, fact-projection and trusted-assembler focused tests remain green;
- rollback remains green and release default remains false;
- no full workspace regression or workspace Clippy is run in M5; those remain deferred to M6.

## Completion State

A passing T14 plus T15 live-evidence closure may mark the M5 development milestone PASS, but it must still retain:

```text
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

Only M6 may perform full serialized workspace recertification and make a release decision.
