[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory = $true)][ValidatePattern('^[0-9a-f]{40}$')][string]$PreviousSha,
    [string]$StageRoot = 'target/v0.18.4-m2-recovery',
    [switch]$ValidateOnly,
    [string]$TranscriptPath
)

$ErrorActionPreference = 'Stop'
$env:CARGO_BUILD_JOBS = '1'
$env:CARGO_INCREMENTAL = '0'
$expectedPreviousSha = '703ab302f1950da3bcf839444f7c1d4356bef3a2'
$candidateRequired = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
$previousRequired = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-tui.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedStage = [System.IO.Path]::GetFullPath($StageRoot, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedStage.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'recovery stage must remain inside the workspace'
}

function Assert-ExactManifest([string]$SetName, [string[]]$Required, [string]$ExpectedSha, [string]$ExpectedVersion) {
    $setPath = Join-Path $resolvedStage $SetName
    $manifestPath = Join-Path $resolvedStage "$SetName-manifest.json"
    if (-not (Test-Path -LiteralPath $setPath -PathType Container)) { throw "$SetName matching set missing" }
    if (-not (Test-Path -LiteralPath $manifestPath -PathType Leaf)) { throw "$SetName manifest missing" }

    $actual = @(Get-ChildItem -LiteralPath $setPath -File | Select-Object -ExpandProperty Name | Sort-Object)
    if (($actual -join ',') -ne (($Required | Sort-Object) -join ',')) {
        throw "$SetName matching set mismatch: $($actual -join ',')"
    }

    $manifest = Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    if ($manifest.source_sha -ne $ExpectedSha) { throw "$SetName manifest source SHA mismatch" }
    if ($manifest.artifact_version -ne $ExpectedVersion) { throw "$SetName artifact version must be $ExpectedVersion" }
    $entries = @($manifest.binaries)
    $names = @($entries | Select-Object -ExpandProperty name)
    if (@($names | Sort-Object -Unique).Count -ne $names.Count) { throw "$SetName manifest contains duplicate name" }
    if (($names | Sort-Object) -join ',' -ne (($Required | Sort-Object) -join ',')) {
        throw "$SetName manifest set mismatch: $(($names | Sort-Object) -join ',')"
    }
    foreach ($entry in $entries) {
        if ([string]::IsNullOrWhiteSpace($entry.sha256)) { throw "$SetName manifest hash missing: $($entry.name)" }
        if ($entry.source_sha -ne $ExpectedSha) { throw "$SetName mixed source SHA: $($entry.name)" }
        if ($entry.artifact_version -ne $ExpectedVersion) { throw "$SetName mixed artifact version: $($entry.name)" }
        $actualHash = (Get-FileHash -LiteralPath (Join-Path $setPath $entry.name) -Algorithm SHA256).Hash
        if ($actualHash -ne $entry.sha256) { throw "$SetName hash mismatch: $($entry.name)" }
    }
    $manifest
}

function Assert-Transcript([string]$Path) {
    $resolved = [System.IO.Path]::GetFullPath($Path, $workspaceRoot)
    if (-not $resolved.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'transcript must remain inside the workspace'
    }
    $document = Get-Content -Raw -LiteralPath $resolved | ConvertFrom-Json
    $checks = @($document.checks)
    if ($checks.Count -ne 7) { throw 'transcript must contain exactly seven runtime checks' }
    if (@($checks | Where-Object set -eq 'candidate').Count -ne 4) { throw 'transcript must contain four candidate checks' }
    if (@($checks | Where-Object set -eq 'restored').Count -ne 3) { throw 'transcript missing complete restore checks' }
    $expectedKinds = @('cli_status', 'acp_initialize', 'pty_root', 'pty_chat', 'cli_status', 'acp_initialize', 'pty_legacy_dashboard')
    if ((@($checks | Select-Object -ExpandProperty kind) -join ',') -ne ($expectedKinds -join ',')) {
        throw 'transcript runtime check order or kinds are invalid'
    }
    foreach ($pty in @($checks | Where-Object { $_.kind -like 'pty_*' })) {
        if ($pty.restore_markers -ne 'verified' -or $pty.secret_sentinel -ne 'absent') {
            throw 'transcript PTY restore checks are incomplete'
        }
    }
    if ($null -ne $document.restore_failure) { throw 'transcript restore failure must be null' }
    if ($document.migration_commands -ne 0 -or $document.data_deletions -ne 0) {
        throw 'transcript must record zero migration commands and data deletions'
    }
    if (-not $document.database_reused_for_restore -or [string]::IsNullOrWhiteSpace($document.database_path)) {
        throw 'transcript must record one reused database path'
    }
    if ([string]::IsNullOrWhiteSpace($document.database_hash_before_restore) -or [string]::IsNullOrWhiteSpace($document.database_hash_after_restore)) {
        throw 'transcript must record database hashes before and after restore'
    }
}

