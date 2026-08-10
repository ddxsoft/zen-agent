[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][string]$CandidateSha,
    [Parameter(Mandatory = $true)][string]$PreviousSha,
    [string]$StageRoot = 'target/v0.18.3-m4-default-switch',
    [switch]$ValidateOnly,
    [string]$TranscriptPath
)

$ErrorActionPreference = 'Stop'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'
$workspaceRoot = [System.IO.Path]::GetFullPath((Get-Location).Path)
$resolvedStage = [System.IO.Path]::GetFullPath($StageRoot, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedStage.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'rehearsal stage must remain inside the workspace'
}

$required = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-tui.exe', 'zen-agent-acp.exe')

function Read-SetManifest([string]$SetName) {
    $path = Join-Path $resolvedStage "$SetName-manifest.json"
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        throw "$SetName manifest missing"
    }
    Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
}

function Assert-MatchingSet([string]$SetName, [string]$ExpectedSha) {
    $setPath = Join-Path $resolvedStage $SetName
    if (-not (Test-Path -LiteralPath $setPath -PathType Container)) {
        throw "$SetName matching set missing"
    }
    $actual = @(Get-ChildItem -LiteralPath $setPath -File | Select-Object -ExpandProperty Name | Sort-Object)
    if (($actual -join ',') -ne (($required | Sort-Object) -join ',')) {
        throw "$SetName matching set mismatch: $($actual -join ',')"
    }
    $manifest = Read-SetManifest $SetName
    if ($manifest.source_sha -ne $ExpectedSha) {
        throw "$SetName manifest source SHA mismatch"
    }
    if ([string]::IsNullOrWhiteSpace($manifest.artifact_version)) {
        throw "$SetName manifest artifact version missing"
    }
    $manifestNames = @($manifest.binaries | Select-Object -ExpandProperty name | Sort-Object)
    if (($manifestNames -join ',') -ne (($required | Sort-Object) -join ',')) {
        throw "$SetName manifest set mismatch: $($manifestNames -join ',')"
    }
    foreach ($binary in $manifest.binaries) {
        if ($binary.source_sha -ne $manifest.source_sha) {
            throw "$SetName mixed source SHA: $($binary.name)"
        }
        $path = Join-Path $setPath $binary.name
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
        if ($hash -ne $binary.sha256) {
            throw "$SetName hash mismatch: $($binary.name)"
        }
    }
    $manifest
}

function Assert-Transcript([string]$Path) {
    $resolved = [System.IO.Path]::GetFullPath($Path, $workspaceRoot)
    if (-not $resolved.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'transcript must remain inside the workspace'
    }
    $document = Get-Content -Raw -LiteralPath $resolved | ConvertFrom-Json
    if (@($document.checks).Count -ne 7) {
        throw 'transcript must contain exactly seven runtime checks'
    }
    if (@($document.checks | Where-Object set -eq 'candidate').Count -ne 4) {
        throw 'transcript must contain four candidate checks'
    }
    if (@($document.checks | Where-Object set -eq 'restored').Count -ne 3) {
        throw 'transcript missing complete restore checks'
    }
    if ($null -ne $document.restore_failure) {
        throw 'transcript restore failure must be null'
    }
}

function Stop-RehearsalService($Process) {
    if ($null -ne $Process -and -not $Process.HasExited) {
        Stop-Process -Id $Process.Id
        if (-not $Process.WaitForExit(5000)) {
            $Process.Kill($true)
            $Process.WaitForExit()
        }
    }
}

