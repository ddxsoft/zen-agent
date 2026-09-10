[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][ValidatePattern('^[a-z0-9./_-]+@sha256:[0-9a-f]{64}$')][string]$ImageDigest,
    [Parameter(Mandatory)][string]$OutputPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$output = if ([IO.Path]::IsPathRooted($OutputPath)) { [IO.Path]::GetFullPath($OutputPath) } else { [IO.Path]::GetFullPath((Join-Path $repo $OutputPath)) }
$outputParent = Split-Path -Parent $output
[IO.Directory]::CreateDirectory($outputParent) | Out-Null
$ownerToken = [guid]::NewGuid().ToString('N')
$containerName = "zen-agent-m0-$ownerToken"
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) $containerName
$snapshot = Join-Path $tempRoot 'snapshot'
$rawPath = Join-Path $tempRoot 'raw.log'
$containerId = $null
$scenarios = [Collections.Generic.List[object]]::new()
$blockedReason = $null
$cleanupStatus = 'BLOCKED'
$remaining = [Collections.Generic.List[string]]::new()

$requiredScenarioIds = @(
    'docker_cli_identity_allowed','docker_local_daemon_only','docker_image_prepulled_by_digest',
    'docker_create_inspect_before_start','docker_source_read_allowed','docker_source_write_denied',
    'docker_tmpfs_write_allowed','docker_tmpfs_limit_enforced','docker_ipv4_tcp_denied',
    'docker_ipv6_tcp_denied','docker_udp_denied','docker_dns_denied','docker_pid_limit_enforced',
    'docker_memory_limit_enforced','docker_single_start_attempt','docker_cleanup_complete'
)

function Get-Sha256Text([string]$Text) {
    $bytes = [Text.Encoding]::UTF8.GetBytes($Text)
    $hash = [Security.Cryptography.SHA256]::HashData($bytes)
    return [Convert]::ToHexString($hash).ToLowerInvariant()
}

function Add-Scenario([string]$Id, [string]$Outcome, [int]$ExitCode, [datetimeoffset]$Started, [string]$Raw) {
    $script:scenarios.Add([ordered]@{
        id = $Id; outcome = $Outcome; exit_code = $ExitCode
        started_at = $Started.ToUniversalTime().ToString('o')
        finished_at = [datetimeoffset]::UtcNow.ToString('o')
        raw_output_sha256 = Get-Sha256Text $Raw
    })
}

function Invoke-Docker([string]$DockerPath, [string[]]$Arguments) {
    $contextArguments = @('--context','default') + $Arguments
    $lines = @(& $DockerPath @contextArguments 2>&1)
    return [ordered]@{ ExitCode = $LASTEXITCODE; Text = ($lines -join "`n") }
}

function Get-BlockedReason([string]$Message) {
    $singleLine = ($Message -replace '[\r\n]+',' ').Trim()
    if ($singleLine -match '^(candidate_sha_mismatch:[0-9a-f]{40}|workspace_not_clean|hostile_control_environment:[A-Z_]+|image_not_prepulled|container_id_invalid|container_inspect_failed|prestart_inspection_mismatch|owner_token_mismatch|cap_drop_missing|no_new_privileges_missing|probe_scenario_failed:[a-z0-9_]+)$') {
        return $Matches[1]
    }
    if ($singleLine.StartsWith('non_local_daemon:')) { return 'non_local_daemon' }
    if ($singleLine.StartsWith('docker_version_failed:')) { return 'docker_version_failed' }
    if ($singleLine.StartsWith('container_create_failed:')) { return 'container_create_failed' }
    if ($singleLine.StartsWith('probe_failed:')) { return 'probe_process_failed' }
    return "probe_infrastructure_error:$(Get-Sha256Text $singleLine)"
}

