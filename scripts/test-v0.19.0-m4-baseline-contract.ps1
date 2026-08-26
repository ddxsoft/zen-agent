$ErrorActionPreference = 'Stop'

$scriptPath = Join-Path $PSScriptRoot 'measure-v0.19.0-m4-baseline.ps1'
if (-not (Test-Path -LiteralPath $scriptPath -PathType Leaf)) {
    throw 'm4.baseline_contract.measurement_script_missing'
}

$body = Get-Content -Raw -LiteralPath $scriptPath
$requiredFragments = @(
    '[Parameter(Mandatory)][string]$BaselineSha',
    '[Parameter(Mandatory)][string]$RuntimeEventsPath',
    '[Parameter(Mandatory)][string]$OutputPath',
    'M4_PROMOTION_SNAPSHOT=',
    'v0.19.0-m4-baseline-v1',
    'paired_estimator_sample_count',
    'provider_context_overflow_count',
    "status = 'BLOCKED'",
    'ConvertTo-Json'
)
foreach ($fragment in $requiredFragments) {
    if (-not $body.Contains($fragment)) {
        throw "m4.baseline_contract.missing_fragment:$fragment"
    }
}

Write-Output 'M4 baseline harness contract: PASS'

$liveCanaryPath = Join-Path $PSScriptRoot 'run-v0.19.0-m4-live-canary.ps1'
if (-not (Test-Path -LiteralPath $liveCanaryPath -PathType Leaf)) {
    throw 'm4.baseline_contract.live_canary_script_missing'
}
$liveCanaryBody = Get-Content -Raw -LiteralPath $liveCanaryPath
$requiredLiveCanaryFragments = @(
    '[Parameter(Mandatory)][string]$ProfileDir',
    '[Parameter(Mandatory)][string]$WorkspaceId',
    "[Parameter(Mandatory)][ValidateSet('legacy','planned')][string]`$ExpectedMode",
    '[Parameter(Mandatory)][string]$OutputPath',
    'I_ACCEPT_PROVIDER_COST',
    'edit_workspace_policy.py',
    'm4.live_canary.policy_override_failed',
    'm4.live_canary.mode_mismatch',
    'm4.live_canary.final_guard_match_count',
    'v0.19.0-m4-live-canary-v1'
)
foreach ($fragment in $requiredLiveCanaryFragments) {
    if (-not $liveCanaryBody.Contains($fragment)) {
        throw "m4.baseline_contract.live_canary_missing_fragment:$fragment"
    }
}
foreach ($forbiddenFragment in @('Write-Output $askText', 'Write-Output $promptText')) {
    if ($liveCanaryBody.Contains($forbiddenFragment)) {
        throw "m4.baseline_contract.live_canary_forbidden_output:$forbiddenFragment"
    }
}

Write-Output 'M4 live canary harness contract: PASS'
