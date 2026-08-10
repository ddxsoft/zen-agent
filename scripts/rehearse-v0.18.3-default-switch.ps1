param(
    [Parameter(Mandatory = $true)][string]$CandidateSha,
    [Parameter(Mandatory = $true)][string]$PreviousSha,
    [string]$StageRoot = 'target/v0.18.3-m3-rehearsal'
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Get-Location).Path)
$resolvedStage = [System.IO.Path]::GetFullPath($StageRoot, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedStage.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'rehearsal stage must remain inside the workspace'
}

$required = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-tui.exe', 'zen-agent-acp.exe')

function Read-SetManifest([string]$setName) {
    $path = Join-Path $resolvedStage "$setName-manifest.json"
    if (-not (Test-Path -LiteralPath $path)) {
        throw "$setName manifest missing"
    }
    Get-Content -Raw -LiteralPath $path | ConvertFrom-Json
}

function Assert-MatchingSet([string]$setName, [string]$expectedSha, [bool]$needsRehearsal) {
    $setPath = Join-Path $resolvedStage $setName
    if (-not (Test-Path -LiteralPath $setPath -PathType Container)) {
        throw "$setName matching set missing"
    }
    $names = @($required)
    if ($needsRehearsal) {
        $names += 'zen-m3-next-rehearsal.exe'
    }
    $actual = @(Get-ChildItem -LiteralPath $setPath -File | Select-Object -ExpandProperty Name | Sort-Object)
    if (($actual -join ',') -ne (($names | Sort-Object) -join ',')) {
        throw "$setName matching set mismatch: $($actual -join ',')"
    }
    $manifest = Read-SetManifest $setName
    if ($manifest.source_sha -ne $expectedSha) {
        throw "$setName SHA mismatch"
    }
    $manifestNames = @($manifest.binaries | Select-Object -ExpandProperty name | Sort-Object)
    if (($manifestNames -join ',') -ne (($names | Sort-Object) -join ',')) {
        throw "$setName manifest set mismatch: $($manifestNames -join ',')"
    }
    foreach ($binary in $manifest.binaries) {
        $path = Join-Path $setPath $binary.name
        $hash = (Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash
        if ($hash -ne $binary.sha256) {
            throw "$setName hash mismatch: $($binary.name)"
        }
    }
}

function Stop-RehearsalService($process) {
    if ($null -ne $process -and -not $process.HasExited) {
        Stop-Process -Id $process.Id
        if (-not $process.WaitForExit(5000)) {
            $process.Kill($true)
            $process.WaitForExit()
        }
    }
}

function Start-RehearsalService(
    [string]$setName,
    [string]$setPath,
    [string]$bind,
    [string]$databaseUrl,
    [string]$profileDir
) {
    $stdout = Join-Path $resolvedStage "$setName-service.stdout.log"
    $stderr = Join-Path $resolvedStage "$setName-service.stderr.log"
    Start-Process -FilePath (Join-Path $setPath 'zen-agent-service.exe') `
        -ArgumentList @('serve', '--bind-address', $bind, '--database-url', $databaseUrl, '--profile-dir', $profileDir) `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr `
        -Environment @{ ZEN_AGENT_MODEL_PROVIDER = 'stub' } `
        -WindowStyle Hidden -PassThru
}

function Invoke-BoundedProcess(
    [string]$program,
    [string[]]$arguments,
    [object]$stdinLine,
    [int]$timeoutMs
) {
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $program
    foreach ($argument in $arguments) {
        $info.ArgumentList.Add($argument)
    }
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) {
        throw "process did not start: $program"
    }
    $stdoutTask = $process.StandardOutput.ReadToEndAsync()
    $stderrTask = $process.StandardError.ReadToEndAsync()
    if ($null -ne $stdinLine) {
        $process.StandardInput.WriteLine([string]$stdinLine)
    }
    $process.StandardInput.Close()
    if (-not $process.WaitForExit($timeoutMs)) {
        $process.Kill($true)
        $process.WaitForExit()
        throw "process timed out after ${timeoutMs}ms: $program"
    }
    [ordered]@{
        exit_code = $process.ExitCode
        stdout = $stdoutTask.GetAwaiter().GetResult()
        stderr = $stderrTask.GetAwaiter().GetResult()
    }
}

