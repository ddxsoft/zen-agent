[CmdletBinding()]
param(
    [string]$SourceStage = 'target/v0.18.3-m3-rehearsal',
    [string]$EvidenceRoot = 'target/v0.18.3-m4-negative-validation'
)

$ErrorActionPreference = 'Stop'
$workspace = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$source = [System.IO.Path]::GetFullPath($SourceStage, $workspace)
$evidenceBase = [System.IO.Path]::GetFullPath($EvidenceRoot, $workspace)
$evidence = Join-Path $evidenceBase "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
$rehearsal = Join-Path $PSScriptRoot 'rehearse-v0.18.3-m4-default-switch.ps1'
$candidateSha = (@(& git -C $workspace rev-parse HEAD) -join '').Trim()
$previousSha = 'bdbfa2de769bd52777d2ebc44f8034b295139437'
$required = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-tui.exe', 'zen-agent-acp.exe')
New-Item -ItemType Directory -Path $evidence -Force | Out-Null

function New-Manifest([string]$SetName, [string]$SourceSha, [string]$Version, [string]$Stage) {
    $binaries = foreach ($name in $required) {
        $path = Join-Path (Join-Path $Stage $SetName) $name
        [ordered]@{ name = $name; sha256 = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash; source_sha = $SourceSha }
    }
    [ordered]@{ source_sha = $SourceSha; artifact_version = $Version; binaries = @($binaries) } |
        ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $Stage "$SetName-manifest.json") -Encoding utf8
}

function New-ValidStage([string]$Name) {
    $stage = Join-Path $evidence $Name
    foreach ($setName in @('candidate', 'previous')) {
        $setPath = Join-Path $stage $setName
        New-Item -ItemType Directory -Path $setPath -Force | Out-Null
        foreach ($binary in $required) {
            $sourceBinary = Join-Path (Join-Path $source $setName) $binary
            New-Item -ItemType HardLink -Path (Join-Path $setPath $binary) -Target $sourceBinary | Out-Null
        }
    }
    New-Manifest 'candidate' $candidateSha '0.18.3' $stage
    New-Manifest 'previous' $previousSha '0.18.2' $stage
    $stage
}

$results = [System.Collections.Generic.List[object]]::new()
function Assert-Rejected([string]$Name, [string]$Expected, [string[]]$Arguments) {
    $output = @(& pwsh -NoProfile -File $rehearsal @Arguments 2>&1 | ForEach-Object { "$_" })
    $exitCode = $LASTEXITCODE
    $text = $output -join "`n"
    if ($exitCode -eq 0) { throw "negative case unexpectedly passed: $Name" }
    if ($text -notmatch $Expected) { throw "negative case '$Name' did not report '$Expected': $text" }
    $results.Add([ordered]@{ name = $Name; exit_code = $exitCode; expected = $Expected; result = 'PASS' })
}

$outside = [System.IO.Path]::GetFullPath((Join-Path $workspace '..\m4-negative-outside'))
Assert-Rejected 'stage_outside_workspace' 'stage must remain inside' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $outside, '-ValidateOnly')
Assert-Rejected 'candidate_previous_equal' 'must differ' @('-CandidateSha', $candidateSha, '-PreviousSha', $candidateSha, '-StageRoot', (Join-Path $evidence 'unused-equal'), '-ValidateOnly')
Assert-Rejected 'candidate_sha_mismatch' 'not current HEAD' @('-CandidateSha', ('0' * 40), '-PreviousSha', $previousSha, '-StageRoot', (Join-Path $evidence 'unused-sha'), '-ValidateOnly')

$dirtyStage = New-ValidStage 'dirty-workspace'
$dirtyMarker = Join-Path $workspace ".m4-negative-dirty-$PID"
try {
    New-Item -ItemType File -Path $dirtyMarker | Out-Null
    Assert-Rejected 'dirty_workspace' 'workspace must be clean' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $dirtyStage, '-ValidateOnly')
}
finally {
    Remove-Item -LiteralPath $dirtyMarker -Force -ErrorAction SilentlyContinue
}

$missingStage = New-ValidStage 'missing-binary'
Remove-Item -LiteralPath (Join-Path $missingStage 'candidate/zen.exe') -Force
Assert-Rejected 'missing_binary' 'matching set mismatch' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $missingStage, '-ValidateOnly')

$extraStage = New-ValidStage 'extra-binary'
New-Item -ItemType File -Path (Join-Path $extraStage 'candidate/extra.exe') | Out-Null
Assert-Rejected 'extra_binary' 'matching set mismatch' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $extraStage, '-ValidateOnly')

$hashStage = New-ValidStage 'hash-mismatch'
$hashPath = Join-Path $hashStage 'candidate/zen.exe'
Remove-Item -LiteralPath $hashPath -Force
Copy-Item -LiteralPath (Join-Path $source 'candidate/zen.exe') -Destination $hashPath
Add-Content -LiteralPath $hashPath -Value 'negative hash mutation'
Assert-Rejected 'hash_mismatch' 'hash mismatch' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $hashStage, '-ValidateOnly')

$mixedStage = New-ValidStage 'mixed-source-sha'
$mixedManifestPath = Join-Path $mixedStage 'candidate-manifest.json'
$mixedManifest = Get-Content -Raw -LiteralPath $mixedManifestPath | ConvertFrom-Json
$mixedManifest.binaries[0].source_sha = 'mixed-source'
$mixedManifest | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath $mixedManifestPath -Encoding utf8
Assert-Rejected 'mixed_source_sha' 'mixed source SHA' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $mixedStage, '-ValidateOnly')

$transcriptStage = New-ValidStage 'missing-restore-checks'
$badTranscript = Join-Path $transcriptStage 'bad-transcript.json'
[ordered]@{ restore_failure = $null; checks = @([ordered]@{ set = 'candidate'; kind = 'cli_status' }) } |
    ConvertTo-Json -Depth 4 | Set-Content -LiteralPath $badTranscript -Encoding utf8
Assert-Rejected 'transcript_missing_restore_checks' 'exactly seven runtime checks|missing complete restore checks' @('-CandidateSha', $candidateSha, '-PreviousSha', $previousSha, '-StageRoot', $transcriptStage, '-ValidateOnly', '-TranscriptPath', $badTranscript)

$resultPath = Join-Path $evidence 'negative-validation-results.json'
[ordered]@{ result = 'PASS'; candidate_sha = $candidateSha; cases = @($results) } |
    ConvertTo-Json -Depth 6 | Set-Content -LiteralPath $resultPath -Encoding utf8
if ($results.Count -ne 9) { throw "expected 9 negative cases, observed $($results.Count)" }
Write-Output "M4 negative validation PASS: $resultPath"
exit 0