function Start-RehearsalService([string]$SetName, [string]$SetPath, [string]$Bind, [string]$DatabaseUrl, [string]$ProfileDir) {
    Start-Process -FilePath (Join-Path $SetPath 'zen-agent-service.exe') `
        -ArgumentList @('serve', '--bind-address', $Bind, '--database-url', $DatabaseUrl, '--profile-dir', $ProfileDir) `
        -RedirectStandardOutput (Join-Path $resolvedStage "$SetName-$runId-service.stdout.log") `
        -RedirectStandardError (Join-Path $resolvedStage "$SetName-$runId-service.stderr.log") `
        -Environment @{ ZEN_AGENT_MODEL_PROVIDER = 'stub' } `
        -WindowStyle Hidden -PassThru
}

function Invoke-BoundedProcess([string]$Program, [string[]]$Arguments, [object]$StdinLine, [int]$TimeoutMs) {
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $Program
    foreach ($argument in $Arguments) { $info.ArgumentList.Add($argument) }
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) { throw "process did not start: $Program" }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    if ($null -ne $StdinLine) { $process.StandardInput.WriteLine([string]$StdinLine) }
    $process.StandardInput.Close()
    if (-not $process.WaitForExit($TimeoutMs)) {
        $process.Kill($true)
        $process.WaitForExit()
        throw "process timed out after ${TimeoutMs}ms: $Program"
    }
    [ordered]@{ exit_code = $process.ExitCode; stdout = $stdoutTask.GetAwaiter().GetResult(); stderr = $stderrTask.GetAwaiter().GetResult() }
}

function Invoke-CliStatus([string]$SetName, [string]$SetPath, [string]$Endpoint) {
    $last = $null
    foreach ($attempt in 1..100) {
        $result = Invoke-BoundedProcess (Join-Path $SetPath 'zen.exe') @('--endpoint', $Endpoint, '--output', 'json', 'ops', 'status') $null 2000
        if ($result.exit_code -eq 0) {
            $value = $result.stdout | ConvertFrom-Json
            if ($value.ok -eq $true -and $value.data.service.status -eq 'SERVING') {
                return [ordered]@{ set = $SetName; kind = 'cli_status'; command = "zen --endpoint $Endpoint --output json ops status"; exit_code = 0; response = $value }
            }
        }
        $last = "exit=$($result.exit_code) stdout=$($result.stdout) stderr=$($result.stderr)"
        Start-Sleep -Milliseconds 50
    }
    throw "CLI status did not reach SERVING: $last"
}

function Invoke-AcpInitialize([string]$SetName, [string]$SetPath, [string]$Endpoint, [string]$ExpectedVersion) {
    $request = '{"jsonrpc":"2.0","id":"m4-version","method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}'
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = Join-Path $SetPath 'zen-agent-acp.exe'
    $info.ArgumentList.Add('--endpoint')
    $info.ArgumentList.Add($Endpoint)
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) { throw "ACP process did not start for $SetName" }
    $stderrTask = $process.StandardError.ReadToEndAsync()
    try {
        $process.StandardInput.WriteLine($request)
        $process.StandardInput.Flush()
        $responseLine = $process.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(5)).GetAwaiter().GetResult()
        if ([string]::IsNullOrWhiteSpace($responseLine)) { throw 'ACP initialize returned no response line' }
        $process.StandardInput.Close()
        if (-not $process.WaitForExit(5000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "ACP process timed out after response for $SetName"
        }
        $stderr = $stderrTask.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "ACP initialize failed: $stderr" }
    }
    catch {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        throw
    }
    finally { $process.StandardInput.Close() }
    $value = $responseLine | ConvertFrom-Json
    if ($value.result.protocolVersion -ne 1 -or $value.result.agentInfo.name -ne 'zen-agent-acp' -or $value.result.agentInfo.version -ne $ExpectedVersion) {
        throw "ACP initialize version surface invalid for $SetName"
    }
    [ordered]@{ set = $SetName; kind = 'acp_initialize'; command = "zen-agent-acp --endpoint $Endpoint"; exit_code = $process.ExitCode; response = $value }
}

function Invoke-StagedPty([string]$SetName, [string]$Program, [string[]]$Arguments, [string]$Surface) {
    $env:ZEN_M3_PTY_PROGRAM = [System.IO.Path]::GetFullPath($Program)
    $env:ZEN_M3_PTY_ARGS_JSON = ConvertTo-Json -Compress -InputObject @($Arguments)
    $env:ZEN_M3_PTY_SURFACE = $Surface
    $env:ZEN_M3_PTY_QUIT = 'ctrl-q'
    try {
        $probeOutput = cargo test -p zen-agent-cli --test cli_launch_pty_smoke --features test-helpers staged_binary_pty_probe -- --ignored --exact --nocapture 2>&1
        $exitCode = $LASTEXITCODE
        if ($exitCode -ne 0) { throw "staged PTY probe failed: $exitCode $probeOutput" }
        [ordered]@{ set = $SetName; kind = 'pty'; program = $Program; arguments = @($Arguments); expected_surface = $Surface; quit = 'ctrl-q'; exit_code = 0; restore_markers = 'verified'; secret_sentinel = 'absent' }
    }
    finally {
        Remove-Item Env:ZEN_M3_PTY_PROGRAM, Env:ZEN_M3_PTY_ARGS_JSON, Env:ZEN_M3_PTY_SURFACE, Env:ZEN_M3_PTY_QUIT -ErrorAction SilentlyContinue
    }
}

function Get-FreeTcpPort {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try { ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port } finally { $listener.Stop() }
}

if ($CandidateSha -eq $PreviousSha) { throw 'candidate and previous SHA must differ' }
if ((@(& git rev-parse HEAD) -join '').Trim() -ne $CandidateSha) { throw 'candidate SHA is not current HEAD' }
if (@(& git status --porcelain).Count -ne 0) { throw 'candidate workspace must be clean' }
$previousManifest = Assert-MatchingSet 'previous' $PreviousSha
$candidateManifest = Assert-MatchingSet 'candidate' $CandidateSha
if ($candidateManifest.artifact_version -ne '0.18.3') { throw 'candidate artifact version must be 0.18.3' }
if (-not [string]::IsNullOrWhiteSpace($TranscriptPath)) { Assert-Transcript $TranscriptPath }
if ($ValidateOnly) {
    [ordered]@{ result = 'PASS'; validation_only = $true; candidate_sha = $CandidateSha; previous_sha = $PreviousSha }
    exit 0
}

$port = Get-FreeTcpPort
$endpoint = "http://127.0.0.1:$port"
$sentinelEndpoint = "$endpoint/?token=M4_DEFAULT_PTY_SECRET"
$bind = "127.0.0.1:$port"
$runId = "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
$runState = Join-Path (Join-Path $resolvedStage 'state') $runId
$profileDir = Join-Path $runState 'profile'
New-Item -ItemType Directory -Path $profileDir | Out-Null
$databasePath = (Join-Path $runState 'rehearsal.sqlite3') -replace '\\', '/'
$databaseUrl = "sqlite:///${databasePath}?mode=rwc"
$candidatePath = Join-Path $resolvedStage 'candidate'
$previousPath = Join-Path $resolvedStage 'previous'
$service = $null
$candidateFailure = $null
$restoreFailure = $null
$checks = [System.Collections.Generic.List[object]]::new()

try {
    $service = Start-RehearsalService 'candidate' $candidatePath $bind $databaseUrl $profileDir
    $checks.Add((Invoke-CliStatus 'candidate' $candidatePath $endpoint))
    $checks.Add((Invoke-AcpInitialize 'candidate' $candidatePath $endpoint $candidateManifest.artifact_version))
    $checks.Add((Invoke-StagedPty 'candidate' (Join-Path $candidatePath 'zen.exe') @('--endpoint', $sentinelEndpoint) 'connection:'))
    $checks.Add((Invoke-StagedPty 'candidate' (Join-Path $candidatePath 'zen.exe') @('--endpoint', $sentinelEndpoint, '--ui', 'legacy') 'Zen Agent Dashboard'))
}
catch { $candidateFailure = $_ }
finally {
    try { Stop-RehearsalService $service } catch { if ($null -eq $candidateFailure) { $candidateFailure = $_ } }
    $service = $null
    try {
        $service = Start-RehearsalService 'restored' $previousPath $bind $databaseUrl $profileDir
        $checks.Add((Invoke-CliStatus 'restored' $previousPath $endpoint))
        $checks.Add((Invoke-AcpInitialize 'restored' $previousPath $endpoint $previousManifest.artifact_version))
        $checks.Add((Invoke-StagedPty 'restored' (Join-Path $previousPath 'zen-agent-tui.exe') @('--endpoint', $sentinelEndpoint) 'Zen Agent Dashboard'))
    }
    catch { $restoreFailure = $_ }
    finally { try { Stop-RehearsalService $service } catch { if ($null -eq $restoreFailure) { $restoreFailure = $_ } } }
}

$transcriptFile = Join-Path $resolvedStage 'rehearsal-transcript.json'
$document = [ordered]@{
    candidate_sha = $CandidateSha
    previous_sha = $PreviousSha
    production_default_policy = 'Next'
    endpoint = $endpoint
    database = $databasePath
    profile_dir = $profileDir
    database_reused_for_restore = $true
    restore_reason = 'M4 default-switch rehearsal validation'
    candidate_failure = if ($null -eq $candidateFailure) { $null } else { $candidateFailure.ToString() }
    restore_failure = if ($null -eq $restoreFailure) { $null } else { $restoreFailure.ToString() }
    checks = @($checks)
    validation = [ordered]@{ manifest = 'PASS'; default_policy = if ($null -eq $candidateFailure) { 'PASS' } else { 'FAIL' }; restore = if ($null -eq $restoreFailure) { 'PASS' } else { 'FAIL' } }
    no_schema_migration = $true
    no_data_deletion = $true
}
$document | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 -LiteralPath $transcriptFile
if ($null -ne $restoreFailure) { throw "BLOCKED: previous matching set restore failed: $restoreFailure" }
if ($null -ne $candidateFailure) { throw "candidate checks failed after successful restore: $candidateFailure" }
Assert-Transcript $transcriptFile

[ordered]@{
    result = 'PASS'
    candidate_sha = $CandidateSha
    previous_sha = $PreviousSha
    production_default_policy = 'Next'
    transcript = $transcriptFile
    checks = $checks.Count
    manifest_validation = 'PASS'
    default_policy_validation = 'PASS'
    restore_validation = 'PASS'
    no_schema_migration = $true
    no_data_deletion = $true
}
