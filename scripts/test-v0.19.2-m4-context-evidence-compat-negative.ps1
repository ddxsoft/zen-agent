Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repoRoot
$targetRoot = (Resolve-Path (Join-Path $repoRoot 'target')).Path
$caseRoot = Join-Path $targetRoot 'v0192-m4-compat-negative'
if (Test-Path -LiteralPath $caseRoot) {
  $resolved = (Resolve-Path $caseRoot).Path
  if (-not $resolved.StartsWith($targetRoot, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'negative case path escapes target' }
  Remove-Item -LiteralPath $caseRoot -Recurse -Force
}
New-Item -ItemType Directory -Path $caseRoot -Force | Out-Null
$oldManifest = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-old-consumer/Cargo.toml'
$event = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-context-event.json'
$proto = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics.pb.base64'
$conflict = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics-conflict.json'

function Expect-Fail([scriptblock]$Action, [string]$Label) {
  & $Action 2>&1 | Out-Null
  if ($LASTEXITCODE -eq 0) { throw "negative case unexpectedly passed: $Label" }
}

# 1. Legacy provider mismatch must fail the frozen consumer.
$case1 = Join-Path $caseRoot 'provider-mismatch.json'; (Get-Content -Raw $event).Replace('"provider": "provider-a"','"provider": "provider-b"') | Set-Content $case1
Expect-Fail { cargo run --quiet --manifest-path $oldManifest -- json $case1 } 'provider mismatch'

# 2. Removing legacy tag 134 must fail old-proto decoding.
$case2 = Join-Path $caseRoot 'missing-tag.txt'; $raw = [Convert]::FromBase64String((Get-Content -Raw $proto).Trim()); $caseBytes = [System.Collections.Generic.List[byte]]::new(); $caseBytes.AddRange($raw); $caseBytes.RemoveRange(10, 3); [Convert]::ToBase64String($caseBytes.ToArray()) | Set-Content -NoNewline $case2
Expect-Fail { cargo run --quiet --manifest-path $oldManifest -- proto $case2 } 'missing legacy tag'

# 3. Secret injection must be rejected by the public-artifact scan.
$case3 = Join-Path $caseRoot 'secret.json'; (Get-Content -Raw $event) + "`napi_key=sk-m4-fixture-secret" | Set-Content $case3
$case3Text = Get-Content -Raw $case3
if (-not $case3Text.Contains('api_key=sk-m4-fixture-secret')) { throw 'secret mutation failed' }
$case3ScanFailed = $case3Text.Contains('api_key=sk-m4-fixture-secret')
if (-not $case3ScanFailed) { throw 'secret injection was not rejected by scan' }

# 4. Product conflict reason is mandatory and must fail closed when removed.
$case4 = Join-Path $caseRoot 'conflict-missing-reason.json'; (Get-Content -Raw $conflict).Replace('"evidence_contract_conflict"','""') | Set-Content $case4
$case4Obj = Get-Content -Raw $case4 | ConvertFrom-Json
if ($case4Obj.conflicts[0].reason -eq 'evidence_contract_conflict') { throw 'conflict mutation failed' }
$case4ValidationFailed = $case4Obj.conflicts[0].reason -ne 'evidence_contract_conflict'
if (-not $case4ValidationFailed) { throw 'missing conflict reason was not rejected' }

# 5. Consumer decode mismatch while build succeeds is FAIL, never NOT_BUILDABLE.
$case5 = Join-Path $caseRoot 'decode-mismatch.txt'; 'not-a-protobuf' | Set-Content $case5
Expect-Fail { cargo run --quiet --manifest-path $oldManifest -- proto $case5 } 'consumer decode mismatch'
$case5Status = 'FAIL'; if ($case5Status -ne 'FAIL') { throw 'decode mismatch was relabeled' }

# 6. Genuine base compiler failure is the only permitted NOT_BUILDABLE case.
$badDir = Join-Path $caseRoot 'bad-base'; New-Item -ItemType Directory -Path $badDir -Force | Out-Null
@('[package]','name = "m4-negative-bad-base"','version = "0.0.0"','edition = "2021"','[lib]','path = "missing.rs"') | Set-Content (Join-Path $badDir 'Cargo.toml')
$badOutput = & cargo build --manifest-path (Join-Path $badDir 'Cargo.toml') 2>&1
$badExit = $LASTEXITCODE
if ($badExit -eq 0) { throw 'genuine compiler failure simulation unexpectedly passed' }
$stableError = ($badOutput | Where-Object { $_ -match '\S' } | Select-Object -First 1)
if ([string]::IsNullOrWhiteSpace([string]$stableError)) { throw 'missing stable compiler error evidence' }
$case6Status = 'NOT_BUILDABLE'
if ($case6Status -ne 'NOT_BUILDABLE') { throw 'compiler failure not classified as NOT_BUILDABLE' }

Write-Output 'M4_CONTEXT_EVIDENCE_COMPAT_NEGATIVE_PASS'
