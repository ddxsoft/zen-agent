[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$checker = Join-Path $PSScriptRoot 'check-workspace-format.ps1'
$global:formatContractCalls = [Collections.Generic.List[object]]::new()
$global:formatContractMetadataExit = 0
$global:formatContractFormatExit = 0

# Command doubles isolate subprocess orchestration; the production checker is
# executed unchanged. The real four-package rustfmt check is a separate test.
function cargo {
    if (($args -join ' ') -ne 'metadata --no-deps --format-version 1') {
        throw "unexpected Cargo invocation: $($args -join ' ')"
    }
    $global:LASTEXITCODE = $global:formatContractMetadataExit
    $global:formatContractMetadataJson
}

function rustfmt {
    $global:formatContractCalls.Add(@($args))
    $global:LASTEXITCODE = $global:formatContractFormatExit
}

function New-FormatMetadata([int]$RootCount = 17) {
    $targets = @(
        for ($index = 0; $index -lt $RootCount; $index++) {
            @{ src_path = ('C:\fixture workspace\target-{0:d2}.rs' -f $index) }
        }
    )
    if ($RootCount -gt 0) { $targets += $targets[0] }
    @{
        workspace_members = @('fixture-a', 'fixture-b')
        packages = @(
            @{ id = 'fixture-a'; name = 'fixture-a'; edition = '2021'; targets = $targets },
            @{ id = 'fixture-b'; name = 'fixture-b'; edition = '2018'; targets = @(@{ src_path = 'C:\fixture workspace\other.rs' }) },
            @{ id = 'dependency'; name = 'dependency'; edition = '2015'; targets = @(@{ src_path = 'C:\excluded.rs' }) }
        )
    }
}

function Assert-FormatContract([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "format.contract.$Reason" }
}

function Invoke-FormatChecker([string[]]$Selection = @()) {
    $global:formatContractCalls.Clear()
    $before = (Get-Location).Path
    $failure = $null
    try {
        if ($Selection.Count -eq 0) { & $checker 6>$null }
        else { & $checker -Package $Selection 6>$null }
    } catch { $failure = $_.Exception.Message }
    Assert-FormatContract ((Get-Location).Path -eq $before) 'location_not_restored'
    $failure
}

$metadata = New-FormatMetadata
$global:formatContractMetadataJson = $metadata | ConvertTo-Json -Depth 8
$failure = Invoke-FormatChecker @('fixture-a')
Assert-FormatContract ($null -eq $failure) "batching_failed:$failure"
Assert-FormatContract ($global:formatContractCalls.Count -eq 3) 'batch_count'
$actualRoots = @()
for ($index = 0; $index -lt 3; $index++) {
    $call = $global:formatContractCalls[$index]
    Assert-FormatContract (($call[0..2] -join ' ') -eq '--edition 2021 --check') 'edition_or_check_flag'
    $roots = @($call | Select-Object -Skip 3)
    Assert-FormatContract ($roots.Count -eq @(8, 8, 1)[$index]) 'batch_limit'
    $actualRoots += $roots
}
$expectedRoots = @($metadata.packages[0].targets.src_path | Sort-Object -Unique)
Assert-FormatContract (($actualRoots -join '|') -eq ($expectedRoots -join '|')) 'root_coverage_or_argument_splitting'

$failure = Invoke-FormatChecker
Assert-FormatContract ($null -eq $failure) 'default_workspace_scope'
Assert-FormatContract ($global:formatContractCalls.Count -eq 4) 'workspace_members_only'
Assert-FormatContract (($global:formatContractCalls[3][0..2] -join ' ') -eq '--edition 2018 --check') 'per_package_edition'

$failure = Invoke-FormatChecker @('fixture-a,fixture-b')
Assert-FormatContract ($null -eq $failure -and $global:formatContractCalls.Count -eq 4) 'comma_selection'

$failure = Invoke-FormatChecker @('missing')
Assert-FormatContract ($failure -like '*unknown workspace package*' -and $global:formatContractCalls.Count -eq 0) 'unknown_package_not_rejected'

$global:formatContractFormatExit = 1
$failure = Invoke-FormatChecker @('fixture-a')
Assert-FormatContract ($failure -like '*rustfmt failed*exit code 1*' -and $global:formatContractCalls.Count -eq 1) 'format_failure_not_stopped'
$global:formatContractFormatExit = 0

$global:formatContractMetadataExit = 7
$global:formatContractMetadataJson = 'invalid JSON'
$failure = Invoke-FormatChecker
Assert-FormatContract ($failure -like '*cargo metadata failed*exit code 7*' -and $global:formatContractCalls.Count -eq 0) 'metadata_exit_before_parse'
$global:formatContractMetadataExit = 0
$failure = Invoke-FormatChecker
Assert-FormatContract ($null -ne $failure -and $global:formatContractCalls.Count -eq 0) 'malformed_metadata_not_rejected'

$metadata = New-FormatMetadata
$metadata.workspace_members = @()
$global:formatContractMetadataJson = $metadata | ConvertTo-Json -Depth 8
$failure = Invoke-FormatChecker
Assert-FormatContract ($failure -like '*no workspace packages*' -and $global:formatContractCalls.Count -eq 0) 'empty_discovery_not_rejected'

$metadata = New-FormatMetadata 0
$global:formatContractMetadataJson = $metadata | ConvertTo-Json -Depth 8
$failure = Invoke-FormatChecker @('fixture-a')
Assert-FormatContract ($failure -like '*no Rust target roots*' -and $global:formatContractCalls.Count -eq 0) 'empty_roots_not_rejected'

$metadata = New-FormatMetadata
$metadata.packages[0].edition = 'unknown'
$global:formatContractMetadataJson = $metadata | ConvertTo-Json -Depth 8
$failure = Invoke-FormatChecker @('fixture-a')
Assert-FormatContract ($failure -like '*unsupported Rust edition*' -and $global:formatContractCalls.Count -eq 0) 'invalid_edition_not_rejected'

Write-Output 'Workspace format runner contract: PASS (10 scenarios, location restoration checked for every invocation)'
