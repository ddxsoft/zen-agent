# v0.19.2 M5-T14 DeepSeek Timeout Policy-v6 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Raise the single DeepSeek semantic attempt timeout to `45000 ms`, preserve a minimal sanitized mid-loop blocked diagnostic, freeze a new source, and run a fresh T14/T15 only after separate Provider-cost authorization.

**Architecture:** The domain policy and frozen fixture remain the only runtime-timeout sources. A small dot-sourced PowerShell helper owns canonical blocked-diagnostic serialization; the runner catches failures, maps them to a bounded reason, and never persists partial events. The helper joins every candidate-digest and LF contract so any diagnostic change invalidates prior observations.

**Tech Stack:** Rust 1.91.1, Tokio paused time, Cargo, PowerShell 7, JSON, Git.

## Global Constraints

- Execute sequentially on `master`; do not use subagents or a worktree.
- Change runtime timeout only from `30000` to `45000 ms`; keep P50/P95 at `8000/18000 ms`.
- Keep preflight exactly 3 requests, each `<=12000 ms`, and formal sampling exactly 32 terminals.
- Keep one semantic attempt, no application/Provider retry, no fallback route, and breaker threshold/cooldown `3/60 s`.
- Keep usage complete, cost `<=5000/160000` microdollars, retention `10000/10000 bps`, safety/range violations zero, and release default `false`.
- Blocked diagnostics contain only eight fixed fields and never partial events, prompt, summary, credential, header, Provider body, log or arbitrary exception text.
- This design approval does not authorize Provider cost. Stop after source freeze/no-cost gates and request one explicit 0/3 + conditional 0/32 authorization.
- Run changed-core tests only. Full package/workspace regression, workspace Clippy and serialized recertification remain deferred to M6.

## File Map

- `crates/zen-agent-domain/src/semantic_fold.rs`: production timeout constant.
- `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json`: frozen validator/test policy.
- `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs`: exact domain/fixture tuple assertions.
- `crates/zen-agent-app/tests/v0192_m5_semantic_endurance_smoke.rs`: paused-time timeout and no-retry behavior.
- `scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1`: new isolated blocked-diagnostic writer.
- `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`: formal runner integration and candidate digest.
- `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`: candidate digest verification.
- `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`: policy, helper behavior, integration-source, LF and digest tests.
- `.gitattributes`: canonical LF checkout contract.
- `docs/plans/v0.19.2/*m5*` and `docs/quality/test-coverage-matrix.md`: active policy and execution result.

---

### Task 1: Rebaseline The Runtime Timeout With RED/GREEN Tests

**Files:**
- Modify: `crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs:81-82`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1:15-20`
- Modify: `crates/zen-agent-domain/src/semantic_fold.rs:336`
- Modify: `crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json:13`

**Interfaces:**
- Consumes: `SemanticFoldPolicy::v0192_canary() -> SemanticFoldPolicy`.
- Produces: exact runtime/qualification tuple `45000/8000/18000`.

- [x] **Step 1: Change only test expectations**

```rust
assert_eq!(policy.timeout_ms, 45_000);
assert_eq!(SemanticFoldPolicy::v0192_canary().timeout_ms, 45_000);
```

```powershell
if ([uint64]$frozenPolicy.timeout_ms -ne 45000 -or
    [uint64]$frozenPolicy.canary.required_terminal_attempts -ne 32 -or
    [uint64]$frozenPolicy.canary.maximum_p50_latency_ms -ne 8000 -or
    [uint64]$frozenPolicy.canary.maximum_p95_latency_ms -ne 18000) {
  throw 'qualification policy v6 drift'
}
```

- [x] **Step 2: Verify RED**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: Rust reports actual `30000` versus expected `45000`; PowerShell throws `qualification policy v6 drift`.

- [x] **Step 3: Make only the domain and fixture changes**

```rust
timeout_ms: 45_000,
```

```json
"timeout_ms": 45000,
```

- [x] **Step 4: Verify GREEN and paused-time behavior**

```powershell
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke one_hundred_alternating_faults_open_breaker_without_retry_amplification -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: both Rust tests and the PowerShell gate pass; the endurance test remains fast because Tokio time is paused and still proves at most one Provider call per candidate.

