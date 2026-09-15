[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$Image,
    [Parameter(Mandatory)][string]$EvidenceDirectory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceRoot = [IO.Path]::GetFullPath((Join-Path $repo $EvidenceDirectory))
$blocked = [Collections.Generic.List[string]]::new()
$cases = @(
    'oneshot_exit_zero','oneshot_nonzero','process_session_lifecycle',
    'snapshot_only_intent_cleanup','pre_prepared_container_cleanup',
    'prepared_restart_cleanup','starting_ambiguity_cleanup',
    'terminal_audit_failure_denies_admission'
)

function Add-Blocked([string]$Reason) {
    $clean = ($Reason -replace '[\r\n\x00-\x1f]', '_')
    if ($clean.Length -gt 160) { $clean = $clean.Substring(0, 160) }
    if (-not $blocked.Contains($clean)) { $blocked.Add($clean) }
}

function Get-RequiredEnvironment([string]$Name) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrWhiteSpace($value)) { Add-Blocked "missing_environment:$Name"; return '' }
    return $value
}

function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return ('0' * 64) }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Protect-ServiceDirectory([string]$Path, [Security.Principal.SecurityIdentifier]$Sid) {
    New-Item -ItemType Directory -Force -Path $Path | Out-Null
    $acl = [Security.AccessControl.DirectorySecurity]::new()
    $acl.SetOwner($Sid)
    $acl.SetAccessRuleProtection($true, $false)
    [void]$acl.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new(
        $Sid,
        [Security.AccessControl.FileSystemRights]::FullControl,
        [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit',
        [Security.AccessControl.PropagationFlags]::None,
        [Security.AccessControl.AccessControlType]::Allow
    ))
    $directory = [IO.DirectoryInfo]::new($Path)
    [IO.FileSystemAclExtensions]::SetAccessControl($directory, $acl)
}

$started = [DateTimeOffset]::UtcNow
$resultPath = Join-Path $evidenceRoot 'evidence.json'
$stdoutPath = Join-Path $evidenceRoot 'stdout.log'
$stderrPath = Join-Path $evidenceRoot 'stderr.log'
$probePath = Join-Path $repo 'target/v0200-m5-live/zen-agent-live-probe'
$head = ''
$tree = ''
$dirty = @()
$dockerIdentity = $null
$exitCode = 2
$durationMs = 0
$containerResidueCount = -1
$filesystemResidueCount = -1
$dockerCli = ''
$identityManifest = ''

