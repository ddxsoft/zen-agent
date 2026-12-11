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
$target = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
if (-not $OutputDir) {
    $runId = [Guid]::NewGuid().ToString('N')
    $OutputDir = Join-Path $target "v0272-research-$($Mode.ToLowerInvariant())-$runId"
}
$output = if ([IO.Path]::IsPathRooted($OutputDir)) {
    [IO.Path]::GetFullPath($OutputDir)
} else {
    [IO.Path]::GetFullPath((Join-Path $repo $OutputDir))
}
$targetPrefix = $target + [IO.Path]::DirectorySeparatorChar
if (-not $output.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'OutputDir must be a new directory under the repository target directory.'
}
if (Test-Path -LiteralPath $output) {
    throw 'OutputDir already exists. Use a new directory for each run.'
}
$parent = Split-Path -Parent $output
while ($parent.StartsWith($target, [StringComparison]::OrdinalIgnoreCase)) {
    $item = Get-Item -LiteralPath $parent -ErrorAction SilentlyContinue
    if ($item -and ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) {
        throw 'OutputDir must not go through a filesystem junction or symbolic link.'
    }
    if ($parent -eq $target) { break }
    $parent = Split-Path -Parent $parent
}
[void](New-Item -ItemType Directory -Path $output)

Push-Location -LiteralPath $repo
$savedEnv = @{}
try {
    $revision = (& git rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'Could not establish the source revision.' }
    $candidateDiff = (& git -c core.safecrlf=false diff --binary HEAD) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the candidate diff.' }
    $candidateFiles = @(& git -c core.quotepath=false ls-files --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { throw 'Could not read the candidate untracked files.' }
    [Array]::Sort($candidateFiles, [StringComparer]::Ordinal)
    $candidateHashes = foreach ($candidateFile in $candidateFiles) {
        $fileHash = (Get-FileHash -LiteralPath (Join-Path $repo $candidateFile) -Algorithm SHA256).Hash.ToLowerInvariant()
        "$candidateFile=$fileHash"
    }
    $candidateBytes = [Text.Encoding]::UTF8.GetBytes($candidateDiff + "`n" + ($candidateHashes -join "`n"))
    $sha256 = [Security.Cryptography.SHA256]::Create()
    try {
        $worktreeDigest = [BitConverter]::ToString($sha256.ComputeHash($candidateBytes)).Replace('-', '').ToLowerInvariant()
    } finally { $sha256.Dispose() }
    if ($Mode -eq 'Live') {
        $reason = 'The Live runner has no qualified model, provider agreement, or enforceable aggregate budget.'
        if (-not $EnablePaidRequests -or $MaxRunBudgetUnits -le 0) {
            $reason = 'Live requires -EnablePaidRequests and a positive -MaxRunBudgetUnits.'
        }
        $fixtureDigests = @{}
        foreach ($name in 'manifest', 'dev', 'holdout') {
            $fixture = Join-Path $repo "bins/zen-agent-service/tests/fixtures/v0272_research/$name.json"
            $fixtureDigests[$name] = (Get-FileHash -LiteralPath $fixture -Algorithm SHA256).Hash.ToLowerInvariant()
        }
        @{
            mode = 'Live'; revision = $revision; worktree_digest = $worktreeDigest; fixture_digests = $fixtureDigests
            sample_count = 24; run_count = 0; model = $null; config_digest = $null
            max_run_budget_units = $MaxRunBudgetUnits
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'manifest.json') -Encoding utf8
        [IO.File]::WriteAllText((Join-Path $output 'cases.jsonl'), '')
        @{
            status = 'BLOCKED'; reason = $reason; provider_requests = 0
            paid_use = $false; provider_reported_credits = $null
        } | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $output 'summary.json') -Encoding utf8
        Write-Warning "$reason Artifacts: $output"
        exit 2
    }

    $fixtureTemp = Join-Path $output 'fixture-temp'
    [void](New-Item -ItemType Directory -Path $fixtureTemp)
    $variables = @{
        ZEN_V0272_RESEARCH_EVAL_OUTPUT = $output
        ZEN_V0272_RESEARCH_EVAL_REVISION = $revision
        ZEN_V0272_RESEARCH_EVAL_WORKTREE_DIGEST = $worktreeDigest
        TEMP = $fixtureTemp
        TMP = $fixtureTemp
    }
    foreach ($name in $variables.Keys) {
        $savedEnv[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
        [Environment]::SetEnvironmentVariable($name, $variables[$name], 'Process')
    }
    & cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --test v0272_research_eval replay_web_research_corpus -- --ignored --exact --nocapture
    if ($LASTEXITCODE -ne 0) { throw "Research replay failed. Output: $output" }
    Write-Output $output
}
finally {
    foreach ($name in $savedEnv.Keys) {
        [Environment]::SetEnvironmentVariable($name, $savedEnv[$name], 'Process')
    }
    Pop-Location
}