function Stop-RecoveryService($Process) {
    if ($null -ne $Process -and -not $Process.HasExited) {
        Stop-Process -Id $Process.Id
        if (-not $Process.WaitForExit(5000)) { $Process.Kill($true); $Process.WaitForExit() }
    }
}

function Start-RecoveryService([string]$SetName, [string]$SetPath, [string]$Bind, [string]$DatabaseUrl, [string]$ProfileDir, [string]$RunId) {
    Start-Process -FilePath (Join-Path $SetPath 'zen-agent-service.exe') `
        -ArgumentList @('serve', '--bind-address', $Bind, '--database-url', $DatabaseUrl, '--profile-dir', $ProfileDir) `
        -RedirectStandardOutput (Join-Path $resolvedStage "$SetName-$RunId-service.stdout.log") `
        -RedirectStandardError (Join-Path $resolvedStage "$SetName-$RunId-service.stderr.log") `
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
        $process.Kill($true); $process.WaitForExit()
        throw "process timed out after ${TimeoutMs}ms: $Program"
    }
    [ordered]@{ exit_code = $process.ExitCode; stdout = $stdoutTask.GetAwaiter().GetResult(); stderr = $stderrTask.GetAwaiter().GetResult() }
}

function Invoke-CliStatus([string]$SetName, [string]$SetPath, [string]$Endpoint, [string]$ExpectedVersion) {
    $last = $null
    foreach ($attempt in 1..100) {
        $result = Invoke-BoundedProcess (Join-Path $SetPath 'zen.exe') @('--endpoint', $Endpoint, '--output', 'json', 'ops', 'status') $null 2000
        if ($result.exit_code -eq 0) {
            $value = $result.stdout | ConvertFrom-Json
            $rendered = $value | ConvertTo-Json -Depth 12 -Compress
            if ($value.ok -eq $true -and $value.data.service.status -eq 'SERVING' -and $rendered.Contains($ExpectedVersion)) {
                return [ordered]@{ set = $SetName; kind = 'cli_status'; expected_version = $ExpectedVersion; exit_code = 0; response = $value }
            }
        }
        $last = "exit=$($result.exit_code) stdout=$($result.stdout) stderr=$($result.stderr)"
        Start-Sleep -Milliseconds 50
    }
    throw "CLI status did not reach SERVING / $ExpectedVersion`: $last"
}

function Invoke-AcpInitialize([string]$SetName, [string]$SetPath, [string]$Endpoint, [string]$ExpectedVersion) {
    $request = '{"jsonrpc":"2.0","id":"m2-recovery","method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}'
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
        $line = $process.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(5)).GetAwaiter().GetResult()
        if ([string]::IsNullOrWhiteSpace($line)) { throw "ACP initialize returned no response for $SetName" }
        $process.StandardInput.Close()
        if (-not $process.WaitForExit(5000)) {
            $process.Kill($true); $process.WaitForExit()
            throw "ACP process timed out after response for $SetName"
        }
        $stderr = $stderrTask.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) { throw "ACP initialize failed for $SetName`: $stderr" }
    }
    catch {
        if (-not $process.HasExited) { $process.Kill($true); $process.WaitForExit() }
        throw
    }
    finally { $process.StandardInput.Close() }
    $value = $line | ConvertFrom-Json
    if ($value.result.protocolVersion -ne 1 -or $value.result.agentInfo.name -ne 'zen-agent-acp' -or $value.result.agentInfo.version -ne $ExpectedVersion) {
        throw "ACP initialize version surface invalid for $SetName"
    }
    [ordered]@{ set = $SetName; kind = 'acp_initialize'; expected_version = $ExpectedVersion; exit_code = $process.ExitCode; response = $value }
}

