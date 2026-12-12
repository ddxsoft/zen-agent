[CmdletBinding()]
param(
    [ValidateSet('Replay', 'Live')]
    [string]$Mode = 'Replay',
    [string]$OutputDir,
    [switch]$EnablePaidRequests,
    [ValidateRange(0, 10000)]
    [int]$MaxRunBudgetUnits = 0
)

$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$target = Join-Path $repo 'target'
if (-not $OutputDir) {
    $runId = [Guid]::NewGuid().ToString('N')
    $OutputDir = Join-Path $target "v0274-research-$($Mode.ToLowerInvariant())-$runId"
}
$output = if ([IO.Path]::IsPathRooted($OutputDir)) {
    [IO.Path]::GetFullPath($OutputDir)
} else {
    [IO.Path]::GetFullPath((Join-Path $repo $OutputDir))
}
if (-not $output.StartsWith($target + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'OutputDir must be a new directory under the repository target directory.'
}
if (Test-Path -LiteralPath $output) {
    throw 'OutputDir already exists. Use a new directory for each run.'
}
for ($parent = Split-Path -Parent $output; ; $parent = Split-Path -Parent $parent) {
    $item = Get-Item -LiteralPath $parent -ErrorAction SilentlyContinue
    if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'OutputDir must not go through a filesystem junction or symbolic link.'
    }
    if ($parent -eq $repo) { break }
}
[void](New-Item -ItemType Directory -Path $output)

Push-Location -LiteralPath $repo
$savedEnv = @{}
$scratch = $null
$replayArtifacts = 'manifest.json', 'cases.jsonl', 'summary.json'
try {
    $revision = (& git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Could not establish the source revision.' }
    $trackedDiff = (& git -c core.safecrlf=false diff --binary HEAD) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the working tree diff.' }
    $untrackedFiles = @(& git -c core.quotepath=false ls-files --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { throw 'Could not list untracked files.' }
    [Array]::Sort($untrackedFiles, [StringComparer]::Ordinal)
    $untrackedHashes = foreach ($file in $untrackedFiles) {
        $hash = (Get-FileHash -LiteralPath (Join-Path $repo $file) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$file=$hash"
    }
    $candidate = [Text.Encoding]::UTF8.GetBytes($trackedDiff + "`n" + ($untrackedHashes -join "`n"))
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $worktreeDigest = [BitConverter]::ToString($sha256.ComputeHash($candidate)).Replace('-', '').ToLowerInvariant()
    } finally { $sha256.Dispose() }

    if ($Mode -eq 'Live') {
        $reason = 'Live requires a qualified model route and provider with an enforceable aggregate budget.'
        if (-not $EnablePaidRequests -or $MaxRunBudgetUnits -le 0) {
            $reason = 'Live requires -EnablePaidRequests and a positive -MaxRunBudgetUnits.'
        }
        @{
            mode = 'Live'; revision = $revision; worktree_digest = $worktreeDigest
            run_count = 0; max_run_budget_units = $MaxRunBudgetUnits
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'manifest.json') -Encoding utf8
        [IO.File]::WriteAllText((Join-Path $output 'cases.jsonl'), '')
        @{
            status = 'BLOCKED'; reason = $reason; provider_requests = 0; paid_use = $false
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'summary.json') -Encoding utf8
        Write-Warning "$reason Artifacts are in $output"
        exit 2
    }

    $scratch = Join-Path ([IO.Path]::GetTempPath()) ("v0274-research-" + [Guid]::NewGuid().ToString('N'))
    [void](New-Item -ItemType Directory -Path $scratch)
    $variables = @{
        ZEN_V0274_RESEARCH_EVAL_OUTPUT = $scratch
        ZEN_V0274_RESEARCH_EVAL_REVISION = $revision
        ZEN_V0274_RESEARCH_EVAL_WORKTREE_DIGEST = $worktreeDigest
    }
    foreach ($name in $variables.Keys) {
        $savedEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $variables[$name], 'Process')
    }

    $features = 'edition-personal,edition-team'
    & cargo test --locked -p zen-agent-service --no-default-features --features $features --test v0274_research_eval replay_matched_research_corpus -- --ignored --exact --nocapture
    $replayExit = $LASTEXITCODE
    foreach ($artifact in $replayArtifacts) {
        $source = Join-Path $scratch $artifact
        if (Test-Path -LiteralPath $source -PathType Leaf) {
            Copy-Item -LiteralPath $source -Destination (Join-Path $output $artifact)
        }
    }
    if ($replayExit -ne 0) { throw "Research replay failed. Output is in $output" }

    & cargo test --locked -p zen-agent-service --no-default-features --features $features --test v0274_parallel_research --test v0273_failure_injection
    $productExit = $LASTEXITCODE
    & cargo test --locked -p zen-agent-adapters -p zen-agent-app --features web-test-fixture --test v0274_resume
    $resumeExit = $LASTEXITCODE
    @{
        status = if ($productExit -eq 0 -and $resumeExit -eq 0) { 'PASS' } else { 'FAIL' }
        product_revocation_and_failure_exit_code = $productExit
        durable_restart_and_delivery_exit_code = $resumeExit
    } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'faults.json') -Encoding utf8
    if ($productExit -ne 0 -or $resumeExit -ne 0) {
        throw "Research fault regression failed. Output is in $output"
    }
    Write-Output $output
}
finally {
    foreach ($name in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnv[$name], 'Process')
    }
    if ($scratch -and (Test-Path -LiteralPath $scratch -PathType Container)) {
        foreach ($artifact in $replayArtifacts) {
            $temporary = Join-Path $scratch $artifact
            if (Test-Path -LiteralPath $temporary -PathType Leaf) {
                Remove-Item -LiteralPath $temporary
            }
        }
        if (-not (Get-ChildItem -LiteralPath $scratch -Force | Select-Object -First 1)) {
            Remove-Item -LiteralPath $scratch
        }
    }
    Pop-Location
}