- [x] **Step 5: Commit the timeout change**

```powershell
git add -- crates/zen-agent-domain/src/semantic_fold.rs crates/zen-agent-app/tests/fixtures/v0192_m5_semantic_fold_policy.json crates/zen-agent-app/tests/v0192_m5_semantic_fold_characterization_smoke.rs scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
git commit -m "test(v0.19.2): extend deepseek semantic timeout"
```

---

### Task 2: Add A Sanitized Blocked-diagnostic Writer With TDD

**Files:**
- Create: `scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`

**Interfaces:**
- Produces: `Write-V0192M5BlockedDiagnostic` with string parameters `Path`, `SourceSha`, `FailureReason` and uint32 parameters `RequiredTerminalAttempts`, `CompletedTerminalAttempts`, `FailedOrdinal`.
- Output: UTF-8/no-BOM/LF JSON with exactly eight allowlisted fields and `partial_events_persisted=false`.

- [x] **Step 1: Add the failing offline helper contract**

Add this before the existing valid-evidence fixture assertions inside the negative script's outer `try`:

```powershell
$diagnosticHelper = Join-Path $PSScriptRoot 'v0192-m5-semantic-fold-canary-diagnostics.ps1'
if (-not (Test-Path -LiteralPath $diagnosticHelper -PathType Leaf)) {
  throw 'blocked diagnostic helper missing'
}
. $diagnosticHelper
$blockedPath = Join-Path $testRoot 'mid-loop-summary.json.blocked'
Write-V0192M5BlockedDiagnostic -Path $blockedPath -SourceSha $head `
  -FailureReason 'invalid_usage_timeout' -RequiredTerminalAttempts 32 `
  -CompletedTerminalAttempts 17 -FailedOrdinal 18
$blockedRaw = [IO.File]::ReadAllText($blockedPath)
$blockedBytes = [IO.File]::ReadAllBytes($blockedPath)
$blocked = $blockedRaw | ConvertFrom-Json
$blockedFields = @($blocked.PSObject.Properties.Name | Sort-Object) -join '|'
$expectedBlockedFields = @(
  'canary_source_sha','completed_terminal_attempts','failed_ordinal','failure_reason',
  'partial_events_persisted','required_terminal_attempts','schema_revision','status'
) | Sort-Object
if ($blockedFields -cne ($expectedBlockedFields -join '|') -or
    $blocked.schema_revision -ne 1 -or $blocked.status -cne 'BLOCKED' -or
    $blocked.canary_source_sha -cne $head -or
    $blocked.failure_reason -cne 'invalid_usage_timeout' -or
    $blocked.required_terminal_attempts -ne 32 -or
    $blocked.completed_terminal_attempts -ne 17 -or
    $blocked.failed_ordinal -ne 18 -or
    $blocked.partial_events_persisted -ne $false -or
    $blockedRaw.Contains("`r") -or
    ($blockedBytes.Count -ge 3 -and $blockedBytes[0] -eq 0xEF -and $blockedBytes[1] -eq 0xBB -and $blockedBytes[2] -eq 0xBF)) {
  throw 'blocked diagnostic contract mismatch'
}
$unsafePath = Join-Path $testRoot 'unsafe-summary.json.blocked'
$unsafeRejected = $false
try {
  Write-V0192M5BlockedDiagnostic -Path $unsafePath -SourceSha $head `
    -FailureReason 'Bearer secret' -RequiredTerminalAttempts 32 `
    -CompletedTerminalAttempts 17 -FailedOrdinal 18
} catch {
  if ($_.Exception.Message -cne 'blocked_diagnostic.failure_reason') { throw }
  $unsafeRejected = $true
}
if (-not $unsafeRejected -or (Test-Path -LiteralPath $unsafePath)) {
  throw 'unsafe blocked diagnostic reason passed'
}
$invalidDiagnostics = @(
  @{ Label='source'; Expected='blocked_diagnostic.source_sha'; Values=@{ SourceSha=('0' * 39); RequiredTerminalAttempts=32; CompletedTerminalAttempts=17; FailedOrdinal=18 } },
  @{ Label='required'; Expected='blocked_diagnostic.required_count'; Values=@{ SourceSha=$head; RequiredTerminalAttempts=31; CompletedTerminalAttempts=17; FailedOrdinal=18 } },
  @{ Label='completed'; Expected='blocked_diagnostic.completed_count'; Values=@{ SourceSha=$head; RequiredTerminalAttempts=32; CompletedTerminalAttempts=32; FailedOrdinal=33 } },
  @{ Label='ordinal'; Expected='blocked_diagnostic.failed_ordinal'; Values=@{ SourceSha=$head; RequiredTerminalAttempts=32; CompletedTerminalAttempts=17; FailedOrdinal=19 } }
)
foreach ($case in $invalidDiagnostics) {
  $rejected = $false
  try {
    Write-V0192M5BlockedDiagnostic -Path (Join-Path $testRoot "$($case.Label).blocked") `
      -SourceSha $case.Values.SourceSha -FailureReason 'invalid_usage_timeout' `
      -RequiredTerminalAttempts $case.Values.RequiredTerminalAttempts `
      -CompletedTerminalAttempts $case.Values.CompletedTerminalAttempts `
      -FailedOrdinal $case.Values.FailedOrdinal
  } catch {
    if ($_.Exception.Message -cne $case.Expected) { throw }
    $rejected = $true
  }
  if (-not $rejected) { throw "invalid blocked diagnostic passed: $($case.Label)" }
}
```

- [x] **Step 2: Verify RED**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: FAIL with `blocked diagnostic helper missing`.

- [x] **Step 3: Add the minimal helper**

```powershell
Set-StrictMode -Version Latest

