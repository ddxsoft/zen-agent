[CmdletBinding(DefaultParameterSetName = 'Live')]
param(
    [Parameter(Mandatory, ParameterSetName = 'Live')][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$DockerCliPath,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$CliTrustRoot,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$AllowedCliOwner,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$AllowedCliWritePrincipal,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$Endpoint,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$AllowedEndpointOwner,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$PipeServerPath,
    [Parameter(Mandatory, ParameterSetName = 'Live')][ValidatePattern('^[0-9a-f]{64}$')][string]$PipeServerSha256,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$ServiceRoot,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$AllowedServiceRootPrincipal,
    [Parameter(Mandatory, ParameterSetName = 'Live')][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$ImageDigest,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$ImageIdentityManifest,
    [Parameter(Mandatory, ParameterSetName = 'Live')][string]$OutputPath,
    [Parameter(ParameterSetName = 'Live')][string]$RunnerIdentity = 'unprotected-local-runner',
    [Parameter(Mandatory, ParameterSetName = 'Fixture')][string]$FixtureExecutable,
    [Parameter(Mandatory, ParameterSetName = 'Fixture')][string]$FixtureArgumentsBase64,
    [Parameter(Mandatory, ParameterSetName = 'Fixture')][string]$FixtureProjectedPath,
    [Parameter(ParameterSetName = 'Fixture')][string]$FixtureCancelPath = '',
    [Parameter(ParameterSetName = 'Fixture')][int]$FixtureMaxBytes = 1MB
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$started = [datetimeoffset]::UtcNow
$scenarios = @(
    'docker_production_runtime_probe',
    'docker_cli_identity_allowed','docker_hostile_environment_rejected','docker_local_endpoint_identity_allowed','docker_remote_endpoint_rejected',
    'docker_image_prepulled_by_digest','docker_image_missing_rejected','docker_image_stale_rejected','docker_image_removal_never_pulls',
    'docker_image_healthcheck_rejected','docker_image_volume_rejected','docker_create_stopped_before_evidence','docker_prepared_record_bytes_digest_independent',
    'docker_inspect_all_controls','docker_service_root_acl_enforced','docker_source_read_allowed','docker_source_write_denied',
    'docker_snapshot_swap_rejected','docker_workspace_never_rw_mounted','docker_implicit_writable_mount_rejected','docker_tmpfs_bytes_limit_enforced',
    'docker_tmpfs_inode_limit_enforced','docker_readonly_layer_zero_write_enforced','docker_shm_disabled','docker_output_limit_enforced',
    'docker_output_export_before_remove','docker_ipv4_tcp_denied','docker_ipv6_tcp_denied','docker_udp_denied','docker_dns_denied',
    'docker_fork_bomb_contained','docker_memory_limit_enforced','docker_memory_swap_disabled','docker_wall_clock_timeout_cleanup',
    'docker_cancel_cleanup','docker_child_process_cleanup','docker_process_session_single_start','docker_session_exchange_correlation',
    'docker_oneshot_ready_before_exit','docker_static_bundle_executes','docker_script_interpreter_bundle_executes','docker_plugin_bundle_executes',
    'docker_mcp_session_bundle_executes','docker_windows_native_bundle_rejected','docker_create_then_service_crash_reconcile_only',
    'docker_start_ambiguity_no_retry','docker_daemon_identity_change_rejected','docker_cli_identity_change_rejected',
    'docker_orphan_identity_mismatch_preserved','docker_cleanup_complete'
)
$blocked = [Collections.Generic.List[string]]::new()

function Add-Blocked([string]$Reason) {
    $clean = ($Reason -replace '[\r\n\x00-\x1f]', '_')
    if ($clean.Length -gt 160) { $clean = $clean.Substring(0, 160) }
    if (-not $blocked.Contains($clean)) { $blocked.Add($clean) }
}

function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return ('0' * 64) }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function New-OwnerPrivateLogStream([string]$Path) {
    $security = [Security.AccessControl.FileSecurity]::new()
    $security.SetAccessRuleProtection($true, $false)
    $identity = [Security.Principal.WindowsIdentity]::GetCurrent().User
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
        $identity,
        [Security.AccessControl.FileSystemRights]::FullControl,
        [Security.AccessControl.AccessControlType]::Allow
    )
    [void]$security.AddAccessRule($rule)
    $file = [IO.FileInfo]::new([IO.Path]::GetFullPath($Path))
    return [IO.FileSystemAclExtensions]::Create(
        $file,
        [IO.FileMode]::CreateNew,
        [Security.AccessControl.FileSystemRights]::Write,
        [IO.FileShare]::None,
        8192,
        [IO.FileOptions]::Asynchronous,
        $security
    )
}

$script:LiveLogSecretPattern = [regex]::new('(?i)(?:([a-z][a-z0-9+.-]{0,31}://)[^/\s:@]+:[^/\s@]+@|(\b(?:token|secret|password|owner[_-]?token)(?:\s*[=:]\s*))\S+|\b[0-9a-f]{32}\b)')

function Write-RedactedChunk([string]$Text, [hashtable]$State, [IO.FileStream]$Target, [hashtable]$Totals, [int]$MaxBytes, [bool]$Final) {
    $candidate = $State.Carry + $Text
    $cutoff = if ($Final) { $candidate.Length } else { [Math]::Max(0, $candidate.Length - 256) }
    foreach ($match in $script:LiveLogSecretPattern.Matches($candidate)) {
        if ($match.Index -lt $cutoff -and ($match.Index + $match.Length) -gt $cutoff) {
            $cutoff = $match.Index
            break
        }
    }
    if (-not $Final -and $cutoff -eq 0 -and [Text.Encoding]::UTF8.GetByteCount($candidate) -gt 8448) {
        throw 'redaction token exceeds overlap'
    }
    $prefix = $candidate.Substring(0, $cutoff)
    $redacted = $prefix -replace '(?i)([a-z][a-z0-9+.-]{0,31}://)[^/\s:@]+:[^/\s@]+@', '$1[REDACTED]@'
    $redacted = $redacted -replace '(?i)\b(token|secret|password|owner[_-]?token)(\s*[=:]\s*)\S+', '$1$2[REDACTED]'
    $redacted = $redacted -replace '(?i)\b[0-9a-f]{32}\b', '[REDACTED]'
    $bytes = [Text.UTF8Encoding]::new($false, $true).GetBytes($redacted)
    $next = $Totals.OutputBytes + $bytes.Length
    if ($next -gt $MaxBytes) { throw 'projected log output limit exceeded' }
    if ($bytes.Length -ne 0) { $Target.Write($bytes, 0, $bytes.Length) }
    $Totals.OutputBytes = $next
    $State.Carry = $candidate.Substring($cutoff)
}

function Invoke-BoundedRedactedProcess([string]$ProjectedPath, [int]$MaxBytes, [string]$Executable, [string[]]$ArgumentList, [string]$CancellationPath) {
    $start = [System.Diagnostics.ProcessStartInfo]::new()
    $start.FileName = $Executable
    $start.UseShellExecute = $false
    $start.RedirectStandardOutput = $true
    $start.RedirectStandardError = $true
    foreach ($argument in $ArgumentList) {
        [void]$start.ArgumentList.Add($argument)
    }
    $process = [System.Diagnostics.Process]::new()
    $process.StartInfo = $start
    $target = New-OwnerPrivateLogStream $ProjectedPath
    $failed = $false
    $processStarted = $false
    try {
        if (-not $process.Start()) { throw 'cargo process did not start' }
        $processStarted = $true
        $streams = @($process.StandardOutput.BaseStream, $process.StandardError.BaseStream)
        # One merge loop owns both 4 KiB pipe reads: at most 8 KiB of raw
        # bytes can be in flight, with no queued unredacted backlog.
        $buffers = @([byte[]]::new(4096), [byte[]]::new(4096))
        $decoders = @([Text.UTF8Encoding]::new($false, $true).GetDecoder(), [Text.UTF8Encoding]::new($false, $true).GetDecoder())
        $states = @(@{ Carry = '' }, @{ Carry = '' })
        $open = @($true, $true)
        $tasks = @($streams[0].ReadAsync($buffers[0], 0, 4096), $streams[1].ReadAsync($buffers[1], 0, 4096))
        $inputBytes = 0
        $totals = @{ OutputBytes = 0 }
        while ($open[0] -or $open[1]) {
            if ($CancellationPath -and (Test-Path -LiteralPath $CancellationPath)) { throw 'fixture cancellation requested' }
            $activeIndices = @(0, 1 | Where-Object { $open[$_] })
            $activeTasks = [Threading.Tasks.Task[]]@($activeIndices | ForEach-Object { $tasks[$_] })
            $completed = [Threading.Tasks.Task]::WaitAny($activeTasks, 100)
            if ($completed -lt 0) { continue }
            $index = $activeIndices[$completed]
            $count = $tasks[$index].GetAwaiter().GetResult()
            if ($count -eq 0) {
                $open[$index] = $false
                $chars = [char[]]::new(4)
                $decoded = $decoders[$index].GetChars([byte[]]::new(0), 0, 0, $chars, 0, $true)
                if ($decoded -ne 0) { Write-RedactedChunk ([string]::new($chars, 0, $decoded)) $states[$index] $target $totals $MaxBytes $false }
                Write-RedactedChunk '' $states[$index] $target $totals $MaxBytes $true
                continue
            }
            $inputBytes += $count
            if ($inputBytes -gt $MaxBytes) { throw 'live log input limit exceeded' }
            $chars = [char[]]::new($count)
            $decoded = $decoders[$index].GetChars($buffers[$index], 0, $count, $chars, 0, $false)
            Write-RedactedChunk ([string]::new($chars, 0, $decoded)) $states[$index] $target $totals $MaxBytes $false
            $tasks[$index] = $streams[$index].ReadAsync($buffers[$index], 0, 4096)
        }
        $process.WaitForExit()
        $target.Flush($true)
        return $process.ExitCode
    } catch {
        $failed = $true
        if ($processStarted -and -not $process.HasExited) { $process.Kill($true) }
        throw
    } finally {
        $target.Dispose()
        $process.Dispose()
        if ($failed -and (Test-Path -LiteralPath $ProjectedPath)) { Remove-Item -LiteralPath $ProjectedPath -Force }
    }
}

if ($PSCmdlet.ParameterSetName -eq 'Fixture') {
    try {
        $fixtureArgumentsJson = [Text.Encoding]::UTF8.GetString([Convert]::FromBase64String($FixtureArgumentsBase64))
        $fixtureArguments = @($fixtureArgumentsJson | ConvertFrom-Json)
        $fixtureExit = Invoke-BoundedRedactedProcess $FixtureProjectedPath $FixtureMaxBytes $FixtureExecutable $fixtureArguments $FixtureCancelPath
        if ($fixtureExit -ne 0) { exit 2 }
        exit 0
    } catch {
        [Console]::Error.WriteLine("fixture projection failed: $($_.Exception.Message)")
        if (Test-Path -LiteralPath $FixtureProjectedPath) { Remove-Item -LiteralPath $FixtureProjectedPath -Force }
        exit 2
    }
}

function Write-Evidence([array]$ScenarioResults, [array]$Remaining, [hashtable]$Facts) {
    $status = if ($blocked.Count -eq 0 -and @($ScenarioResults | Where-Object { $_.outcome -ne 'PASS' }).Count -eq 0 -and $Remaining.Count -eq 0) { 'PASS' } else { 'BLOCKED' }
    $document = [ordered]@{
        schema_revision = 'v0.20.0-m2-docker-live-v1'
        host_kind = 'windows_host'
        status = $status
        candidate = [ordered]@{ sha = $CandidateSha; tree = $Facts.tree; dirty_paths = @($Facts.dirty) }
        runner = [ordered]@{ identity = $RunnerIdentity; os = 'Windows'; os_build_or_kernel = [Environment]::OSVersion.VersionString; architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString() }
        docker = [ordered]@{ cli_path = $DockerCliPath; cli_trust_root = $CliTrustRoot; cli_sha256 = $Facts.cli_hash; cli_policy_digest = $Facts.cli_policy_digest; cli_authority_digest = $Facts.cli_authority_digest; cli_version = $Facts.cli_version; endpoint = $Endpoint; endpoint_authority_digest = $Facts.endpoint_authority_digest; daemon_version = $Facts.daemon_version; api_version = $Facts.api_version; os = $Facts.daemon_os; architecture = $Facts.daemon_arch; storage_driver = $Facts.storage_driver }
        service_root = [ordered]@{ path = $ServiceRoot; authority_digest = $Facts.service_root_authority_digest; control_root_authority_digest = $Facts.control_root_authority_digest }
        image = [ordered]@{ repo_digest = $ImageDigest; id = $Facts.image_id; manifest_digest = $Facts.manifest_digest; config_digest = $Facts.config_digest; identity_manifest_sha256 = $Facts.identity_hash }
        test = [ordered]@{ source_sha256 = $Facts.test_source_hash; command_sha256 = $Facts.command_hash; executable_sha256 = $Facts.test_binary_hash; raw_log_sha256 = $Facts.run_log_hash }
        scenarios = @($ScenarioResults)
        cleanup = [ordered]@{ status = $(if ($Remaining.Count -eq 0) { 'PASS' } else { 'BLOCKED' }); remaining_artifacts = @($Remaining) }
        blocked_reason = $(if ($status -eq 'PASS') { $null } else { (@($blocked) -join ';') })
        started_at = $started.ToString('o')
        finished_at = [datetimeoffset]::UtcNow.ToString('o')
    }
    $parent = Split-Path -Parent ([IO.Path]::GetFullPath($OutputPath))
    if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Path $parent | Out-Null }
    [IO.File]::WriteAllText([IO.Path]::GetFullPath($OutputPath), ($document | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
    Write-Output "v0.20.0 M2 Docker live status=$status host=windows_host output=$OutputPath"
    if ($status -ne 'PASS') { exit 2 }
}

$facts = @{
    tree = ('0' * 40); dirty = @(); cli_hash = ('0' * 64); cli_version = ''; cli_policy_digest = ('0' * 64); cli_authority_digest = ('0' * 64); endpoint_authority_digest = ('0' * 64)
    daemon_version = ''; api_version = ''; daemon_os = ''; daemon_arch = ''; storage_driver = ''
    service_root_authority_digest = ('0' * 64); control_root_authority_digest = ('0' * 64); image_id = "sha256:$('0' * 64)"; manifest_digest = "sha256:$('0' * 64)"; config_digest = "sha256:$('0' * 64)"
    identity_hash = ('0' * 64); test_source_hash = ('0' * 64); command_hash = ('0' * 64); test_binary_hash = ('0' * 64); run_log_hash = ('0' * 64)
}
$probePath = Join-Path $repo 'target/v0200-m2-live/zen-agent-live-probe'
$projected_log_max_bytes = 1MB

try {
    if (-not $IsWindows) { Add-Blocked 'host_not_windows' }
    $actualSha = (git -C $repo rev-parse HEAD 2>$null).Trim()
    if ($actualSha -cne $CandidateSha) { Add-Blocked "candidate_sha_mismatch:$actualSha" }
    $candidateTree = (git -C $repo rev-parse "$CandidateSha`^{tree}" 2>$null).Trim()
    if ($candidateTree -cmatch '^[0-9a-f]{40}$') { $facts.tree = $candidateTree }
    $facts.dirty = @((git -C $repo status --porcelain) | ForEach-Object { ([string]$_).Substring(3).Replace('\','/') })
    if ($facts.dirty.Count -ne 0) { Add-Blocked 'dirty_tree' }
    if (-not [IO.Path]::IsPathRooted($DockerCliPath) -or -not (Test-Path -LiteralPath $DockerCliPath -PathType Leaf)) { Add-Blocked 'docker_cli_invalid' }
    else { $facts.cli_hash = Get-Sha256 $DockerCliPath }
    if (-not [IO.Path]::IsPathRooted($CliTrustRoot) -or -not (Test-Path -LiteralPath $CliTrustRoot -PathType Container)) { Add-Blocked 'cli_trust_root_invalid' }
    else {
        $canonicalCli = [IO.Path]::GetFullPath($DockerCliPath)
        $canonicalTrust = [IO.Path]::GetFullPath($CliTrustRoot).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
        if (-not $canonicalCli.StartsWith($canonicalTrust, [StringComparison]::OrdinalIgnoreCase)) { Add-Blocked 'docker_cli_outside_trust_root' }
    }
    if ([string]::IsNullOrWhiteSpace($AllowedCliOwner)) { Add-Blocked 'cli_owner_missing' }
    if ([string]::IsNullOrWhiteSpace($AllowedCliWritePrincipal)) { Add-Blocked 'cli_write_principal_missing' }
    if ($Endpoint -cne 'npipe:////./pipe/docker_engine') { Add-Blocked 'remote_or_unknown_endpoint' }
    if ([string]::IsNullOrWhiteSpace($AllowedEndpointOwner)) { Add-Blocked 'endpoint_owner_missing' }
    if (-not [IO.Path]::IsPathRooted($PipeServerPath) -or -not (Test-Path -LiteralPath $PipeServerPath -PathType Leaf)) { Add-Blocked 'pipe_server_invalid' }
    elseif ((Get-Sha256 $PipeServerPath) -cne $PipeServerSha256) { Add-Blocked 'pipe_server_hash_mismatch' }
    if (-not [IO.Path]::IsPathRooted($ServiceRoot) -or -not (Test-Path -LiteralPath $ServiceRoot -PathType Container)) { Add-Blocked 'service_root_invalid' }
    if ([string]::IsNullOrWhiteSpace($AllowedServiceRootPrincipal)) { Add-Blocked 'service_root_principal_missing' }
    if (-not (Test-Path -LiteralPath $ImageIdentityManifest -PathType Leaf)) { Add-Blocked 'identity_manifest_missing' }
    else { $facts.identity_hash = Get-Sha256 $ImageIdentityManifest }
    $facts.test_source_hash = Get-Sha256 (Join-Path $repo 'crates/zen-agent-adapters/tests/v0200_m2_docker_live.rs')
    $commandText = 'cargo test -j 1 -p zen-agent-adapters --test v0200_m2_docker_live docker_live_matrix --features full -- --ignored --exact --nocapture'
    $facts.command_hash = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($commandText))).ToLowerInvariant()
    $rustc = Get-Command rustc -ErrorAction Stop
    $probeSource = Join-Path $repo 'packaging/sandbox/v0.20.0/live-probe.rs'
    New-Item -ItemType Directory -Force -Path (Split-Path -Parent $probePath) | Out-Null
    & $rustc.Source '+1.91.1' '--edition' '2021' '--target' 'x86_64-unknown-linux-musl' '-C' 'linker=rust-lld' '-C' 'target-feature=+crt-static' '-C' 'opt-level=2' '-C' 'strip=symbols' $probeSource '-o' $probePath
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $probePath -PathType Leaf)) { Add-Blocked 'live_probe_build_failed' }
} catch { Add-Blocked "prerequisite_error:$($_.Exception.Message)" }

$scenarioResults = @($scenarios | ForEach-Object { [ordered]@{ id = $_; outcome = 'BLOCKED'; positive_control = 'BLOCKED'; duration_ms = 0; raw_log_sha256 = ('0' * 64) } })
$remaining = @()
if ($blocked.Count -eq 0) {
    $resultPath = Join-Path ([IO.Path]::GetTempPath()) ("zen-m2-live-{0}.json" -f [guid]::NewGuid().ToString('N'))
    $projectedLogPath = Join-Path ([IO.Path]::GetTempPath()) ("zen-m2-live-{0}.projected.log" -f [guid]::NewGuid().ToString('N'))
    $hostileEnvironmentNames = @(
        'DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY',
        'DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG',
        'DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS',
        'DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY',
        'http_proxy','https_proxy','all_proxy','no_proxy'
    )
    $savedHostileEnvironment = @{}
    try {
        $env:ZEN_AGENT_M2_DOCKER_LIVE = '1'; $env:ZEN_AGENT_M2_LIVE_RESULT = $resultPath
        $env:ZEN_AGENT_M2_DOCKER_CLI = $DockerCliPath; $env:ZEN_AGENT_M2_ENDPOINT = $Endpoint
        $env:ZEN_AGENT_M2_CLI_TRUST_ROOT = [IO.Path]::GetFullPath($CliTrustRoot)
        $env:ZEN_AGENT_M2_CLI_OWNER = $AllowedCliOwner; $env:ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL = $AllowedCliWritePrincipal
        $env:ZEN_AGENT_M2_PIPE_SERVER_PATH = [IO.Path]::GetFullPath($PipeServerPath); $env:ZEN_AGENT_M2_PIPE_SERVER_SHA256 = $PipeServerSha256
        $env:ZEN_AGENT_M2_IMAGE_DIGEST = $ImageDigest; $env:ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST = [IO.Path]::GetFullPath($ImageIdentityManifest)
        $env:ZEN_AGENT_M2_SERVICE_ROOT = [IO.Path]::GetFullPath($ServiceRoot); $env:ZEN_AGENT_M2_ENDPOINT_OWNER = $AllowedEndpointOwner
        $env:ZEN_AGENT_M2_SERVICE_OWNER = $AllowedServiceRootPrincipal
        $env:ZEN_AGENT_M2_LIVE_PROBE = $probePath
        foreach ($name in $hostileEnvironmentNames) {
            $entry = Get-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
            if ($null -ne $entry) {
                $savedHostileEnvironment[$name] = $entry.Value
                Remove-Item -LiteralPath "Env:$name"
            }
        }
        try {
            $cargoArguments = @('test','-j','1','-p','zen-agent-adapters','--test','v0200_m2_docker_live','docker_live_matrix','--features','full','--','--ignored','--exact','--nocapture')
            $cargoExitCode = Invoke-BoundedRedactedProcess $projectedLogPath $projected_log_max_bytes (Get-Command cargo -ErrorAction Stop).Source $cargoArguments ''
        } catch {
            Add-Blocked "live_log_projection_failed:$($_.Exception.Message)"
            $cargoExitCode = 2
        }
        if (-not (Test-Path -LiteralPath $projectedLogPath -PathType Leaf)) { Add-Blocked 'projected_log_missing' }
        elseif ((Get-Item -LiteralPath $projectedLogPath).Length -gt $projected_log_max_bytes) { Add-Blocked 'projected_log_too_large' }
        else { $facts.run_log_hash = Get-Sha256 $projectedLogPath }
        if ($cargoExitCode -ne 0 -or -not (Test-Path -LiteralPath $resultPath)) { Add-Blocked 'live_test_failed' }
        else {
            $live = Get-Content -Raw -LiteralPath $resultPath | ConvertFrom-Json
            $scenarioResults = @($live.scenarios)
            $remaining = @($live.remaining_artifacts)
            foreach ($name in @('cli_version','daemon_version','api_version','daemon_os','daemon_arch','storage_driver','image_id','manifest_digest','config_digest','test_binary_hash','cli_policy_digest','cli_authority_digest','endpoint_authority_digest','service_root_authority_digest','control_root_authority_digest')) { $facts[$name] = [string]$live.$name }
        }
    } finally {
        foreach ($name in $savedHostileEnvironment.Keys) {
            Set-Item -LiteralPath "Env:$name" -Value $savedHostileEnvironment[$name]
        }
        Remove-Item Env:ZEN_AGENT_M2_DOCKER_LIVE,Env:ZEN_AGENT_M2_LIVE_RESULT,Env:ZEN_AGENT_M2_DOCKER_CLI,Env:ZEN_AGENT_M2_CLI_TRUST_ROOT,Env:ZEN_AGENT_M2_CLI_OWNER,Env:ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL,Env:ZEN_AGENT_M2_ENDPOINT,Env:ZEN_AGENT_M2_PIPE_SERVER_PATH,Env:ZEN_AGENT_M2_PIPE_SERVER_SHA256,Env:ZEN_AGENT_M2_IMAGE_DIGEST,Env:ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST,Env:ZEN_AGENT_M2_SERVICE_ROOT,Env:ZEN_AGENT_M2_ENDPOINT_OWNER,Env:ZEN_AGENT_M2_SERVICE_OWNER,Env:ZEN_AGENT_M2_LIVE_PROBE -ErrorAction SilentlyContinue
        if (Test-Path -LiteralPath $resultPath) { Remove-Item -LiteralPath $resultPath -Force }
        if (Test-Path -LiteralPath $projectedLogPath) { Remove-Item -LiteralPath $projectedLogPath -Force }
    }
}

$actualScenarioIds = @($scenarioResults | ForEach-Object { [string]$_.id } | Sort-Object)
$expectedScenarioIds = @($scenarios | Sort-Object)
if (($actualScenarioIds -join "`n") -cne ($expectedScenarioIds -join "`n")) { Add-Blocked 'scenario_registry_mismatch' }
if (@($scenarioResults | Where-Object { $_.outcome -ne 'PASS' -or $_.positive_control -ne 'PASS' }).Count -ne 0) { Add-Blocked 'scenario_failure' }
Write-Evidence $scenarioResults $remaining $facts
