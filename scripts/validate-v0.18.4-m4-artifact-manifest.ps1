# Build and hash the exact v0.18.4 four-binary release set for M4.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.4-m4/artifact-manifest.json',
    [string]$StageDir = 'target/v0.18.4-m4/release-bin'
)

$ErrorActionPreference = 'Stop'
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'

$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$resolvedStage = [System.IO.Path]::GetFullPath($StageDir, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}
if (-not $resolvedStage.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'stage dir must remain inside the workspace'
}

$allowedNames = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
$forbiddenNames = @(
    'zen-agent-cli.exe'
    'zen-agent-tui.exe'
    'zen-m3-next-rehearsal.exe'
    'zen-agent-tui-terminal-restore-probe.exe'
)
# Bare names without extension also appear in contracts / cross-platform notes.
$null = @(
    'zen-agent-service'
    'zen'
    'zen-agent-acp'
    'zen-agent-channeld'
    'zen-agent-cli'
    'zen-agent-tui'
    'zen-m3-next-rehearsal'
    'zen-agent-tui-terminal-restore-probe'
)

function Assert-CleanExactHead {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $CandidateSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$CandidateSha"
    }
    if (@(& git -C $workspaceRoot status --short).Count -ne 0) {
        throw 'workspace must be clean before M4 artifact manifest'
    }
}

function Assert-MetadataForbids {
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'test-v0.18.4-m2-artifact-contract.ps1')
    if ($LASTEXITCODE -ne 0) {
        throw 'M2 artifact metadata contract failed'
    }
}

function Write-Evidence([string]$Status, [object[]]$Allowed, [string[]]$ForbiddenPresent, [string]$Reason) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $payload = [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m4-artifact-manifest'
        status = $Status
        candidate_sha = $CandidateSha
        artifact_version = '0.18.4'
        stage_dir = $resolvedStage
        reason = $Reason
        allowed = @($Allowed)
        forbidden_present = @($ForbiddenPresent)
        completed_utc = [DateTime]::UtcNow.ToString('o')
    }
    $payload | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
    $resolvedEvidence
}

Assert-CleanExactHead
Assert-MetadataForbids

try {
    if (Test-Path -LiteralPath $resolvedStage) {
        Remove-Item -LiteralPath $resolvedStage -Recurse -Force
    }
    New-Item -ItemType Directory -Path $resolvedStage -Force | Out-Null

    Write-Host '[M4 artifact] cargo build --release -p zen-agent-service -p zen-agent-cli -p zen-agent-acp -p zen-agent-channeld'
    & cargo build --release -p zen-agent-service -p zen-agent-cli -p zen-agent-acp -p zen-agent-channeld
    if ($LASTEXITCODE -ne 0) {
        throw 'release binary build failed'
    }

    $releaseDir = Join-Path $env:CARGO_TARGET_DIR 'release'
    $sourceMap = @{
        'zen-agent-service.exe' = Join-Path $releaseDir 'zen-agent-service.exe'
        'zen.exe' = Join-Path $releaseDir 'zen.exe'
        'zen-agent-acp.exe' = Join-Path $releaseDir 'zen-agent-acp.exe'
        'zen-agent-channeld.exe' = Join-Path $releaseDir 'zen-agent-channeld.exe'
    }

    $allowed = [System.Collections.Generic.List[object]]::new()
    foreach ($name in $allowedNames) {
        $src = $sourceMap[$name]
        if (-not (Test-Path -LiteralPath $src -PathType Leaf)) {
            throw "allowed release binary missing after build: $name"
        }
        $dest = Join-Path $resolvedStage $name
        Copy-Item -LiteralPath $src -Destination $dest -Force
        $hash = (Get-FileHash -Algorithm SHA256 -LiteralPath $dest).Hash
        $allowed.Add([ordered]@{
                name = $name
                sha256 = $hash
                source_sha = $CandidateSha
                artifact_version = '0.18.4'
            })
    }

    # Only the staged release-bin set is the shippable surface. Cargo metadata forbids
    # retired release targets; leftover files under target/release from older builds are ignored.
    $forbiddenPresent = [System.Collections.Generic.List[string]]::new()
    foreach ($name in $forbiddenNames) {
        $staged = Join-Path $resolvedStage $name
        if (Test-Path -LiteralPath $staged -PathType Leaf) {
            $forbiddenPresent.Add($name)
        }
    }

    if ($forbiddenPresent.Count -ne 0) {
        throw "forbidden binaries present: $($forbiddenPresent -join ',')"
    }

    $stagedNames = @(Get-ChildItem -LiteralPath $resolvedStage -File | Select-Object -ExpandProperty Name | Sort-Object)
    if (($stagedNames -join ',') -ne (($allowedNames | Sort-Object) -join ',')) {
        throw "staged release set mismatch: $($stagedNames -join ',')"
    }

    $path = Write-Evidence 'PASS' $allowed.ToArray() @() 'exact four-binary allowlist hashed'
    Write-Host 'M4 artifact manifest PASS'
    Write-Host "Wrote $path"
}
catch {
    $path = Write-Evidence 'FAIL' @() @() $_.Exception.Message
    Write-Host "M4 artifact manifest FAIL: $($_.Exception.Message)"
    Write-Host "Wrote $path"
    throw
}