function Write-V0192M5BlockedDiagnostic {
  param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$SourceSha,
    [Parameter(Mandatory)][string]$FailureReason,
    [Parameter(Mandatory)][uint32]$RequiredTerminalAttempts,
    [Parameter(Mandatory)][uint32]$CompletedTerminalAttempts,
    [Parameter(Mandatory)][uint32]$FailedOrdinal
  )
  if ($SourceSha -cnotmatch '^[0-9a-f]{40}$') { throw 'blocked_diagnostic.source_sha' }
  if ($FailureReason -cnotmatch '^[a-z0-9_]{1,128}$') { throw 'blocked_diagnostic.failure_reason' }
  if ($RequiredTerminalAttempts -ne 32) { throw 'blocked_diagnostic.required_count' }
  if ($CompletedTerminalAttempts -ge $RequiredTerminalAttempts) { throw 'blocked_diagnostic.completed_count' }
  if ($FailedOrdinal -ne ($CompletedTerminalAttempts + 1)) { throw 'blocked_diagnostic.failed_ordinal' }
  $parent = Split-Path -Parent ([IO.Path]::GetFullPath($Path))
  [IO.Directory]::CreateDirectory($parent) | Out-Null
  $value = [ordered]@{
    schema_revision = 1
    status = 'BLOCKED'
    canary_source_sha = $SourceSha
    failure_reason = $FailureReason
    required_terminal_attempts = $RequiredTerminalAttempts
    completed_terminal_attempts = $CompletedTerminalAttempts
    failed_ordinal = $FailedOrdinal
    partial_events_persisted = $false
  }
  $json = ($value | ConvertTo-Json -Depth 4).Replace("`r`n", "`n").Replace("`r", "`n")
  [IO.File]::WriteAllText($Path, ($json + "`n"), [Text.UTF8Encoding]::new($false))
}
```

- [x] **Step 4: Verify GREEN**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: `M5_SEMANTIC_FOLD_CANARY_NEGATIVE_PASS`.

- [x] **Step 5: Commit the isolated writer**

```powershell
git add -- scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1 scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
git commit -m "test(v0.19.2): specify blocked canary diagnostic"
```

---

### Task 3: Bind And Integrate Mid-loop Diagnostics

**Files:**
- Modify: `.gitattributes`
- Modify: `scripts/run-v0.19.2-m5-semantic-fold-canary.ps1`
- Modify: `scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1`
- Modify: `scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1`

**Interfaces:**
- Consumes: Task 2's `Write-V0192M5BlockedDiagnostic`.
- Produces: source-bound, LF-frozen helper plus runner catch behavior that writes once and rethrows.

- [x] **Step 1: Add failing digest, attribute and integration assertions**

Add the helper path to the negative gate's EOL and candidate lists, then require these runner fragments:

```powershell
'scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1'
```

```powershell
foreach ($requiredDiagnosticIntegration in @(
  ". `$diagnosticHelperPath",
  "'internal_failure'",
  "'^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$'",
  'Write-V0192M5BlockedDiagnostic',
  '-CompletedTerminalAttempts $records.Count',
  '-FailedOrdinal $currentOrdinal',
  'if (-not (Test-Path -LiteralPath $blockedDiagnosticPath -PathType Leaf))'
)) {
  if ($runnerSource -notmatch [regex]::Escape($requiredDiagnosticIntegration)) {
    throw "runner blocked diagnostic integration missing: $requiredDiagnosticIntegration"
  }
}
```

- [x] **Step 2: Verify RED**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
```

