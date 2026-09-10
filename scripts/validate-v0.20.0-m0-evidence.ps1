[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][string]$DockerWindowsPath,
    [Parameter(Mandatory)][string]$DockerLinuxPath,
    [Parameter(Mandatory)][string]$WindowsNativePath,
    [Parameter(Mandatory)][string]$LinuxNativePath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$contract = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'fixtures/v0200-m0-platform-feasibility-contract.json') | ConvertFrom-Json

function Assert-M0Evidence([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m0.evidence.$Reason" }
}

function Resolve-InputPath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $repo $Path))
}

function Assert-ExactFields($Object, [string[]]$Allowed, [string]$Label) {
    $actual = @($Object.PSObject.Properties.Name | Sort-Object)
    $expected = @($Allowed | Sort-Object)
    Assert-M0Evidence (($actual -join "`n") -eq ($expected -join "`n")) "unknown_or_missing_fields:$Label"
}

function Get-RequiredScenarios([string]$Platform) {
    $record = @($contract.runners | Where-Object { $_.platform -eq $Platform })
    Assert-M0Evidence ($record.Count -eq 1) "contract_platform:$Platform"
    return @($record[0].required_scenarios)
}

function Read-Evidence([string]$Path, [string]$ExpectedPlatform, [string]$ExpectedHost) {
    $resolved = Resolve-InputPath $Path
    Assert-M0Evidence (Test-Path -LiteralPath $resolved -PathType Leaf) "file_missing:$ExpectedPlatform"
    $raw = Get-Content -Raw -LiteralPath $resolved
    $doc = $raw | ConvertFrom-Json
    Assert-ExactFields $doc @('schema_revision','platform','status','candidate_sha','dirty_paths','runner','mechanism','scenarios','cleanup','blocked_reason') $ExpectedPlatform
    Assert-M0Evidence ($doc.schema_revision -eq 'v0.20.0-m0-feasibility-v1') "schema_revision:$ExpectedPlatform"
    Assert-M0Evidence ($doc.platform -eq $ExpectedPlatform) "platform:$ExpectedPlatform"
    Assert-M0Evidence ($doc.status -in @('PASS','BLOCKED')) "status:$ExpectedPlatform"
    Assert-M0Evidence ($doc.candidate_sha -ceq $CandidateSha) "candidate_sha:$ExpectedPlatform"
    Assert-ExactFields $doc.runner @('os','os_build_or_kernel','architecture','identity','toolchain') "runner:$ExpectedPlatform"
    Assert-ExactFields $doc.mechanism @('filesystem','network','process','resources') "mechanism:$ExpectedPlatform"
    Assert-ExactFields $doc.cleanup @('status','remaining_artifacts') "cleanup:$ExpectedPlatform"
    Assert-M0Evidence (-not [string]::IsNullOrWhiteSpace([string]$doc.runner.identity)) "runner_identity:$ExpectedPlatform"
    Assert-M0Evidence ([string]$doc.runner.os -match $ExpectedHost) "host_os:${ExpectedPlatform}:$ExpectedHost"

    $required = Get-RequiredScenarios $ExpectedPlatform
    $ids = @($doc.scenarios | ForEach-Object { [string]$_.id })
    Assert-M0Evidence ($ids.Count -eq (@($ids | Select-Object -Unique).Count)) "duplicate_scenario:$ExpectedPlatform"
    Assert-M0Evidence ((@($ids | Sort-Object) -join "`n") -eq (@($required | Sort-Object) -join "`n")) "scenario_set:$ExpectedPlatform"
    foreach ($scenario in @($doc.scenarios)) {
        Assert-ExactFields $scenario @('id','outcome','exit_code','started_at','finished_at','raw_output_sha256') "scenario:${ExpectedPlatform}:$($scenario.id)"
        Assert-M0Evidence ($scenario.outcome -in @('PASS','BLOCKED')) "scenario_outcome:${ExpectedPlatform}:$($scenario.id)"
        Assert-M0Evidence ([string]$scenario.raw_output_sha256 -match '^[0-9a-f]{64}$') "raw_digest:${ExpectedPlatform}:$($scenario.id)"
        $start = [datetimeoffset]::Parse([string]$scenario.started_at)
        $finish = [datetimeoffset]::Parse([string]$scenario.finished_at)
        Assert-M0Evidence ($finish -ge $start) "scenario_time:${ExpectedPlatform}:$($scenario.id)"
    }

    if ($doc.status -eq 'PASS') {
        Assert-M0Evidence (@($doc.dirty_paths).Count -eq 0) "pass_dirty:$ExpectedPlatform"
        Assert-M0Evidence ($doc.cleanup.status -eq 'PASS' -and @($doc.cleanup.remaining_artifacts).Count -eq 0) "pass_cleanup:$ExpectedPlatform"
        Assert-M0Evidence (@($doc.scenarios | Where-Object { $_.outcome -ne 'PASS' }).Count -eq 0) "pass_scenario:$ExpectedPlatform"
        Assert-M0Evidence ($doc.runner.identity -ne 'unprotected-local-runner') "unprotected_runner:$ExpectedPlatform"
        $provenancePath = "$resolved.provenance.json"
        Assert-M0Evidence (Test-Path -LiteralPath $provenancePath -PathType Leaf) "provenance_missing:$ExpectedPlatform"
        $provenance = Get-Content -Raw -LiteralPath $provenancePath | ConvertFrom-Json
        Assert-M0Evidence ($provenance.protected -eq $true -and $provenance.candidate_sha -ceq $CandidateSha) "provenance_binding:$ExpectedPlatform"
        $digest = (Get-FileHash -LiteralPath $resolved -Algorithm SHA256).Hash.ToLowerInvariant()
        Assert-M0Evidence ($provenance.evidence_sha256 -ceq $digest) "provenance_digest:$ExpectedPlatform"
    } else {
        Assert-M0Evidence (-not [string]::IsNullOrWhiteSpace([string]$doc.blocked_reason)) "blocked_reason:$ExpectedPlatform"
        Assert-M0Evidence (([string]$doc.blocked_reason).Length -le 512) "blocked_reason_length:$ExpectedPlatform"
    }
    return $doc
}

$dockerWindows = Read-Evidence $DockerWindowsPath 'docker' 'Windows'
$dockerLinux = Read-Evidence $DockerLinuxPath 'docker' 'Linux'
$windowsNative = Read-Evidence $WindowsNativePath 'windows_native' 'Windows'
$linuxNative = Read-Evidence $LinuxNativePath 'linux_native' 'Linux'

$all = @($dockerWindows,$dockerLinux,$windowsNative,$linuxNative)
$status = if (@($all | Where-Object { $_.status -ne 'PASS' }).Count -eq 0) { 'PASS' } else { 'BLOCKED' }
Write-Output "v0.20.0 M0 evidence status=$status candidate_sha=$CandidateSha"
if ($status -ne 'PASS') { exit 2 }
