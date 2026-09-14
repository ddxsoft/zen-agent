[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$Image,
    [Parameter(Mandatory)][string]$EvidenceDirectory
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceRoot = [IO.Path]::GetFullPath((Join-Path $repo $EvidenceDirectory))
$started = [DateTimeOffset]::UtcNow
$blocked = [Collections.Generic.List[string]]::new()

function Add-Blocked([string]$Reason) {
    $clean = ($Reason -replace '[\r\n\x00-\x1f]', '_')
    if ($clean.Length -gt 160) { $clean = $clean.Substring(0, 160) }
    if (-not $blocked.Contains($clean)) { $blocked.Add($clean) }
}

function Get-RequiredEnvironment([string]$Name) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrWhiteSpace($value)) {
        Add-Blocked "missing_environment:$Name"
        return ''
    }
    return $value
}

function Get-Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return ('0' * 64) }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Set-ProtectedServiceDirectoryAcl(
    [string]$Path,
    [Security.Principal.SecurityIdentifier]$Sid
) {
    # DirectorySecurity is stateful after it has been applied. Build a fresh descriptor for
    # every service root so child roots cannot silently retain an inherited DACL.
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetAccessRuleProtection($true, $false)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
        $Sid,
        [Security.AccessControl.FileSystemRights]::FullControl,
        [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit',
        [Security.AccessControl.PropagationFlags]::None,
        [Security.AccessControl.AccessControlType]::Allow
    )
    [void]$security.AddAccessRule($rule)
    $directory = [IO.DirectoryInfo]::new($Path)
    [IO.FileSystemAclExtensions]::SetAccessControl($directory, $security)

    $actual = [IO.FileSystemAclExtensions]::GetAccessControl($directory)
    $actualOwner = $actual.GetOwner([Security.Principal.SecurityIdentifier])
    if (-not $actual.AreAccessRulesProtected -or $actualOwner.Value -cne $Sid.Value) {
        throw "service root authority verification failed: $Path"
    }
}

New-Item -ItemType Directory -Force -Path $evidenceRoot | Out-Null
$resultPath = Join-Path $evidenceRoot 'evidence.json'
$rawLogPath = Join-Path $evidenceRoot 'raw.log'
$stdoutPath = Join-Path $evidenceRoot 'stdout.log'
$stderrPath = Join-Path $evidenceRoot 'stderr.log'
$head = ''
$tree = ''
$dirty = @()
$dockerIdentity = $null
$exitCode = 2
$durationMs = 0
$residueCount = -1
$containerResidueCount = -1
$filesystemResidueCount = -1
$rustcIdentity = $null
$probePath = Join-Path $repo 'target/v0200-m4-live/zen-agent-live-probe'