function Invoke-StagedPty([string]$SetName, [string]$Kind, [string]$Program, [string[]]$Arguments, [string]$Surface) {
    $env:ZEN_M3_PTY_PROGRAM = [System.IO.Path]::GetFullPath($Program)
    $env:ZEN_M3_PTY_ARGS_JSON = ConvertTo-Json -Compress -InputObject @($Arguments)
    $env:ZEN_M3_PTY_SURFACE = $Surface
    $env:ZEN_M3_PTY_QUIT = 'ctrl-q'
    try {
        $probeOutput = cargo test -p zen-agent-cli --test cli_launch_pty_smoke --features test-helpers staged_binary_pty_probe -- --ignored --exact --nocapture 2>&1
        if ($LASTEXITCODE -ne 0) { throw "staged PTY probe failed: $LASTEXITCODE $probeOutput" }
        [ordered]@{ set = $SetName; kind = $Kind; program = $Program; arguments = @($Arguments); expected_surface = $Surface; quit = 'ctrl-q'; exit_code = 0; restore_markers = 'verified'; secret_sentinel = 'absent' }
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
$documentationHead = (@(& git -C $workspaceRoot rev-parse HEAD) -join '').Trim()
& git -C $workspaceRoot merge-base --is-ancestor $CandidateSha $documentationHead
if ($LASTEXITCODE -ne 0) { throw 'candidate SHA must be an ancestor of current HEAD' }
$descendantPaths = @(& git -C $workspaceRoot diff --name-only "$CandidateSha..$documentationHead")
$nonDocumentationPaths = @($descendantPaths | Where-Object { $_ -notmatch '^docs/' })
if ($nonDocumentationPaths.Count -ne 0) {
    throw "candidate SHA has non-documentation descendants: $($nonDocumentationPaths -join ', ')"
}
if ($PreviousSha -ne $expectedPreviousSha) { throw "previous SHA must be exact v0.18.3 source $expectedPreviousSha" }
$candidateManifest = Assert-ExactManifest 'candidate' $candidateRequired $CandidateSha '0.18.4'
$previousManifest = Assert-ExactManifest 'previous' $previousRequired $PreviousSha '0.18.3'
if (-not [string]::IsNullOrWhiteSpace($TranscriptPath)) { Assert-Transcript $TranscriptPath }
if (@(& git -C $workspaceRoot status --porcelain).Count -ne 0) { throw 'candidate workspace must be clean' }
if ($ValidateOnly) {
    [ordered]@{ result = 'PASS'; validation_only = $true; candidate_sha = $CandidateSha; documentation_head = $documentationHead; previous_sha = $PreviousSha; candidate_binaries = 4; previous_binaries = 5 }
    exit 0
}

$port = Get-FreeTcpPort
$endpoint = "http://127.0.0.1:$port"
$sentinelEndpoint = "$endpoint/?token=M2_RECOVERY_SECRET_SENTINEL"
$bind = "127.0.0.1:$port"
$runId = "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
$runState = Join-Path (Join-Path $resolvedStage 'state') $runId
$profileDir = Join-Path $runState 'profile'
New-Item -ItemType Directory -Path $profileDir -Force | Out-Null
$databaseFile = Join-Path $runState 'recovery.sqlite3'
$databasePath = $databaseFile -replace '\\', '/'
$databaseUrl = "sqlite:///${databasePath}?mode=rwc"
$candidatePath = Join-Path $resolvedStage 'candidate'
$previousPath = Join-Path $resolvedStage 'previous'
$service = $null
$candidateFailure = $null
$restoreFailure = $null
$databaseHashBeforeRestore = $null
$databaseHashAfterRestore = $null
$checks = [System.Collections.Generic.List[object]]::new()

try {
    $service = Start-RecoveryService 'candidate' $candidatePath $bind $databaseUrl $profileDir $runId
    $checks.Add((Invoke-CliStatus 'candidate' $candidatePath $endpoint $candidateManifest.artifact_version))
    $checks.Add((Invoke-AcpInitialize 'candidate' $candidatePath $endpoint $candidateManifest.artifact_version))
    $checks.Add((Invoke-StagedPty 'candidate' 'pty_root' (Join-Path $candidatePath 'zen.exe') @('--endpoint', $sentinelEndpoint) 'connection:'))
    $checks.Add((Invoke-StagedPty 'candidate' 'pty_chat' (Join-Path $candidatePath 'zen.exe') @('--endpoint', $sentinelEndpoint, 'chat') 'connection:'))
}
catch { $candidateFailure = $_ }
finally {
    try { Stop-RecoveryService $service } catch { if ($null -eq $candidateFailure) { $candidateFailure = $_ } }
    $service = $null
    if (Test-Path -LiteralPath $databaseFile -PathType Leaf) { $databaseHashBeforeRestore = (Get-FileHash -LiteralPath $databaseFile -Algorithm SHA256).Hash }
    try {
        $service = Start-RecoveryService 'restored' $previousPath $bind $databaseUrl $profileDir $runId
        $checks.Add((Invoke-CliStatus 'restored' $previousPath $endpoint $previousManifest.artifact_version))
        $checks.Add((Invoke-AcpInitialize 'restored' $previousPath $endpoint $previousManifest.artifact_version))
        $checks.Add((Invoke-StagedPty 'restored' 'pty_legacy_dashboard' (Join-Path $previousPath 'zen-agent-tui.exe') @('--endpoint', $sentinelEndpoint) 'Zen Agent Dashboard'))
    }
    catch { $restoreFailure = $_ }
    finally {
        try { Stop-RecoveryService $service } catch { if ($null -eq $restoreFailure) { $restoreFailure = $_ } }
        if (Test-Path -LiteralPath $databaseFile -PathType Leaf) { $databaseHashAfterRestore = (Get-FileHash -LiteralPath $databaseFile -Algorithm SHA256).Hash }
    }
}

$transcriptFile = Join-Path $resolvedStage 'rehearsal-transcript.json'
$document = [ordered]@{
    candidate_sha = $CandidateSha
    previous_sha = $PreviousSha
    candidate_artifact_version = '0.18.4'
    previous_artifact_version = '0.18.3'
    endpoint = $endpoint
    database_path = $databasePath
    profile_dir = $profileDir
    database_reused_for_restore = $true
    database_hash_before_restore = $databaseHashBeforeRestore
    database_hash_after_restore = $databaseHashAfterRestore
    migration_commands = 0
    data_deletions = 0
    candidate_failure = if ($null -eq $candidateFailure) { $null } else { $candidateFailure.ToString() }
    restore_failure = if ($null -eq $restoreFailure) { $null } else { $restoreFailure.ToString() }
    checks = @($checks)
}
$document | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 -LiteralPath $transcriptFile
if ($null -ne $restoreFailure) { throw "BLOCKED: complete v0.18.3 matching-set recovery failed: $restoreFailure" }
if ($null -ne $candidateFailure) { throw "candidate checks failed after successful recovery: $candidateFailure" }
Assert-Transcript $transcriptFile

[ordered]@{ result = 'PASS'; candidate_sha = $CandidateSha; previous_sha = $PreviousSha; transcript = $transcriptFile; checks = $checks.Count; candidate_binaries = 4; previous_binaries = 5; migration_commands = 0; data_deletions = 0 }
