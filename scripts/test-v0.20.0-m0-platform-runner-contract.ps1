[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$contractPath = Join-Path $PSScriptRoot 'fixtures/v0200-m0-platform-feasibility-contract.json'

function Assert-M0Platform([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m0.platform_contract.$Reason" }
}

Assert-M0Platform (Test-Path -LiteralPath $contractPath -PathType Leaf) 'fixture_missing'
$contract = Get-Content -Raw -LiteralPath $contractPath | ConvertFrom-Json
Assert-M0Platform ($contract.schema_revision -eq 'v0.20.0-m0-platform-contract-v1') 'schema_revision'

foreach ($runner in @($contract.runners)) {
    $path = Join-Path $repo (([string]$runner.path).Replace('/', [IO.Path]::DirectorySeparatorChar))
    Assert-M0Platform (Test-Path -LiteralPath $path -PathType Leaf) "runner_missing:$($runner.platform)"
    $text = Get-Content -Raw -LiteralPath $path
    foreach ($scenario in @($runner.required_scenarios)) {
        Assert-M0Platform ($text.Contains([string]$scenario)) "scenario_missing:$($runner.platform):$scenario"
    }
    foreach ($token in @($runner.required_tokens)) {
        Assert-M0Platform ($text.Contains([string]$token)) "token_missing:$($runner.platform):$token"
    }
    foreach ($forbidden in @('DEGRADED','SKIP','assume pass','inferred_from_')) {
        Assert-M0Platform (-not $text.Contains($forbidden)) "forbidden_token:$($runner.platform):$forbidden"
    }
    if ($runner.PSObject.Properties.Name -contains 'probe_payload_path') {
        $payloadPath = Join-Path $repo (([string]$runner.probe_payload_path).Replace('/', [IO.Path]::DirectorySeparatorChar))
        Assert-M0Platform (Test-Path -LiteralPath $payloadPath -PathType Leaf) "payload_missing:$($runner.platform)"
        $payloadText = Get-Content -Raw -LiteralPath $payloadPath
        foreach ($token in @($runner.probe_payload_tokens)) {
            Assert-M0Platform ($payloadText.Contains([string]$token)) "payload_token_missing:$($runner.platform):$token"
        }
    }
    if ($runner.PSObject.Properties.Name -contains 'child_payload_path') {
        $childPath = Join-Path $repo (([string]$runner.child_payload_path).Replace('/', [IO.Path]::DirectorySeparatorChar))
        Assert-M0Platform (Test-Path -LiteralPath $childPath -PathType Leaf) "child_payload_missing:$($runner.platform)"
        $childText = Get-Content -Raw -LiteralPath $childPath
        foreach ($token in @($runner.child_payload_tokens)) {
            Assert-M0Platform ($childText.Contains([string]$token)) "child_payload_token_missing:$($runner.platform):$token"
        }
    }
}

Write-Output 'v0.20.0 M0 platform runner source contract status=PASS runners=3'