Expected: FAIL because helper EOL binding and runner integration are absent.

- [x] **Step 3: Bind the helper everywhere**

Append to `.gitattributes`:

```gitattributes
scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1 text eol=lf
```

Add this exact path to the candidate path arrays in runner, validator and negative gate:

```powershell
'scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1',
```

- [x] **Step 4: Integrate the helper and catch boundary**

Near runner initialization:

```powershell
$diagnosticHelperPath = Join-Path $PSScriptRoot 'v0192-m5-semantic-fold-canary-diagnostics.ps1'
if (-not (Test-Path -LiteralPath $diagnosticHelperPath -PathType Leaf)) { Stop-Canary 'diagnostic_helper_missing' }
. $diagnosticHelperPath
```

Before the main `try`:

```powershell
$records = [Collections.Generic.List[object]]::new()
$currentOrdinal = [uint32]0
```

Remove the inner duplicate `$records` initialization. At the top of each iteration assign:

```powershell
$currentOrdinal = [uint32]$ordinal
```

Replace the final `} finally {` with:

```powershell
} catch {
  $failureReason = 'internal_failure'
  $failureMessage = [string]$_.Exception.Message
  if ($failureMessage -cmatch '^m5\.semantic_fold\.live_canary\.([a-z0-9_]{1,128})$') {
    $failureReason = $Matches[1]
  }
  $blockedDiagnosticPath = $outputFull + '.blocked'
  if ($currentOrdinal -gt 0 -and $records.Count -lt 32 -and
      -not (Test-Path -LiteralPath $blockedDiagnosticPath -PathType Leaf)) {
    Write-V0192M5BlockedDiagnostic -Path $blockedDiagnosticPath `
      -SourceSha $head -FailureReason $failureReason `
      -RequiredTerminalAttempts 32 `
      -CompletedTerminalAttempts $records.Count `
      -FailedOrdinal $currentOrdinal
  }
  throw
} finally {
```

- [x] **Step 5: Verify GREEN, byte binding and rollback**

```powershell
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git check-attr eol -- scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1
git diff --check
```

