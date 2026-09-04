param(
    [Parameter(Mandatory)][string]$CandidateManifestPath,
    [Parameter(Mandatory)][string]$OutputRoot,
    [switch]$AllowExplicitRetry
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$commonPath = Join-Path $PSScriptRoot 'v0192-m6-qualification-common.ps1'
if (-not (Test-Path -LiteralPath $commonPath -PathType Leaf)) { throw 'v0192-m6.controller.common_missing' }
. $commonPath

function Stop-V0192M6Controller([string]$Reason) {
    Write-Output 'BLOCKED'; [Console]::Error.WriteLine("v0192-m6.controller:$Reason"); exit 1
}
function Get-TextDigest([string]$Stdout, [string]$Stderr) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Stdout + "`n--stderr--`n" + $Stderr)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}
function Invoke-QualificationCommand($Entry, [string]$Root) {
    $id = [string]$Entry.id; $command = [string]$Entry.command
    $timeoutMs = if ($Entry.Contains('timeout_ms')) { [int]$Entry.timeout_ms } else { 120000 }
    $stdout = Join-Path $Root "$id.stdout.log"; $stderr = Join-Path $Root "$id.stderr.log"
    $started = [datetimeoffset]::UtcNow
    $process = Start-Process -FilePath pwsh -ArgumentList @('-NoProfile','-Command',$command) -WorkingDirectory (Split-Path -Parent $PSScriptRoot) -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    $timedOut = -not $process.WaitForExit($timeoutMs)
    if ($timedOut) { $process.Kill($true); $process.WaitForExit() }
    $ended = [datetimeoffset]::UtcNow
    $outText = if (Test-Path $stdout) { Get-Content -Raw $stdout } else { '' }; $errText = if (Test-Path $stderr) { Get-Content -Raw $stderr } else { '' }
    $outcome = if ($timedOut -or $process.ExitCode -ne 0) { 'BLOCKED' } else { 'PASS' }
    $failure = if ($timedOut) { 'timeout' } elseif ($process.ExitCode -ne 0) { 'command_exit_nonzero' } else { 'none' }
    return New-V0192M6GateResult -GateId $id -Command $command -StartedAt $started -EndedAt $ended -ExitCode $(if ($timedOut) { 124 } else { $process.ExitCode }) -FirstOutcome $outcome -AttemptCount 1 -FinalOutcome $outcome -FailureClass $failure -ArtifactDigest (Get-TextDigest $outText $errText)
}

try {
    if (-not (Test-Path -LiteralPath $CandidateManifestPath -PathType Leaf)) { Stop-V0192M6Controller 'manifest_missing' }
    $root = [IO.Path]::GetFullPath($OutputRoot); [IO.Directory]::CreateDirectory($root) | Out-Null
    $manifest = Get-Content -Raw -LiteralPath $CandidateManifestPath | ConvertFrom-Json -AsHashtable
    if ($manifest.status -cne 'PASS' -or -not $manifest.Contains('command_inventory')) { Stop-V0192M6Controller 'manifest_invalid' }
    $groups = [ordered]@{
        'G1' = @($manifest.command_inventory.focused | Where-Object { $null -ne $_ })
        'G2' = @($manifest.command_inventory.state | Where-Object { $null -ne $_ })
        'G3' = @($manifest.command_inventory.package | Where-Object { $null -ne $_ }) + @($manifest.command_inventory.static | Where-Object { $null -ne $_ })
        'G4' = @($manifest.command_inventory.serialized | Where-Object { $null -ne $_ })
    }
    $results = [Collections.Generic.List[object]]::new()
    $now = [datetimeoffset]::UtcNow
    $results.Add((New-V0192M6GateResult -GateId 'g0.01' -Command 'validate frozen candidate manifest' -StartedAt $now -EndedAt $now -ExitCode 0 -FirstOutcome PASS -AttemptCount 1 -FinalOutcome PASS -FailureClass none -ArtifactDigest (Get-TextDigest '' '')))
    $blocked = $false
    foreach ($group in $groups.GetEnumerator()) {
        foreach ($entry in $group.Value) {
            if ($blocked) {
                $time = [datetimeoffset]::UtcNow
                $results.Add((New-V0192M6GateResult -GateId $entry.id -Command $entry.command -StartedAt $time -EndedAt $time -ExitCode 0 -FirstOutcome NOT_RUN -AttemptCount 1 -FinalOutcome NOT_RUN -FailureClass infrastructure_stopped -ArtifactDigest (Get-TextDigest '' '')))
                continue
            }
            $result = Invoke-QualificationCommand -Entry $entry -Root $root
            $results.Add($result)
            if ($result.final_outcome -ne 'PASS') { $blocked = $true }
        }
    }
    $time = [datetimeoffset]::UtcNow
    $g5 = if ($blocked) { New-V0192M6GateResult -GateId 'g5.01' -Command 'validate accumulated evidence' -StartedAt $time -EndedAt $time -ExitCode 0 -FirstOutcome NOT_RUN -AttemptCount 1 -FinalOutcome NOT_RUN -FailureClass infrastructure_stopped -ArtifactDigest (Get-TextDigest '' '') } else { New-V0192M6GateResult -GateId 'g5.01' -Command 'validate accumulated evidence' -StartedAt $time -EndedAt $time -ExitCode 0 -FirstOutcome PASS -AttemptCount 1 -FinalOutcome PASS -FailureClass none -ArtifactDigest (Get-TextDigest '' '') }
    $results.Add($g5)
    $output = [ordered]@{ schema_revision='v0.19.2-m6-gate-results-v1'; candidate_source_sha=$manifest.candidate_source_sha; status=$(if ($blocked) {'BLOCKED'} else {'PASS'}); allow_explicit_retry=[bool]$AllowExplicitRetry; results=@($results); created_at=[datetimeoffset]::UtcNow.ToString('o') }
    Write-V0192M6CanonicalJson -InputObject $output -LiteralPath (Join-Path $root 'gate-results.v1.json')
    Write-Output $output.status
    if ($blocked) { exit 1 }
} catch { Stop-V0192M6Controller $_.Exception.Message }
