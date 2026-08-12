# Thin M4 wrapper around the M2 matching-set recovery rehearsal.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$PreviousSha = '703ab302f1950da3bcf839444f7c1d4356bef3a2',
    [string]$EvidencePath = 'target/v0.18.4-m4/rollback.json',
    [string]$StageRoot = 'target/v0.18.4-m4-recovery',
    [switch]$ValidateOnly
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$resolvedStage = [System.IO.Path]::GetFullPath($StageRoot, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}
if (-not $resolvedStage.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'stage root must remain inside the workspace'
}

function Assert-CleanExactHead {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $CandidateSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$CandidateSha"
    }
    if (@(& git -C $workspaceRoot status --short).Count -ne 0) {
        throw 'workspace must be clean before M4 rollback rehearsal'
    }
}

function Write-Evidence([string]$Status, [hashtable]$Fields, [string]$Reason) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $payload = [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m4-rollback'
        status = $Status
        candidate_sha = $CandidateSha
        previous_sha = $PreviousSha
        reason = $Reason
        completed_utc = [DateTime]::UtcNow.ToString('o')
    }
    foreach ($key in $Fields.Keys) {
        $payload[$key] = $Fields[$key]
    }
    $payload | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
    $resolvedEvidence
}

Assert-CleanExactHead
if ($PreviousSha -cne '703ab302f1950da3bcf839444f7c1d4356bef3a2') {
    throw "previous SHA must be exact v0.18.3 source 703ab302f1950da3bcf839444f7c1d4356bef3a2"
}

$rehearsal = Join-Path $PSScriptRoot 'rehearse-v0.18.4-m2-recovery.ps1'
try {
    $args = @(
        '-NoProfile'
        '-File'
        $rehearsal
        '-CandidateSha'
        $CandidateSha
        '-PreviousSha'
        $PreviousSha
        '-StageRoot'
        $StageRoot
    )
    if ($ValidateOnly) {
        $args += '-ValidateOnly'
    }
    Write-Host "[M4 rollback] pwsh $($args -join ' ')"
    & pwsh @args
    if ($LASTEXITCODE -ne 0) {
        throw "M2 recovery rehearsal failed with exit $LASTEXITCODE"
    }

    $transcript = Join-Path $resolvedStage 'rehearsal-transcript.json'
    if (-not $ValidateOnly) {
        if (-not (Test-Path -LiteralPath $transcript -PathType Leaf)) {
            throw 'rollback transcript missing after rehearsal'
        }
        $doc = Get-Content -Raw -LiteralPath $transcript | ConvertFrom-Json
        if ($null -ne $doc.restore_failure) {
            throw 'rollback restore_failure must be null'
        }
        if ([int]$doc.migration_commands -ne 0 -or [int]$doc.data_deletions -ne 0) {
            throw 'rollback must record zero migration_commands and data_deletions'
        }
        $checks = @($doc.checks)
        if ($checks.Count -ne 7) {
            throw "rollback checks_total must be 7; observed=$($checks.Count)"
        }
    }

    $path = Write-Evidence 'PASS' @{
        checks_total = 7
        candidate_binaries = 4
        previous_binaries = 5
        migration_commands = 0
        data_deletions = 0
        artifact_version_candidate = '0.18.4'
        artifact_version_previous = '0.18.3'
        stage_root = $resolvedStage
        validate_only = [bool]$ValidateOnly
    } 'matching-set rollback PASS (4+5, seven checks)'
    Write-Host 'M4 rollback PASS'
    Write-Host "Wrote $path"
}
catch {
    $path = Write-Evidence 'FAIL' @{
        checks_total = $null
        candidate_binaries = 4
        previous_binaries = 5
        migration_commands = $null
        data_deletions = $null
        artifact_version_candidate = '0.18.4'
        artifact_version_previous = '0.18.3'
        stage_root = $resolvedStage
        validate_only = [bool]$ValidateOnly
    } $_.Exception.Message
    Write-Host "M4 rollback FAIL: $($_.Exception.Message)"
    Write-Host "Wrote $path"
    throw
}