Expected: negative and rollback PASS; helper reports `eol: lf`; diff check exits 0.

- [x] **Step 6: Commit the diagnostic boundary**

```powershell
git add -- .gitattributes scripts/v0192-m5-semantic-fold-canary-diagnostics.ps1 scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
git commit -m "fix(v0.19.2): preserve sanitized canary failures"
```

---

### Task 4: Record Policy v6 And Freeze A No-cost-qualified Source

**Files:**
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md`
- Modify: `docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md`
- Modify: `docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md`
- Modify: `docs/quality/test-coverage-matrix.md`
- Modify: `docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-timeout-policy-v6.md`

**Interfaces:**
- Consumes: Tasks 1-3 commits.
- Produces: one clean source SHA eligible for a separately authorized paid batch.

- [x] **Step 1: Record exact active boundaries**

Record all of these facts without rewriting v3-v5 history:

```text
policy v6 runtime timeout = 45000 ms
formal P50/P95 = 8000/18000 ms
preflight = exactly 3 requests, each <= 12000 ms
formal terminal count = exactly 32
usage completeness remains mandatory
no retry and no partial events
mid-loop blocked diagnostic = fixed eight-field LF JSON
policy-v5 source and its 17/32 timeout batch remain invalid
```

- [ ] **Step 2: Commit the final source and prove it is clean**

```powershell
git add -- docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md docs/quality/test-coverage-matrix.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-timeout-policy-v6.md
git commit -m "docs(v0.19.2): freeze deepseek timeout policy v6"
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
```

- [ ] **Step 3: Run the exact no-cost source gates**

```powershell
cargo build --release -p zen-agent-service -p zen-agent-cli
cargo test -p zen-agent-app --test v0192_m5_semantic_fold_characterization_smoke semantic_policy_contract_is_frozen -- --exact
cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke one_hundred_alternating_faults_open_breaker_without_retry_amplification -- --exact
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
git diff --check
```

Expected: build and every focused gate pass on the clean source.

- [ ] **Step 4: Stop for Provider-cost authorization**

Report the exact 40-character source SHA and request authorization for one new
0/3 plus conditional 0/32. Do not create or run a preflight before confirmation.

---

### Task 5: Run One Authorized Batch And Conditional T15 Closure

**Files:**
- Read: `target/v0.19.2-m5/profile/{service.json,semantic-fold-cost-rate.json}` (ignored)
- Create then delete: `target/v0.19.2-m5/preflight-deepseek-v6.mjs` (ignored)
- Create on PASS: `target/v0.19.2-m5/deepseek-v6-$sourceSha/{summary.json,events.jsonl}` (ignored)
- Replace on exact-source PASS only: `docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-{summary.json,events.jsonl}`
- Modify after T15 PASS only: M5 evidence, route, implementation plan, coverage matrix and this plan.

**Interfaces:**
- Consumes: Task 4 source SHA plus explicit one-batch Provider authorization.
- Produces: either a publishable committed evidence pair and bounded M5 closure, or one sanitized blocked diagnostic and `M5=BLOCKED`.

- [x] **Step 1: Run the unchanged public-only preflight**

Write Appendix A below verbatim to
`target/v0.19.2-m5/preflight-deepseek-v6.mjs`, execute it once, and delete it in
`finally`.

Expected: exactly three passing requests. Any failure stops Task 5.

- [x] **Step 2: Run exactly one formal batch**

```powershell
$sourceSha = (git rev-parse HEAD).Trim()
if (-not [string]::IsNullOrWhiteSpace((git status --porcelain) -join '')) { throw 'dirty_tree' }
$env:ZEN_AGENT_M5_LIVE_CANARY_ACK = 'I_ACCEPT_PROVIDER_COST'
$runRoot = "target/v0.19.2-m5/deepseek-v6-$sourceSha"
pwsh -NoProfile -File scripts/run-v0.19.2-m5-semantic-fold-canary.ps1 `
  -ProfileDir target/v0.19.2-m5/profile -WorkspaceId default `
  -ExpectedSourceSha $sourceSha -OutputPath "$runRoot/summary.json" `
  -EventsPath "$runRoot/events.jsonl"
```