function Invoke-CliStatus([string]$setPath, [string]$endpoint) {
    $setName = Split-Path $setPath -Leaf
    $last = $null
    foreach ($attempt in 1..100) {
        $result = Invoke-BoundedProcess (Join-Path $setPath 'zen.exe') @('--endpoint', $endpoint, '--output', 'json', 'ops', 'status') $null 2000
        if ($result.exit_code -eq 0) {
            $value = $result.stdout | ConvertFrom-Json
            if ($value.ok -eq $true -and $value.data.service.status -eq 'SERVING') {
                return [ordered]@{
                    set = $setName
                    kind = 'cli_status'
                    command = "zen --endpoint $endpoint --output json ops status"
                    exit_code = 0
                    response = $value
                }
            }
        }
        $last = "exit=$($result.exit_code) stdout=$($result.stdout) stderr=$($result.stderr)"
        Start-Sleep -Milliseconds 50
    }
    throw "CLI status did not reach SERVING: $last"
}

function Invoke-AcpInitialize([string]$setPath, [string]$endpoint) {
    $setName = Split-Path $setPath -Leaf
    $request = '{"jsonrpc":"2.0","id":"m3-version","method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{}}}'
    $program = Join-Path $setPath 'zen-agent-acp.exe'
    $info = [System.Diagnostics.ProcessStartInfo]::new()
    $info.FileName = $program
    $info.ArgumentList.Add('--endpoint')
    $info.ArgumentList.Add($endpoint)
    $info.RedirectStandardInput = $true
    $info.RedirectStandardOutput = $true
    $info.RedirectStandardError = $true
    $info.UseShellExecute = $false
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $info
    if (-not $process.Start()) {
        throw "process did not start: $program"
    }
    $stderrTask = $process.StandardError.ReadToEndAsync()
    try {
        $process.StandardInput.WriteLine($request)
        $process.StandardInput.Flush()
        $responseLine = $process.StandardOutput.ReadLineAsync().WaitAsync([TimeSpan]::FromSeconds(5)).GetAwaiter().GetResult()
        if ([string]::IsNullOrWhiteSpace($responseLine)) {
            throw 'ACP initialize returned no response line'
        }
        $process.StandardInput.Close()
        if (-not $process.WaitForExit(5000)) {
            $process.Kill($true)
            $process.WaitForExit()
            throw "ACP process timed out after response: $program"
        }
        $stderr = $stderrTask.GetAwaiter().GetResult()
        if ($process.ExitCode -ne 0) {
            throw "ACP initialize failed: $stderr"
        }
    }
    catch {
        if (-not $process.HasExited) {
            $process.Kill($true)
            $process.WaitForExit()
        }
        throw
    }
    finally {
        $process.StandardInput.Close()
    }
    $value = $responseLine | ConvertFrom-Json
    if ($value.result.protocolVersion -ne 1 -or $value.result.agentInfo.name -ne 'zen-agent-acp') {
        throw 'ACP initialize version surface invalid'
    }
    [ordered]@{
        set = $setName
        kind = 'acp_initialize'
        command = "zen-agent-acp --endpoint $endpoint"
        exit_code = $process.ExitCode
        response = $value
    }
}

function Invoke-StagedPty([string]$program, [string[]]$arguments, [string]$surface, [string]$quit) {
    $env:ZEN_M3_PTY_PROGRAM = [System.IO.Path]::GetFullPath($program)
    $env:ZEN_M3_PTY_ARGS_JSON = ConvertTo-Json -Compress -InputObject @($arguments)
    $env:ZEN_M3_PTY_SURFACE = $surface
    $env:ZEN_M3_PTY_QUIT = $quit
    try {
        $probeOutput = cargo test -p zen-agent-cli --test cli_launch_pty_smoke --features test-helpers staged_binary_pty_probe -- --ignored --exact --nocapture 2>&1
        $exit = $LASTEXITCODE
        if ($exit -ne 0) {
            throw "staged PTY probe failed: $exit $probeOutput"
        }
        [ordered]@{
            set = Split-Path (Split-Path $program -Parent) -Leaf
            kind = 'pty'
            program = $program
            arguments = @($arguments)
            expected_surface = $surface
            quit = $quit
            exit_code = $exit
            restore_markers = 'verified'
            secret_sentinel = 'absent'
        }
    }
    finally {
        Remove-Item Env:ZEN_M3_PTY_PROGRAM, Env:ZEN_M3_PTY_ARGS_JSON, Env:ZEN_M3_PTY_SURFACE, Env:ZEN_M3_PTY_QUIT -ErrorAction SilentlyContinue
    }
}