try {
    $repoPrefix = $repo.TrimEnd([IO.Path]::DirectorySeparatorChar, [IO.Path]::AltDirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $evidenceRoot.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'evidence directory must remain below the repository root'
    }
    New-Item -ItemType Directory -Force -Path $evidenceRoot | Out-Null
    $head = (git -C $repo rev-parse HEAD).Trim()
    $tree = (git -C $repo rev-parse 'HEAD^{tree}').Trim()
    $dirty = @((git -C $repo status --porcelain) | ForEach-Object { ([string]$_).Substring(3).Replace('\', '/') })
    if ($dirty.Count -ne 0) { Add-Blocked 'dirty_tree' }

    $dockerCli = Get-RequiredEnvironment 'ZEN_AGENT_M2_DOCKER_CLI'
    $cliTrustRoot = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_TRUST_ROOT'
    $cliOwners = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_OWNER'
    $cliWriters = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL'
    $endpoint = Get-RequiredEnvironment 'ZEN_AGENT_M2_ENDPOINT'
    $endpointOwners = Get-RequiredEnvironment 'ZEN_AGENT_M2_ENDPOINT_OWNER'
    $pipeServer = Get-RequiredEnvironment 'ZEN_AGENT_M2_PIPE_SERVER_PATH'
    $pipeServerHash = Get-RequiredEnvironment 'ZEN_AGENT_M2_PIPE_SERVER_SHA256'
    $identityManifest = Get-RequiredEnvironment 'ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST'

    foreach ($path in @($dockerCli, $pipeServer, $identityManifest)) {
        if (-not [string]::IsNullOrWhiteSpace($path) -and -not (Test-Path -LiteralPath $path -PathType Leaf)) {
            Add-Blocked "required_file_missing:$path"
        }
    }
    if ($blocked.Count -eq 0 -and (Get-Sha256 $pipeServer) -cne $pipeServerHash.ToLowerInvariant()) {
        Add-Blocked 'pipe_server_digest_mismatch'
    }

    if ($blocked.Count -eq 0) {
        $identity = Get-Content -Raw -LiteralPath $identityManifest | ConvertFrom-Json
        if ($identity.image -cne $Image) { Add-Blocked 'image_identity_mismatch' }
        $dockerIdentity = ((& $dockerCli '--host' $endpoint 'version' '--format' '{{json .}}' 2>&1) -join "`n") | ConvertFrom-Json
        if ($LASTEXITCODE -ne 0 -or $null -eq $dockerIdentity.Server) { Add-Blocked 'docker_daemon_unavailable' }
    }

    if ($blocked.Count -eq 0) {
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $probePath) | Out-Null
        & rustc '+1.91.1' '--edition' '2021' '--target' 'x86_64-unknown-linux-musl' '-C' 'linker=rust-lld' '-C' 'target-feature=+crt-static' '-C' 'opt-level=2' '-C' 'strip=symbols' (Join-Path $repo 'packaging/sandbox/v0.20.0/live-probe.rs') '-o' $probePath
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $probePath -PathType Leaf)) { Add-Blocked 'live_probe_build_failed' }
    }

    if ($blocked.Count -eq 0) {
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        Protect-ServiceDirectory $evidenceRoot $sid
        foreach ($case in $cases) { Protect-ServiceDirectory (Join-Path $evidenceRoot $case) $sid }

        $env:ZEN_AGENT_M5_DOCKER_LIVE = '1'
        $env:ZEN_AGENT_M4_DOCKER_LIVE = '1'
        $env:ZEN_AGENT_M4_IMAGE = $Image
        $env:ZEN_AGENT_M4_EVIDENCE_ROOT = $evidenceRoot
        $env:ZEN_AGENT_M4_DOCKER_CLI = $dockerCli
        $env:ZEN_AGENT_M4_CLI_TRUST_ROOT = $cliTrustRoot
        $env:ZEN_AGENT_M4_CLI_OWNERS = $cliOwners
        $env:ZEN_AGENT_M4_CLI_WRITERS = $cliWriters
        $env:ZEN_AGENT_M4_CLI_VERSIONS = "$($dockerIdentity.Client.Version);$($dockerIdentity.Server.Version)"
        $env:ZEN_AGENT_M4_ENDPOINT = $endpoint
        $env:ZEN_AGENT_M4_ENDPOINT_OWNERS = $endpointOwners
        $env:ZEN_AGENT_M4_PIPE_SERVER_PATH = $pipeServer
        $env:ZEN_AGENT_M4_PIPE_SERVER_SHA256 = $pipeServerHash
        $env:ZEN_AGENT_M4_IMAGE_IDENTITY_MANIFEST = [IO.Path]::GetFullPath($identityManifest)
        $env:ZEN_AGENT_M4_LIVE_PROBE = [IO.Path]::GetFullPath($probePath)
        $env:ZEN_AGENT_M4_SERVICE_OWNER = $sid.Value
        $env:ZEN_AGENT_M4_SERVICE_WRITERS = $sid.Value

        foreach ($name in @('DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY','DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY','http_proxy','https_proxy','all_proxy','no_proxy')) {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
        }

        $cargo = (Get-Command cargo -ErrorAction Stop).Source
        $arguments = @('test','-j','1','-p','zen-agent-app','--lib','sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate','--','--ignored','--exact','--nocapture')
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $process = Start-Process -FilePath $cargo -ArgumentList $arguments -WorkingDirectory $repo -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
        $clock.Stop()
        $durationMs = $clock.ElapsedMilliseconds
        $exitCode = $process.ExitCode
        if ($exitCode -ne 0) { Add-Blocked "live_test_exit:$exitCode" }
        if (((Get-Item $stdoutPath).Length + (Get-Item $stderrPath).Length) -gt 1MB) { Add-Blocked 'live_log_too_large' }

        $residue = @(& $dockerCli '--host' $endpoint 'ps' '--all' '--quiet' '--filter' 'label=io.zen-agent.schema=v0.20.0-m2' 2>$null)
        if ($LASTEXITCODE -ne 0) { Add-Blocked 'residue_query_failed' }
        else { $containerResidueCount = @($residue | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Sort-Object -Unique).Count }
        $filesystemResidueCount = 0
        foreach ($case in $cases) {
            $dockerRoot = Join-Path $evidenceRoot "$case/sandbox/docker"
            if (Test-Path -LiteralPath $dockerRoot -PathType Container) {
                $entries = @(Get-ChildItem -LiteralPath $dockerRoot -Force)
                if ($entries.Count -gt 256) { Add-Blocked 'filesystem_residue_inventory_unbounded'; break }
                $filesystemResidueCount += $entries.Count
            }
        }
        if (($containerResidueCount + $filesystemResidueCount) -ne 0) { Add-Blocked 'nonzero_residue' }
    }
} catch {
    Add-Blocked "prerequisite_error:$($_.Exception.Message)"
}

$status = if ($blocked.Count -eq 0 -and $exitCode -eq 0 -and ($containerResidueCount + $filesystemResidueCount) -eq 0) { 'PASS' } else { 'DOCKER_GATE_PENDING' }
$evidence = [ordered]@{
    schema_revision = 'v0.20.0-m5-docker-live-v1'
    status = $status
    candidate = [ordered]@{ sha = $head; tree = $tree; dirty_paths = $dirty }
    docker = [ordered]@{ executable = $dockerCli; executable_sha256 = Get-Sha256 $dockerCli; identity = $dockerIdentity; image = $Image; identity_manifest_sha256 = Get-Sha256 $identityManifest }
    cargo = [ordered]@{ command = 'cargo test -j 1 -p zen-agent-app --lib sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate -- --ignored --exact --nocapture'; exit_code = $exitCode; duration_ms = $durationMs }
    logs = [ordered]@{ stdout_sha256 = Get-Sha256 $stdoutPath; stderr_sha256 = Get-Sha256 $stderrPath }
    residue = [ordered]@{ containers = $containerResidueCount; filesystem_entries = $filesystemResidueCount }
    blocked_reasons = @($blocked)
    started_at = $started.ToString('o')
    finished_at = [DateTimeOffset]::UtcNow.ToString('o')
}
[IO.File]::WriteAllText($resultPath, ($evidence | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
Write-Output "v0.20.0 M5 Docker live status=$status evidence=$resultPath"
if ($status -ne 'PASS') { exit 2 }
