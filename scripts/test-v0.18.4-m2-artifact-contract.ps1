[CmdletBinding()]
param(
    [string]$MetadataPath
)

$ErrorActionPreference = 'Stop'

function Stop-Contract([string]$Message) {
    [Console]::Error.WriteLine($Message)
    exit 1
}

if ([string]::IsNullOrWhiteSpace($MetadataPath)) {
    $raw = cargo metadata --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) {
        Stop-Contract 'cargo metadata failed'
    }
} else {
    if (-not (Test-Path -LiteralPath $MetadataPath -PathType Leaf)) {
        Stop-Contract "metadata path missing: $MetadataPath"
    }
    $raw = Get-Content -Raw -LiteralPath $MetadataPath
}

$metadata = $raw | ConvertFrom-Json
$cli = $metadata.packages | Where-Object name -eq 'zen-agent-cli'
$tui = $metadata.packages | Where-Object name -eq 'zen-agent-tui'
if ($null -eq $cli -or $null -eq $tui) {
    Stop-Contract 'required package metadata missing'
}

$cliBins = @($cli.targets | Where-Object { @($_.kind) -contains 'bin' })
$tuiBins = @($tui.targets | Where-Object { @($_.kind) -contains 'bin' })
$forbidden = @(
    $cliBins + $tuiBins |
        Where-Object name -in @('zen-agent-cli', 'zen-agent-tui', 'zen-m3-next-rehearsal')
)
if ($forbidden.Count -ne 0) {
    Stop-Contract "forbidden binary target: $(@($forbidden.name) -join ',')"
}

if (($cliBins.name -join ',') -ne 'zen') {
    Stop-Contract "CLI release binary set mismatch: $(@($cliBins.name) -join ',')"
}

$probe = $tuiBins | Where-Object name -eq 'zen-agent-tui-terminal-restore-probe'
if ($null -eq $probe) {
    Stop-Contract 'terminal restore probe target missing'
}
if (@($probe.'required-features') -notcontains 'test-helpers') {
    Stop-Contract 'terminal restore probe is not gated by test-helpers'
}
$tuiReleaseBins = @($tuiBins | Where-Object { @($_.'required-features') -notcontains 'test-helpers' })
if ($tuiReleaseBins.Count -ne 0) {
    Stop-Contract "TUI release binary target remains: $(@($tuiReleaseBins.name) -join ',')"
}

Write-Output 'M2_ARTIFACT_CONTRACT_PASS release_terminal_client=zen probe=test-helpers'