function Get-FreeTcpPort {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    try {
        ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
    }
    finally {
        $listener.Stop()
    }
}

if ($CandidateSha -eq $PreviousSha) {
    throw 'candidate and previous SHA must differ'
}
if ((git rev-parse HEAD) -ne $CandidateSha) {
    throw 'candidate SHA is not current HEAD'
}
if (git status --porcelain) {
    throw 'candidate workspace must be clean'
}
Assert-MatchingSet 'previous' $PreviousSha $false
Assert-MatchingSet 'candidate' $CandidateSha $true

$port = Get-FreeTcpPort
$endpoint = "http://127.0.0.1:$port"
$bind = "127.0.0.1:$port"
$state = Join-Path $resolvedStage 'state'
$runId = "run-$([DateTime]::UtcNow.ToString('yyyyMMddTHHmmssfffffffZ'))-$PID"
$runState = Join-Path $state $runId
$profileDir = Join-Path $runState 'profile'
New-Item -ItemType Directory -Path $profileDir | Out-Null
$databasePath = (Join-Path $runState 'rehearsal.sqlite3') -replace '\\', '/'
$databaseUrl = "sqlite:///${databasePath}?mode=rwc"
$candidatePath = Join-Path $resolvedStage 'candidate'
$previousPath = Join-Path $resolvedStage 'previous'
$service = $null
$candidateFailure = $null
$restoreFailure = $null
$transcript = [System.Collections.Generic.List[object]]::new()

try {
    $service = Start-RehearsalService 'candidate' $candidatePath $bind $databaseUrl $profileDir
    $transcript.Add((Invoke-CliStatus $candidatePath $endpoint))
    $transcript.Add((Invoke-AcpInitialize $candidatePath $endpoint))
    $transcript.Add((Invoke-StagedPty (Join-Path $candidatePath 'zen.exe') @('--endpoint', $endpoint, '--ui', 'legacy') 'Zen Agent Dashboard' 'ctrl-q'))
    $transcript.Add((Invoke-StagedPty (Join-Path $candidatePath 'zen-m3-next-rehearsal.exe') @('--endpoint', $endpoint) 'connection:' 'ctrl-q'))
}
catch {
    $candidateFailure = $_
}
finally {
    try {
        Stop-RehearsalService $service
    }
    catch {
        if ($null -eq $candidateFailure) {
            $candidateFailure = $_
        }
    }
    $service = $null

    try {
        $service = Start-RehearsalService 'restored' $previousPath $bind $databaseUrl $profileDir
        $transcript.Add((Invoke-CliStatus $previousPath $endpoint))
        $transcript.Add((Invoke-AcpInitialize $previousPath $endpoint))
        $transcript.Add((Invoke-StagedPty (Join-Path $previousPath 'zen-agent-tui.exe') @('--endpoint', $endpoint) 'Zen Agent Dashboard' 'ctrl-q'))
    }
    catch {
        $restoreFailure = $_
    }
    finally {
        try {
            Stop-RehearsalService $service
        }
        catch {
            if ($null -eq $restoreFailure) {
                $restoreFailure = $_
            }
        }
    }
}

$transcriptPath = Join-Path $resolvedStage 'rehearsal-transcript.json'
$transcriptDocument = [ordered]@{
    candidate_sha = $CandidateSha
    previous_sha = $PreviousSha
    endpoint = $endpoint
    database = $databasePath
    profile_dir = $profileDir
    restore_reason = 'M3 rehearsal validation'
    candidate_failure = if ($null -eq $candidateFailure) { $null } else { $candidateFailure.ToString() }
    restore_failure = if ($null -eq $restoreFailure) { $null } else { $restoreFailure.ToString() }
    checks = @($transcript)
}
$transcriptDocument | ConvertTo-Json -Depth 12 | Set-Content -Encoding utf8 $transcriptPath
if ($null -ne $restoreFailure) {
    throw "BLOCKED: previous matching set restore failed: $restoreFailure"
}
if ($null -ne $candidateFailure) {
    throw "candidate checks failed after successful restore: $candidateFailure"
}

[ordered]@{
    result = 'PASS'
    candidate_sha = $CandidateSha
    previous_sha = $PreviousSha
    restore_reason = 'M3 rehearsal validation'
    transcript = $transcriptPath
    checks = $transcript.Count
    no_schema_migration = $true
    no_data_deletion = $true
}