try {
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

    if ($blocked.Count -eq 0) {
        if (-not (Test-Path -LiteralPath $dockerCli -PathType Leaf)) { Add-Blocked 'docker_cli_missing' }
        if (-not (Test-Path -LiteralPath $pipeServer -PathType Leaf)) { Add-Blocked 'pipe_server_missing' }
        if (-not (Test-Path -LiteralPath $identityManifest -PathType Leaf)) { Add-Blocked 'image_identity_manifest_missing' }
        if ((Get-Sha256 $pipeServer) -cne $pipeServerHash.ToLowerInvariant()) { Add-Blocked 'pipe_server_digest_mismatch' }
    }

    if ($blocked.Count -eq 0) {
        $rustc = Get-Command rustc -ErrorAction Stop
        $rustcIdentity = (& $rustc.Source '--version').Trim()
        New-Item -ItemType Directory -Force -Path (Split-Path -Parent $probePath) | Out-Null
        & $rustc.Source '+1.91.1' '--edition' '2021' '--target' 'x86_64-unknown-linux-musl' '-C' 'linker=rust-lld' '-C' 'target-feature=+crt-static' '-C' 'opt-level=2' '-C' 'strip=symbols' (Join-Path $repo 'packaging/sandbox/v0.20.0/live-probe.rs') '-o' $probePath
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $probePath -PathType Leaf)) { Add-Blocked 'live_probe_build_failed' }
    }

    if ($blocked.Count -eq 0) {
        $dockerIdentityText = & $dockerCli '--host' $endpoint 'version' '--format' '{{json .}}' 2>&1
        if ($LASTEXITCODE -ne 0) { Add-Blocked 'docker_daemon_unavailable' }
        else {
            $dockerIdentity = ($dockerIdentityText -join "`n") | ConvertFrom-Json
            if ($null -eq $dockerIdentity.Server) { Add-Blocked 'docker_server_identity_missing' }
        }
    }

    if ($blocked.Count -eq 0) {
        $identity = Get-Content -Raw -LiteralPath $identityManifest | ConvertFrom-Json
        if ($identity.image -cne $Image) { Add-Blocked 'image_identity_mismatch' }
    }

    if ($blocked.Count -eq 0) {
        $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
        Set-ProtectedServiceDirectoryAcl -Path $evidenceRoot -Sid $sid
        foreach ($case in @('oneshot_exit_zero','oneshot_nonzero','process_session_lifecycle','snapshot_only_intent_cleanup','pre_prepared_container_cleanup','prepared_restart_cleanup','starting_ambiguity_cleanup','terminal_audit_failure_denies_admission')) {
            $caseRoot = Join-Path $evidenceRoot $case
            New-Item -ItemType Directory -Force -Path $caseRoot | Out-Null
            Set-ProtectedServiceDirectoryAcl -Path $caseRoot -Sid $sid
        }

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

        foreach ($name in @(
            'DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY',
            'DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG',
            'DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS',
            'DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY',
            'http_proxy','https_proxy','all_proxy','no_proxy'
        )) {
            Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
        }

        $cargo = (Get-Command cargo -ErrorAction Stop).Source
        $arguments = @(
            'test', '-j', '1', '-p', 'zen-agent-app', '--lib',
            'sandbox_execution::tests::docker_live::docker_coordinator_live_matrix',
            '--', '--ignored', '--exact', '--nocapture'
        )
        $clock = [Diagnostics.Stopwatch]::StartNew()
        $process = Start-Process -FilePath $cargo -ArgumentList $arguments -WorkingDirectory $repo -NoNewWindow -Wait -PassThru -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
        $clock.Stop()
        $durationMs = $clock.ElapsedMilliseconds
        $exitCode = $process.ExitCode
        $stdoutLength = if (Test-Path -LiteralPath $stdoutPath) { (Get-Item -LiteralPath $stdoutPath).Length } else { 0 }
        $stderrLength = if (Test-Path -LiteralPath $stderrPath) { (Get-Item -LiteralPath $stderrPath).Length } else { 0 }
        if (($stdoutLength + $stderrLength) -gt 1MB) {
            Add-Blocked 'live_log_too_large'
        } else {
            $stdout = if ($stdoutLength -gt 0) { [IO.File]::ReadAllBytes($stdoutPath) } else { [byte[]]::new(0) }
            $stderr = if ($stderrLength -gt 0) { [IO.File]::ReadAllBytes($stderrPath) } else { [byte[]]::new(0) }
            $stream = [IO.File]::Open($rawLogPath, [IO.FileMode]::Create, [IO.FileAccess]::Write, [IO.FileShare]::None)
            try {
                $stream.Write($stdout, 0, $stdout.Length)
                $stream.Write($stderr, 0, $stderr.Length)
                $stream.Flush($true)
            } finally { $stream.Dispose() }
        }
        if ($exitCode -ne 0) { Add-Blocked "live_test_exit:$exitCode" }

        $positiveResidue = & $dockerCli '--host' $endpoint 'ps' '--all' '--quiet' '--filter' 'label=io.zen-agent.m4-positive' 2>$null
        $positiveResidueExit = $LASTEXITCODE
        $ownedResidue = & $dockerCli '--host' $endpoint 'ps' '--all' '--quiet' '--filter' 'label=io.zen-agent.schema=v0.20.0-m2' 2>$null
        $ownedResidueExit = $LASTEXITCODE
        if ($positiveResidueExit -ne 0 -or $ownedResidueExit -ne 0) { Add-Blocked 'residue_query_failed' }
        else {
            $combinedResidue = @($positiveResidue) + @($ownedResidue)
            $containerResidueCount = @($combinedResidue | Where-Object { -not [string]::IsNullOrWhiteSpace($_) } | Sort-Object -Unique).Count
            $filesystemResidueCount = 0
            foreach ($case in @('oneshot_exit_zero','oneshot_nonzero','process_session_lifecycle','snapshot_only_intent_cleanup','pre_prepared_container_cleanup','prepared_restart_cleanup','starting_ambiguity_cleanup','terminal_audit_failure_denies_admission')) {
                $dockerRoot = Join-Path $evidenceRoot "$case/sandbox/docker"
                if (Test-Path -LiteralPath $dockerRoot -PathType Container) {
                    $entries = @(Get-ChildItem -LiteralPath $dockerRoot -Force)
                    if ($entries.Count -gt 256) { Add-Blocked 'filesystem_residue_inventory_unbounded'; break }
                    $filesystemResidueCount += $entries.Count
                }
            }
            $residueCount = $containerResidueCount + $filesystemResidueCount
        }
        if ($residueCount -ne 0) { Add-Blocked "residue_count:$residueCount" }
    }
} catch {
    Add-Blocked "prerequisite_error:$($_.Exception.Message)"
}

$status = if ($blocked.Count -eq 0 -and $exitCode -eq 0 -and $residueCount -eq 0) { 'PASS' } else { 'DOCKER_GATE_PENDING' }
$evidence = [ordered]@{
    schema_revision = 'v0.20.0-m4-docker-live-v1'
    status = $status
    candidate = [ordered]@{ sha = $head; tree = $tree; dirty_paths = $dirty }
    powershell = [ordered]@{ version = $PSVersionTable.PSVersion.ToString(); executable = (Get-Process -Id $PID).Path }
    rustc = [ordered]@{ identity = $rustcIdentity; probe_path = $probePath; probe_sha256 = Get-Sha256 $probePath }
    cargo = [ordered]@{ executable = (Get-Command cargo -ErrorAction SilentlyContinue).Source; version = ((cargo --version) -join "`n"); command = 'cargo test -j 1 -p zen-agent-app --lib sandbox_execution::tests::docker_live::docker_coordinator_live_matrix -- --ignored --exact --nocapture'; exit_code = $exitCode; duration_ms = $durationMs }
    docker = [ordered]@{ executable = $dockerCli; executable_sha256 = Get-Sha256 $dockerCli; identity = $dockerIdentity; image = $Image; image_manifest_sha256 = Get-Sha256 $identityManifest }
    test = [ordered]@{ raw_log_sha256 = Get-Sha256 $rawLogPath; residue_count = $residueCount; container_residue_count = $containerResidueCount; filesystem_residue_count = $filesystemResidueCount }
    blocked_reasons = @($blocked)
    started_at = $started.ToString('o')
    finished_at = [DateTimeOffset]::UtcNow.ToString('o')
}
[IO.File]::WriteAllText($resultPath, ($evidence | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
Write-Output "v0.20.0 M4 Docker live status=$status evidence=$resultPath"
if ($status -ne 'PASS') { exit 2 }