Expected on PASS: exactly 32 terminals and `M5_SEMANTIC_FOLD_LIVE_CANARY_PASS`.
Expected on failure: no published evidence, no rerun, and a sanitized
`summary.json.blocked` for a mid-loop failure.

- [x] **Step 3: Withhold publication because exact-source PASS was not reached**

```powershell
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode Exact -ExpectedSourceSha $sourceSha -SummaryPath "$runRoot/summary.json" -EventsPath "$runRoot/events.jsonl"
Copy-Item -LiteralPath "$runRoot/summary.json" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json
Copy-Item -LiteralPath "$runRoot/events.jsonl" -Destination docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
```

Expected: both validators print `PASS`; only the two evidence files change.

- [ ] **Step 4: Commit evidence, clean-checkout validate, then run T15**

```powershell
git add -- docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
git commit -m "test(v0.19.2): qualify deepseek policy v6"
pwsh -NoProfile -File scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1 `
  -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha `
  -SummaryPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json `
  -EventsPath docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl
$evidenceHead = (git rev-parse HEAD).Trim()
$clonePath = [IO.Path]::GetFullPath("target/v0.19.2-m5/policy-v6-clean-$evidenceHead")
$cloneBase = [IO.Path]::GetFullPath('target/v0.19.2-m5') + [IO.Path]::DirectorySeparatorChar
if (-not $clonePath.StartsWith($cloneBase, [StringComparison]::OrdinalIgnoreCase) -or
    (Test-Path -LiteralPath $clonePath)) { throw 'unsafe_or_existing_clone_path' }
