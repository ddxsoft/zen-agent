[CmdletBinding()]
param([string]$EvidenceRoot = 'target/v0.18.4-m2-negative-validation')

$ErrorActionPreference = 'Stop'
$workspace = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceBase = [System.IO.Path]::GetFullPath($EvidenceRoot, $workspace)
$evidence = Join-Path $evidenceBase "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
$validator = Join-Path $PSScriptRoot 'rehearse-v0.18.4-m2-recovery.ps1'
$candidateSha = (@(& git -C $workspace rev-parse HEAD) -join '').Trim()
$previousSha = '703ab302f1950da3bcf839444f7c1d4356bef3a2'
$candidateRequired = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
$previousRequired = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-tui.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
New-Item -ItemType Directory -Path $evidence -Force | Out-Null

function Write-Manifest([string]$SetName, [string[]]$Required, [string]$SourceSha, [string]$Version, [string]$Stage) {
    $binaries = foreach ($name in $Required) {
        $path = Join-Path (Join-Path $Stage $SetName) $name
        [ordered]@{ name = $name; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash; source_sha = $SourceSha; artifact_version = $Version }
    }
    [ordered]@{ source_sha = $SourceSha; artifact_version = $Version; binaries = @($binaries) } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $Stage "$SetName-manifest.json") -Encoding utf8
}

function New-ValidStage([string]$Name) {
    $stage = Join-Path $evidence $Name
    foreach ($set in @(@('candidate', $candidateRequired), @('previous', $previousRequired))) {
        $setPath = Join-Path $stage $set[0]
        New-Item -ItemType Directory -Path $setPath -Force | Out-Null
        foreach ($binary in $set[1]) { Set-Content -LiteralPath (Join-Path $setPath $binary) -Value "$($set[0])/$binary fixture" -Encoding utf8 }
    }
    Write-Manifest 'candidate' $candidateRequired $candidateSha '0.18.4' $stage
    Write-Manifest 'previous' $previousRequired $previousSha '0.18.3' $stage
    $stage
}

function Get-TreeFingerprint([string]$Path) {
    (@(Get-ChildItem -LiteralPath $Path -File -Recurse | Sort-Object FullName | ForEach-Object {
        "$($_.FullName.Substring($Path.Length))=$((Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash)"
    }) -join "`n")
}

$validStage = New-ValidStage 'valid-source'
$validFingerprint = Get-TreeFingerprint $validStage
$results = [System.Collections.Generic.List[object]]::new()
function Assert-Rejected([string]$Name, [string]$Expected, [string]$Stage, [string[]]$ExtraArguments) {
    $arguments = @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $Stage, '-ValidateOnly') + $ExtraArguments
    $output = @(& pwsh -NoProfile -File $validator @arguments 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $text = $output -join "`n"
    if ($exitCode -eq 0) { throw "negative case unexpectedly passed: $Name" }
    if ($text -notmatch $Expected) { throw "negative case '$Name' did not report '$Expected': $text" }
    if ((Get-TreeFingerprint $validStage) -ne $validFingerprint) { throw "negative case modified valid source stage: $Name" }
    $results.Add([ordered]@{ name = $Name; exit_code = $exitCode; expected = $Expected; result = 'PASS' })
}

function Copy-Case([string]$Name) {
    $stage = Join-Path $evidence $Name
    Copy-Item -LiteralPath $validStage -Destination $stage -Recurse
    $stage
}

$stage = Copy-Case 'missing-previous-tui'
Remove-Item -LiteralPath (Join-Path $stage 'previous/zen-agent-tui.exe') -Force
Assert-Rejected 'missing_previous_zen_agent_tui' 'previous matching set mismatch' $stage @()

$stage = Copy-Case 'candidate-forbidden-tui'
Set-Content -LiteralPath (Join-Path $stage 'candidate/zen-agent-tui.exe') -Value 'forbidden fixture'
Assert-Rejected 'candidate_contains_forbidden_tui' 'candidate matching set mismatch' $stage @()

$stage = Copy-Case 'candidate-missing-channeld'
Remove-Item -LiteralPath (Join-Path $stage 'candidate/zen-agent-channeld.exe') -Force
Assert-Rejected 'candidate_missing_channeld' 'candidate matching set mismatch' $stage @()

$stage = Copy-Case 'mixed-source-sha'
$path = Join-Path $stage 'candidate-manifest.json'
$manifest = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
$manifest.binaries[0].source_sha = '0000000000000000000000000000000000000000'
$manifest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $path -Encoding utf8
Assert-Rejected 'mixed_source_sha' 'candidate mixed source SHA' $stage @()

$stage = Copy-Case 'wrong-previous-version'
$path = Join-Path $stage 'previous-manifest.json'
$manifest = Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
$manifest.artifact_version = '0.18.2'
$manifest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $path -Encoding utf8
Assert-Rejected 'wrong_previous_version' 'previous artifact version must be 0.18.3' $stage @()

$stage = Copy-Case 'hash-mutation'
Add-Content -LiteralPath (Join-Path $stage 'candidate/zen.exe') -Value 'hash mutation'
Assert-Rejected 'hash_mutation' 'candidate hash mismatch' $stage @()

$stage = Copy-Case 'equal-sha'
$arguments = @('-CandidateSha', $candidateSha, '-PreviousSha', $candidateSha, '-StageRoot', $stage, '-ValidateOnly')
$output = @(& pwsh -NoProfile -File $validator @arguments 2>&1 | ForEach-Object { "$_" })
if ($LASTEXITCODE -eq 0 -or ($output -join "`n") -notmatch 'candidate and previous SHA must differ') { throw 'equal SHA negative case was not rejected correctly' }
if ((Get-TreeFingerprint $validStage) -ne $validFingerprint) { throw 'equal SHA case modified valid source stage' }
$results.Add([ordered]@{ name = 'candidate_previous_equal'; exit_code = $LASTEXITCODE; expected = 'must differ'; result = 'PASS' })

$stage = Copy-Case 'missing-restore-checks'
$badTranscript = Join-Path $stage 'bad-transcript.json'
[ordered]@{ restore_failure = $null; migration_commands = 0; data_deletions = 0; checks = @([ordered]@{ set = 'candidate'; kind = 'cli_status' }) } |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $badTranscript -Encoding utf8
Assert-Rejected 'transcript_missing_restore_checks' 'exactly seven runtime checks|missing complete restore checks' $stage @('-TranscriptPath', $badTranscript)

if ($results.Count -ne 8) { throw "expected 8 negative cases, observed $($results.Count)" }
$resultPath = Join-Path $evidence 'negative-validation-results.json'
[ordered]@{ result = 'PASS'; candidate_sha = $candidateSha; valid_source_unchanged = $true; cases = @($results) } |
    ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $resultPath -Encoding utf8
Write-Output "M2 recovery negative validation PASS: $resultPath"