function Write-Evidence([string]$Status, [string]$DockerVersion, [string]$EngineVersion, [string]$MechanismFilesystem) {
    $document = [ordered]@{
        schema_revision = 'v0.20.0-m0-feasibility-v1'
        platform = 'docker'
        status = $Status
        candidate_sha = $CandidateSha
        dirty_paths = @((git -C $repo status --porcelain) | ForEach-Object { ([string]$_).Substring(3).Replace('\','/') })
        runner = [ordered]@{
            os = [System.Runtime.InteropServices.RuntimeInformation]::OSDescription
            os_build_or_kernel = [Environment]::OSVersion.VersionString
            architecture = [System.Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
            identity = if ($env:CI_RUNNER_ID) { $env:CI_RUNNER_ID } else { 'unprotected-local-runner' }
            toolchain = "docker_cli=$DockerVersion engine=$EngineVersion"
        }
        mechanism = [ordered]@{
            filesystem = $MechanismFilesystem
            network = 'docker_network_none'
            process = 'docker_create_inspect_start_once'
            resources = 'docker_pids_memory_cpu_tmpfs_limits'
        }
        scenarios = @($script:scenarios)
        cleanup = [ordered]@{ status = $script:cleanupStatus; remaining_artifacts = @($script:remaining) }
        blocked_reason = $script:blockedReason
    }
    $json = $document | ConvertTo-Json -Depth 20
    [IO.File]::WriteAllText($output, $json + "`n", [Text.UTF8Encoding]::new($false))
}

$dockerVersion = 'unavailable'
$engineVersion = 'unavailable'
$filesystemMechanism = 'service_owned_snapshot_readonly_bind'

try {
    [IO.Directory]::CreateDirectory($snapshot) | Out-Null
    [IO.File]::WriteAllText((Join-Path $snapshot 'source-sentinel.txt'), 'm0', [Text.UTF8Encoding]::new($false))
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'probe-v0.20.0-m0-docker-payload.py') -Destination (Join-Path $snapshot 'probe.py')

    $actualSha = (git -C $repo rev-parse HEAD).Trim()
    if ($actualSha -cne $CandidateSha) { throw "candidate_sha_mismatch:$actualSha" }
    $dirty = @(git -C $repo status --porcelain)
    if ($dirty.Count -ne 0) { throw 'workspace_not_clean' }
    foreach ($name in @('DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG')) {
        if (-not [string]::IsNullOrEmpty([Environment]::GetEnvironmentVariable($name))) { throw "hostile_control_environment:$name" }
    }

    $dockerCommand = @(Get-Command docker -CommandType Application -ErrorAction Stop)[0]
    $dockerPath = [IO.Path]::GetFullPath($dockerCommand.Source)
    $started = [datetimeoffset]::UtcNow
    $version = Invoke-Docker $dockerPath @('version','--format','{{json .}}')
    if ($version.ExitCode -ne 0) { throw "docker_version_failed:$($version.Text)" }
    $dockerVersion = (Get-FileHash -LiteralPath $dockerPath -Algorithm SHA256).Hash.ToLowerInvariant()
    Add-Scenario 'docker_cli_identity_allowed' 'PASS' 0 $started "$dockerPath`n$($version.Text)"

    $context = Invoke-Docker $dockerPath @('context','inspect','default','--format','{{json .Endpoints.docker.Host}}')
    if ($context.ExitCode -ne 0 -or $context.Text -notmatch '^("?)(npipe:|unix:)') { throw "non_local_daemon:$($context.Text)" }
    $engineVersion = $version.Text
    Add-Scenario 'docker_local_daemon_only' 'PASS' 0 ([datetimeoffset]::UtcNow) $context.Text

    $image = Invoke-Docker $dockerPath @('image','inspect',$ImageDigest,'--format','{{json .Id}}')
    if ($image.ExitCode -ne 0) { throw 'image_not_prepulled' }
    $imageId = $image.Text | ConvertFrom-Json
    Add-Scenario 'docker_image_prepulled_by_digest' 'PASS' 0 ([datetimeoffset]::UtcNow) $image.Text

    $mountSource = $snapshot
    $createArgs = @(
        'create','--name',$containerName,'--network','none','--read-only','--cap-drop','ALL',
        '--security-opt','no-new-privileges','--pids-limit','32','--memory','134217728','--cpus','1',
        '--tmpfs','/tmp:rw,noexec,nosuid,size=16777216',
        '--mount',"type=bind,source=$mountSource,target=/workspace,readonly",
        '--label',"zen-agent.m0.owner=$ownerToken",'--entrypoint','python3',$ImageDigest,
        '-B','/workspace/probe.py'
    )
    $created = Invoke-Docker $dockerPath $createArgs
    if ($created.ExitCode -ne 0) { throw "container_create_failed:$($created.Text)" }
    $containerId = $created.Text.Trim()
    if ($containerId -notmatch '^[0-9a-f]{12,64}$') { throw 'container_id_invalid' }

    $inspect = Invoke-Docker $dockerPath @('inspect',$containerId)
    if ($inspect.ExitCode -ne 0) { throw 'container_inspect_failed' }
    $inspectJson = ($inspect.Text | ConvertFrom-Json)[0]
    if ($inspectJson.State.Running -or $inspectJson.HostConfig.NetworkMode -ne 'none' -or -not $inspectJson.HostConfig.ReadonlyRootfs) { throw 'prestart_inspection_mismatch' }
    if ($inspectJson.Image -cne $imageId) { throw 'image_identity_mismatch' }
    if ($inspectJson.Config.Labels.'zen-agent.m0.owner' -ne $ownerToken) { throw 'owner_token_mismatch' }
    if (@($inspectJson.Config.Entrypoint).Count -ne 1 -or $inspectJson.Config.Entrypoint[0] -ne 'python3') { throw 'entrypoint_mismatch' }
    if (-not (@($inspectJson.HostConfig.CapDrop) -contains 'ALL')) { throw 'cap_drop_missing' }
    if (-not (@($inspectJson.HostConfig.SecurityOpt) -contains 'no-new-privileges')) { throw 'no_new_privileges_missing' }
    if ($inspectJson.HostConfig.PidsLimit -ne 32) { throw 'pids_limit_mismatch' }
    if ($inspectJson.HostConfig.Memory -ne 134217728) { throw 'memory_limit_mismatch' }
    if ($inspectJson.HostConfig.NanoCpus -ne 1000000000) { throw 'cpu_limit_mismatch' }
    $workspaceMount = @($inspectJson.Mounts | Where-Object { $_.Destination -eq '/workspace' })
    if ($workspaceMount.Count -ne 1 -or $workspaceMount[0].RW) { throw 'workspace_mount_mismatch' }
    Add-Scenario 'docker_create_inspect_before_start' 'PASS' 0 ([datetimeoffset]::UtcNow) $inspect.Text

    $start = Invoke-Docker $dockerPath @('start','--attach',$containerId)
    [IO.File]::WriteAllText($rawPath, $start.Text, [Text.UTF8Encoding]::new($false))
    if ($start.ExitCode -ne 0) { throw "probe_failed:$($start.Text)" }
    $probe = $start.Text | ConvertFrom-Json
    foreach ($id in $requiredScenarioIds | Where-Object { $_ -notin @('docker_cli_identity_allowed','docker_local_daemon_only','docker_image_prepulled_by_digest','docker_create_inspect_before_start','docker_single_start_attempt','docker_cleanup_complete') }) {
        $entry = @($probe.scenarios | Where-Object { $_.id -eq $id })
        if ($entry.Count -ne 1 -or $entry[0].outcome -ne 'PASS') { throw "probe_scenario_failed:$id" }
        Add-Scenario $id 'PASS' 0 ([datetimeoffset]::UtcNow) ($entry[0] | ConvertTo-Json -Compress)
    }
    Add-Scenario 'docker_single_start_attempt' 'PASS' 0 ([datetimeoffset]::UtcNow) $start.Text
} catch {
    $blockedReason = Get-BlockedReason ([string]$_.Exception.Message)
} finally {
    if ($containerId) {
        $dockerResolved = @(Get-Command docker -CommandType Application -ErrorAction SilentlyContinue)[0]
        if ($dockerResolved) { $null = @(& $dockerResolved.Source rm -f -- $containerId 2>&1) }
    }
    if (Test-Path -LiteralPath $tempRoot) { Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue }
    $leftover = @()
    $dockerResolved = @(Get-Command docker -CommandType Application -ErrorAction SilentlyContinue)[0]
    if ($dockerResolved) { $leftover = @(& $dockerResolved.Source ps -a --filter "label=zen-agent.m0.owner=$ownerToken" --format '{{.ID}}' 2>$null) }
    if ($leftover.Count -eq 0 -and -not (Test-Path -LiteralPath $tempRoot)) {
        $cleanupStatus = 'PASS'
        Add-Scenario 'docker_cleanup_complete' 'PASS' 0 ([datetimeoffset]::UtcNow) 'no remaining artifacts'
    } else {
        foreach ($item in $leftover) { $remaining.Add([string]$item) }
        if (Test-Path -LiteralPath $tempRoot) { $remaining.Add($tempRoot) }
    }
    $complete = @($scenarios | ForEach-Object { $_.id })
    foreach ($missingId in @($requiredScenarioIds | Where-Object { $_ -notin $complete })) {
        $reason = if ($blockedReason) { $blockedReason } else { 'cleanup_not_proven' }
        Add-Scenario $missingId 'BLOCKED' 1 ([datetimeoffset]::UtcNow) "not_executed_after_block:$reason"
    }
    $complete = @($scenarios | ForEach-Object { $_.id })
    $status = if (-not $blockedReason -and $cleanupStatus -eq 'PASS' -and (@($requiredScenarioIds | Where-Object { $_ -notin $complete }).Count -eq 0)) { 'PASS' } else { 'BLOCKED' }
    if ($status -eq 'BLOCKED' -and -not $blockedReason) { $blockedReason = 'required_scenario_missing' }
    Write-Evidence $status $dockerVersion $engineVersion $filesystemMechanism
}

if ($blockedReason) {
    Write-Error "v0.20.0 M0 Docker feasibility BLOCKED: $blockedReason"
    exit 1
}
Write-Output "v0.20.0 M0 Docker feasibility PASS evidence=$output"