git clone --no-local . $clonePath
try {
  pwsh -NoProfile -File "$clonePath/scripts/validate-v0.19.2-m5-semantic-fold-canary.ps1" `
    -SourceMode CommittedEvidence -ExpectedSourceSha $sourceSha `
    -SummaryPath "$clonePath/docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json" `
    -EventsPath "$clonePath/docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl"
} finally {
  Remove-Item -LiteralPath $clonePath -Recurse -Force
}
```

Run committed-evidence validation in the main checkout and a temporary clean local
clone. Only after both pass, run this exact focused matrix:

```powershell
$focused = @(
  'zen-agent-domain|v0192_m5_semantic_fold_contract','zen-agent-domain|v0192_m5_semantic_breaker_contract','zen-agent-domain|context_frontier_domain_smoke',
  'zen-agent-ports|semantic_renderer_port_smoke','zen-agent-adapters|sqlite_semantic_fold_breaker_smoke','zen-agent-adapters|sqlite_frontier_breaker_smoke',
  'zen-agent-core|v0192_m5_semantic_fold_profile_smoke','zen-agent-core|local_profile_smoke','zen-agent-app|v0192_m5_semantic_fold_characterization_smoke',
  'zen-agent-app|v0192_m5_semantic_fact_projection_smoke','zen-agent-app|v0192_m5_semantic_preflight_smoke','zen-agent-app|v0192_m5_semantic_renderer_smoke',
  'zen-agent-app|v0192_m5_semantic_breaker_smoke','zen-agent-app|v0192_m5_semantic_assembler_smoke','zen-agent-app|v0192_m5_semantic_runtime_smoke',
  'zen-agent-app|v0192_m5_semantic_evidence_smoke','zen-agent-app|v0192_m5_semantic_fault_safety_smoke','zen-agent-app|v0192_m5_semantic_endurance_smoke',
  'zen-agent-app|provider_attempt_preparation_smoke','zen-agent-app|final_context_guard_smoke','zen-agent-app|frontier_commit_coordinator_smoke',
  'zen-agent-app|frontier_fold_smoke','zen-agent-app|frontier_planner_smoke','zen-agent-app|frontier_candidate_validation_smoke',
  'zen-agent-app|frontier_materialization_smoke','zen-agent-app|bounded_frontier_workflow_smoke','zen-agent-app|v0191_m5_product_rollout_e2e',
  'zen-agent-app|v0192_m4_context_evidence_characterization_smoke','zen-agent-app|v0192_m4_context_evidence_snapshot_smoke','zen-agent-proto|proto_smoke|context_evidence_v2',
  'zen-agent-service|v0192_m5_semantic_fold_config_smoke','zen-agent-service|service_config_smoke','zen-agent-service|openai_compatible_service_smoke',
  'zen-agent-service|v0192_m4_context_evidence_grpc_smoke','zen-agent-client|v0192_m4_context_evidence_client_smoke','zen-agent-cli|v0192_m4_context_evidence_cli_smoke'
)
foreach ($entry in $focused) {
  $parts = $entry -split '\|'
  $args = @('test','-p',$parts[0],'--test',$parts[1])
  if ($parts.Count -eq 3) { $args += $parts[2] }
  & cargo @args
  if ($LASTEXITCODE -ne 0) { throw "focused_gate_failed:$entry" }
}
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-canary-negative.ps1
pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1
foreach ($package in @('zen-agent-domain','zen-agent-ports','zen-agent-adapters','zen-agent-core','zen-agent-app','zen-agent-proto','zen-agent-service','zen-agent-client','zen-agent-cli')) {
  cargo fmt -p $package --check
  if ($LASTEXITCODE -ne 0) { throw "fmt_failed:$package" }
}
```

Expected: fresh counts and every focused command PASS. Do not run full package,
workspace, Clippy or serialized gates.

- [x] **Step 5: Record only the proven terminal state**

On PASS, record:

```text
v0.19.2 M5 = PASS (M5 development milestone only)
focused_verification = PASS
semantic_fold_release_default = false
technical_integrated_qualification = BLOCKED
serialized_workspace_regression = NOT_RECERTIFIED
release_ready = false
```

On any failure, record `M5=BLOCKED`, the exact safe reason and completed count;
publish no new evidence and do not run T15. Commit the resulting documentation and
verify a clean worktree. On either PASS or BLOCKED, use:

```powershell
git add -- docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m5-implementation-evidence.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-optional-semantic-fold-canary-implementation-plan.md docs/plans/v0.19.2/2026-09-03-zen-agent-v0.19.2-m5-t14-route-qualification-design.md docs/quality/test-coverage-matrix.md docs/superpowers/plans/2026-09-04-v0192-m5-t14-deepseek-timeout-policy-v6.md
git commit -m "docs(v0.19.2): record deepseek policy v6 result"
git status --short
```

Expected: documentation matches the observed terminal state and the worktree is clean.

Observed terminal state: frozen `badd714ee494e6fbcab2c26a8d7c6db3672fa41a`
passed the sole fresh 0/3 preflight (`1557/4745/3180 ms`), then the conditional
formal batch stopped once at terminal `16` with `invalid_usage_timeout`, after
15 successful terminals. The runner emitted the eight-field blocked diagnostic
with no partial events; T14/M5 remain `BLOCKED` and T15 did not run.

---

## Appendix A: Complete Temporary Node/OpenSSL Preflight

```javascript
const model = 'deepseek-ai/DeepSeek-V4-Flash';
const inputRate = 130000n;
const outputRate = 280000n;
const credential = process.env.SILICONFLOW_API_KEY;
if (!credential || credential.trim() === '') throw new Error('preflight.credential_unresolved');

function u64(value) {
  const text = typeof value === 'number' && Number.isSafeInteger(value)
    ? String(value) : typeof value === 'string' ? value : '';
  if (!/^(0|[1-9][0-9]*)$/.test(text)) throw new Error('preflight.invalid_usage');
  const parsed = BigInt(text);
  if (parsed > 18446744073709551615n) throw new Error('preflight.usage_overflow');
  return parsed;
}

async function request(url, init = {}) {
  const response = await fetch(url, {
    ...init,
    headers: { Authorization: `Bearer ${credential}`, ...(init.headers ?? {}) },
    signal: AbortSignal.timeout(30000),
  });
  if (!response.ok) {
    const prefix = init.method === 'POST' ? 'preflight.provider_http_' : 'preflight.catalog_http_';
    throw new Error(`${prefix}${response.status}`);
  }
  return response.json();
}

const systemContract = 'Output only one outer JSON object with exactly schema_revision and summary. The summary value MUST be one plain-text JSON string. For every stable_key in the input, preserve its corresponding fact or reference and include the exact marker [fact:<stable_key>] in summary. Start summary with the first input marker and include every remaining marker in the same string. Never put { or } inside summary and never make summary an object or array. Correct: {"schema_revision":1,"summary":"[fact:example.key] plain-text fact or reference"}. Wrong: {"schema_revision":1,"summary":{"example.key":"fact"}}. Replace example.key with every input stable_key. Do not call tools.';
const renderInput = {
  schema_revision: 1,
  source_range: { start: 12, end: 12 }, goal: null,
  constraints: [], decisions: [], completed_work: [], remaining_work: [],
  material_outcomes: [], errors_and_risks: [],
  durable_references: [{ stable_key: 'runtime_history', reference: 'events:12..12' }],
};

const catalog = await request('https://api.siliconflow.cn/v1/models');
const exact = Array.isArray(catalog.data) ? catalog.data.filter((entry) => entry?.id === model) : [];
if (exact.length !== 1) throw new Error('preflight.model_catalog_mismatch');
console.log(`exact_model_count=${exact.length}`);

for (let ordinal = 1; ordinal <= 3; ordinal += 1) {
  const startedAt = performance.now();
  const envelope = await request('https://api.siliconflow.cn/v1/chat/completions', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ model, messages: [
      { role: 'system', content: systemContract },
      { role: 'user', content: JSON.stringify(renderInput) },
    ] }),
  });
  const elapsedMs = Math.round(performance.now() - startedAt);
  if (!Array.isArray(envelope.choices) || envelope.choices.length !== 1) throw new Error('preflight.choice_count');
  let candidate;
  try { candidate = JSON.parse(envelope.choices[0]?.message?.content); }
  catch { throw new Error('preflight.invalid_schema'); }
  const fields = candidate && typeof candidate === 'object' && !Array.isArray(candidate)
    ? Object.keys(candidate).sort() : [];
  if (fields.join('|') !== 'schema_revision|summary' || candidate.schema_revision !== 1 ||
      typeof candidate.summary !== 'string' || candidate.summary.trim() === '') throw new Error('preflight.invalid_schema');
  if (!candidate.summary.startsWith('[fact:runtime_history]') || candidate.summary.includes('{') || candidate.summary.includes('}')) {
    throw new Error('preflight.invalid_summary_shape');
  }
  const inputTokens = u64(envelope.usage?.prompt_tokens);
  const outputTokens = u64(envelope.usage?.completion_tokens);
  const totalTokens = u64(envelope.usage?.total_tokens);
  if (inputTokens + outputTokens !== totalTokens) throw new Error('preflight.usage_total_mismatch');
  const cost = (inputTokens * inputRate + outputTokens * outputRate + 999999n) / 1000000n;
  if (cost > 5000n) throw new Error('preflight.cost_limit');
  if (elapsedMs > 12000) throw new Error('preflight.latency_limit');
  console.log(`ordinal=${ordinal} elapsed_ms=${elapsedMs} input=${inputTokens} output=${outputTokens} total=${totalTokens} cost_micros=${cost}`);
}
console.log('M5_DEEPSEEK_V6_PREFLIGHT_PASS');
```
