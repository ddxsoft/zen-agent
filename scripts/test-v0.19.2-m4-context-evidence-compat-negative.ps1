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
$gate = Join-Path $repoRoot 'scripts/test-v0.19.2-m4-context-evidence-compat.ps1'
$gateSource = Get-Content -Raw -LiteralPath $gate
if ($gateSource -notmatch [regex]::Escape("`$ResultPath = Join-Path `$repoRoot 'target/v0192-m4-base-consumer/m4-base-consumer-result.json'")) {
  throw 'default M4 compatibility result must remain under target'
}
$event = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-context-event.json'
$proto = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics.pb.base64'
$conflict = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics-conflict.json'
function Invoke-Gate([string[]]$Arguments) { & pwsh -NoProfile -File $gate @Arguments 2>&1 | Out-Null; return $LASTEXITCODE }
function Require-Failure([int]$Code, [string]$Label) { if ($Code -eq 0) { throw "negative case unexpectedly passed: $Label" } }

$case1 = Join-Path $caseRoot 'provider-mismatch.json'
(Get-Content -Raw $event).Replace('"provider": "provider-a"','"provider": "provider-b"') | Set-Content $case1
Require-Failure (Invoke-Gate @('-ArtifactOnly','-EventFixturePath',$case1)) 'provider mismatch'

$case2 = Join-Path $caseRoot 'missing-legacy-tags.txt'
'CgA=' | Set-Content -NoNewline $case2
Require-Failure (Invoke-Gate @('-ArtifactOnly','-ProtoFixturePath',$case2)) 'missing legacy proto tags'

$case3 = Join-Path $caseRoot 'secret.json'
(Get-Content -Raw $event).Replace('checkpoint-1','api_key=sk-m4-fixture-secret') | Set-Content $case3
Require-Failure (Invoke-Gate @('-ArtifactOnly','-EventFixturePath',$case3)) 'secret scan'

$case4 = Join-Path $caseRoot 'conflict-missing-reason.json'
(Get-Content -Raw $conflict).Replace('evidence_contract_conflict','') | Set-Content $case4
Require-Failure (Invoke-Gate @('-ArtifactOnly','-ConflictFixturePath',$case4)) 'conflict reason'

$case5 = Join-Path $caseRoot 'decode-mismatch.txt'
'not-a-protobuf' | Set-Content -NoNewline $case5
$case5Result = Join-Path $caseRoot 'case5-result.json'
Require-Failure (Invoke-Gate @('-SkipArtifactChecks','-ProtoFixturePath',$case5,'-ResultPath',$case5Result)) 'base consumer decode mismatch'
$case5Status = (Get-Content -Raw $case5Result | ConvertFrom-Json).status
if ($case5Status -ne 'FAIL') { throw "decode mismatch was classified as $case5Status" }

$case6Result = Join-Path $caseRoot 'case6-result.json'
$case6Exit = Invoke-Gate @('-SkipArtifactChecks','-SimulateBaseCompilerFailure','-ResultPath',$case6Result)
if ($case6Exit -ne 0) { throw 'NOT_BUILDABLE classification must be a recorded non-gate failure' }
$case6 = Get-Content -Raw $case6Result | ConvertFrom-Json
if ($case6.status -ne 'NOT_BUILDABLE' -or [string]::IsNullOrWhiteSpace([string]$case6.first_stable_error)) { throw 'compiler failure was not classified with stable evidence' }

Write-Output 'M4_CONTEXT_EVIDENCE_COMPAT_NEGATIVE_PASS'
