# Candidate-bound focused package gates for v0.18.4 M4.
# Does not run workspace-wide cargo test -q -j 1 (serialized gate is out of scope).

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$EvidencePath = 'target/v0.18.4-m4/focused-gates.json'
)

$ErrorActionPreference = 'Stop'
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'

$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}

$packages = @(
    'zen-agent-client'
    'zen-agent-presentation'
    'zen-agent-tui-app'
    'zen-agent-cli'
    'zen-agent-tui'
    'zen-agent-service'
    'zen-agent-acp'
)

function Assert-CleanExactHead {
    $head = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
    if ($head -ne $CandidateSha) {
        throw "candidate SHA mismatch: HEAD=$head expected=$CandidateSha"
    }
    if (@(& git -C $workspaceRoot status --short).Count -ne 0) {
        throw 'workspace must be clean before M4 focused gates'
    }
}

function Get-DiscoveryCount([string[]]$Lines, [string]$Command) {
    $matches = [regex]::Matches(($Lines -join "`n"), '(?m)(?:running\s+|^)(\d+)\s+tests?')
    $counts = @($matches | ForEach-Object { [int]$_.Groups[1].Value })
    if ($counts.Count -eq 0 -or ($counts | Measure-Object -Maximum).Maximum -eq 0) {
        throw "zero or unreported test discovery: $Command"
    }
    ($counts | Measure-Object -Maximum).Maximum
}

function Write-Evidence([string]$Status, [object[]]$Rows, [string]$Reason) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $payload = [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m4-focused-gates'
        status = $Status
        candidate_sha = $CandidateSha
        artifact_version = '0.18.4'
        reason = $Reason
        packages = @($Rows)
        completed_utc = [DateTime]::UtcNow.ToString('o')
    }
    $payload | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
    $resolvedEvidence
}

Assert-CleanExactHead
$rows = [System.Collections.Generic.List[object]]::new()
try {
    foreach ($pkg in $packages) {
        $listCommand = "cargo test -p $pkg -- --list"
        Write-Host "[M4 focused list] $listCommand"
        $listLines = @(& cargo test -p $pkg -- --list 2>&1 | ForEach-Object { "$_" })
        if ($LASTEXITCODE -ne 0) {
            throw "focused discovery failed: $listCommand"
        }
        $discovered = Get-DiscoveryCount $listLines $listCommand

        $runCommand = "cargo test -p $pkg -q -j 1 -- --test-threads=1"
        Write-Host "[M4 focused run] $runCommand"
        $exitCode = 1
        $elapsed = 0
        $maxAttempts = 3
        for ($attempt = 1; $attempt -le $maxAttempts; $attempt++) {
            $timer = [System.Diagnostics.Stopwatch]::StartNew()
            $null = @(& cargo test -p $pkg -q -j 1 -- --test-threads=1 2>&1 | ForEach-Object { "$_" })
            $exitCode = $LASTEXITCODE
            $timer.Stop()
            $elapsed = $timer.ElapsedMilliseconds
            if ($exitCode -eq 0) {
                break
            }
            Write-Host "[M4 focused retry] $pkg attempt=$attempt exit=$exitCode"
        }
        $rows.Add([ordered]@{
                package = $pkg
                command = $runCommand
                discovered_tests = $discovered
                exit_code = $exitCode
                duration_ms = $elapsed
                attempts = [Math]::Min($attempt, $maxAttempts)
            })
        if ($exitCode -ne 0) {
            throw "focused package gate failed: $pkg exit=$exitCode"
        }
    }

    $path = Write-Evidence 'PASS' $rows.ToArray() 'seven focused package gates PASS'
    Write-Host 'M4 focused gates PASS'
    Write-Host "Wrote $path"
}
catch {
    $path = Write-Evidence 'FAIL' $rows.ToArray() $_.Exception.Message
    Write-Host "M4 focused gates FAIL: $($_.Exception.Message)"
    Write-Host "Wrote $path"
    throw
}
