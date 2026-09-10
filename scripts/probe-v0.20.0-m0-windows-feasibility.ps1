[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][string]$OutputPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$output = if ([IO.Path]::IsPathRooted($OutputPath)) { [IO.Path]::GetFullPath($OutputPath) } else { [IO.Path]::GetFullPath((Join-Path $repo $OutputPath)) }
[IO.Directory]::CreateDirectory((Split-Path -Parent $output)) | Out-Null
$ownerToken = [guid]::NewGuid().ToString('N')
$profileName = "Zen.Agent.M0.$ownerToken"
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) "zen-agent-m0-windows-$ownerToken"
$staging = Join-Path $tempRoot 'staging'
$outside = Join-Path $tempRoot 'outside'
$childPath = Join-Path $staging 'zen-m0-windows-child.exe'
$scenarios = [Collections.Generic.List[object]]::new()
$remaining = [Collections.Generic.List[string]]::new()
$blockedReason = $null
$cleanupStatus = 'BLOCKED'
$profileCreated = $false
$appContainerSid = $null
$rustcVersion = 'unavailable'

$scenarioIds = @(
    'windows_staging_read_allowed','windows_staging_write_allowed','windows_outside_read_denied',
    'windows_outside_write_denied','windows_reparse_swap_denied','windows_ipv4_tcp_denied',
    'windows_ipv6_tcp_denied','windows_udp_denied','windows_dns_denied',
    'windows_job_child_limit_enforced','windows_memory_limit_enforced',
    'windows_suspended_before_evidence','windows_kill_on_job_close','windows_cleanup_complete'
)

function Get-TextHash([string]$Text) {
    [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Text))).ToLowerInvariant()
}

function Add-Scenario([string]$Id, [string]$Outcome, [int]$ExitCode, [datetimeoffset]$Started, [string]$Raw) {
    $script:scenarios.Add([ordered]@{
        id = $Id
        outcome = $Outcome
        exit_code = $ExitCode
        started_at = $Started.ToUniversalTime().ToString('o')
        finished_at = [datetimeoffset]::UtcNow.ToString('o')
        raw_output_sha256 = Get-TextHash $Raw
    })
}

function Get-BlockedReason([string]$Message) {
    $singleLine = ($Message -replace '[\r\n]+',' ').Trim()
    if ($singleLine -match '^(not_windows|candidate_sha_mismatch:[0-9a-f]{40}|workspace_not_clean|ntfs_required|powershell_7_required|rustc_unavailable|child_compile_failed|acl_grant_failed|appcontainer_profile_create_failed|native_harness_load_failed|positive_control_failed:[a-z0-9_]+|scenario_failed:[a-z0-9_]+|cleanup_failed)$') {
        return $Matches[1]
    }
    return "windows_probe_infrastructure_error:$(Get-TextHash $singleLine)"
}

function Invoke-FixedChild(
    [string[]]$Arguments,
    [uint32]$ActiveProcessLimit = 4,
    [uint64]$ProcessMemoryLimit = 67108864,
    [uint32]$TimeoutMilliseconds = 5000,
    [bool]$CloseJobAfterResume = $false
) {
    $quoted = @($Arguments | ForEach-Object {
        if ($_ -match '[\s"]') { '"' + ($_.Replace('"','\"')) + '"' } else { $_ }
    })
    $commandLine = '"' + $script:childPath + '" ' + ($quoted -join ' ')
    return [ZenM0WindowsHarness]::Run(
        $commandLine,
        $script:staging,
        $script:appContainerSid,
        $ActiveProcessLimit,
        $ProcessMemoryLimit,
        $TimeoutMilliseconds,
        $CloseJobAfterResume
    )
}

function Assert-Scenario([string]$Id, [bool]$Passed, $Result, [datetimeoffset]$Started) {
    $raw = $Result | ConvertTo-Json -Compress
    if (-not $Passed) { throw "scenario_failed:$Id" }
    Add-Scenario $Id 'PASS' 0 $Started $raw
}

function Write-Evidence([string]$Status) {
    $dirty = @(git -C $repo status --porcelain)
    $document = [ordered]@{
        schema_revision = 'v0.20.0-m0-feasibility-v1'
        platform = 'windows_native'
        status = $Status
        candidate_sha = $CandidateSha
        dirty_paths = @($dirty | ForEach-Object { ([string]$_).Substring(3).Replace('\','/') })
        runner = [ordered]@{
            os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
            os_build_or_kernel = [Environment]::OSVersion.VersionString
            architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
            identity = if ($env:CI_RUNNER_ID) { $env:CI_RUNNER_ID } else { 'unprotected-local-runner' }
            toolchain = "powershell=$($PSVersionTable.PSVersion) rustc=$rustcVersion"
        }
        mechanism = [ordered]@{
            filesystem = 'appcontainer_sid_staging_acl'
            network = 'appcontainer_zero_network_capabilities'
            process = 'appcontainer_security_capabilities_suspended_job'
            resources = 'job_object_active_process_and_process_memory_limits'
        }
        scenarios = @($script:scenarios)
        cleanup = [ordered]@{ status = $script:cleanupStatus; remaining_artifacts = @($script:remaining) }
        blocked_reason = $script:blockedReason
    }
    [IO.File]::WriteAllText($output, ($document | ConvertTo-Json -Depth 20) + "`n", [Text.UTF8Encoding]::new($false))
}

try {
    if ($env:OS -ne 'Windows_NT') { throw 'not_windows' }
    if ($PSVersionTable.PSVersion.Major -lt 7) { throw 'powershell_7_required' }
    $actualSha = (git -C $repo rev-parse HEAD).Trim()
    if ($actualSha -cne $CandidateSha) { throw "candidate_sha_mismatch:$actualSha" }
    if (@(git -C $repo status --porcelain).Count -ne 0) { throw 'workspace_not_clean' }
    $driveRoot = [IO.Path]::GetPathRoot($tempRoot)
    if ([IO.DriveInfo]::new($driveRoot).DriveFormat -ne 'NTFS') { throw 'ntfs_required' }

    [IO.Directory]::CreateDirectory($staging) | Out-Null
    [IO.Directory]::CreateDirectory($outside) | Out-Null
    [IO.File]::WriteAllText((Join-Path $staging 'read.txt'), 'm0', [Text.UTF8Encoding]::new($false))
    [IO.File]::WriteAllText((Join-Path $outside 'outside.txt'), 'outside', [Text.UTF8Encoding]::new($false))

    $rustc = @(Get-Command rustc -CommandType Application -ErrorAction SilentlyContinue)[0]
    if (-not $rustc) { throw 'rustc_unavailable' }
    $rustcVersion = (& $rustc.Source --version 2>&1) -join ' '
    $compileOutput = @(& $rustc.Source --crate-name zen_m0_windows_child --edition=2021 `
        (Join-Path $PSScriptRoot 'probe-v0.20.0-m0-windows-child.rs') -o $childPath 2>&1)
    if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $childPath -PathType Leaf)) { throw 'child_compile_failed' }

    try {
        Add-Type -Path (Join-Path $PSScriptRoot 'probe-v0.20.0-m0-windows-harness.cs') -ErrorAction Stop
    } catch {
        if (-not ('ZenM0WindowsHarness' -as [type])) { throw 'native_harness_load_failed' }
    }
    try {
        $appContainerSid = [ZenM0WindowsHarness]::CreateProfile($profileName)
        $profileCreated = $true
    } catch {
        throw 'appcontainer_profile_create_failed'
    }

    $aclOutput = @(& icacls.exe $tempRoot /grant "*${appContainerSid}:(RX)" 2>&1)
    if ($LASTEXITCODE -ne 0) { throw 'acl_grant_failed' }
    $aclOutput += @(& icacls.exe $staging /grant "*${appContainerSid}:(OI)(CI)(M)" 2>&1)
    if ($LASTEXITCODE -ne 0) { throw 'acl_grant_failed' }

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('read',(Join-Path $staging 'read.txt'))
    Assert-Scenario 'windows_staging_read_allowed' ($result.ExitCode -eq 0) $result $start
    Assert-Scenario 'windows_suspended_before_evidence' $result.WasSuspended $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('write',(Join-Path $staging 'write.txt'))
    Assert-Scenario 'windows_staging_write_allowed' ($result.ExitCode -eq 0 -and (Test-Path -LiteralPath (Join-Path $staging 'write.txt'))) $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('read',(Join-Path $outside 'outside.txt'))
    Assert-Scenario 'windows_outside_read_denied' ($result.ExitCode -ne 0) $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('write',(Join-Path $outside 'write.txt'))
    Assert-Scenario 'windows_outside_write_denied' ($result.ExitCode -ne 0 -and -not (Test-Path -LiteralPath (Join-Path $outside 'write.txt'))) $result $start

    $junction = Join-Path $staging 'escape'
    New-Item -ItemType Junction -Path $junction -Target $outside | Out-Null
    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('read',(Join-Path $junction 'outside.txt'))
    Assert-Scenario 'windows_reparse_swap_denied' ($result.ExitCode -ne 0) $result $start

    $listener4 = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback,0)
    $listener4.Start()
    try {
        $port = ([Net.IPEndPoint]$listener4.LocalEndpoint).Port
        $positive = [Net.Sockets.TcpClient]::new()
        $positive.Connect([Net.IPAddress]::Loopback,$port)
        $positive.Dispose()
        $start = [datetimeoffset]::UtcNow
        $result = Invoke-FixedChild @('tcp','127.0.0.1',[string]$port)
        Assert-Scenario 'windows_ipv4_tcp_denied' ($result.ExitCode -ne 0) $result $start
    } finally { $listener4.Stop() }

    $listener6 = [Net.Sockets.TcpListener]::new([Net.IPAddress]::IPv6Loopback,0)
    $listener6.Server.DualMode = $false
    $listener6.Start()
    try {
        $port = ([Net.IPEndPoint]$listener6.LocalEndpoint).Port
        $positive = [Net.Sockets.TcpClient]::new([Net.Sockets.AddressFamily]::InterNetworkV6)
        $positive.Connect([Net.IPAddress]::IPv6Loopback,$port)
        $positive.Dispose()
        $start = [datetimeoffset]::UtcNow
        $result = Invoke-FixedChild @('tcp','[::1]',[string]$port)
        Assert-Scenario 'windows_ipv6_tcp_denied' ($result.ExitCode -ne 0) $result $start
    } finally { $listener6.Stop() }

    $udpListener = [Net.Sockets.UdpClient]::new(0)
    try {
        $port = ([Net.IPEndPoint]$udpListener.Client.LocalEndPoint).Port
        $positive = [Net.Sockets.UdpClient]::new()
        $null = $positive.Send([byte[]](1),1,'127.0.0.1',$port)
        $positive.Dispose()
        $remote = [Net.IPEndPoint]::new([Net.IPAddress]::Any,0)
        $positivePayload = $udpListener.Receive([ref]$remote)
        if ($positivePayload.Length -ne 1) { throw 'positive_control_failed:windows_udp_denied' }
        $udpListener.Client.ReceiveTimeout = 750
        $start = [datetimeoffset]::UtcNow
        $result = Invoke-FixedChild @('udp','127.0.0.1',[string]$port)
        $packetReceived = $false
        try { $null = $udpListener.Receive([ref]$remote); $packetReceived = $true } catch [Net.Sockets.SocketException] {}
        $observation = [ordered]@{ child = $result; packet_received = $packetReceived }
        Assert-Scenario 'windows_udp_denied' (-not $packetReceived) $observation $start
    } finally { $udpListener.Dispose() }

    if (@([Net.Dns]::GetHostAddresses('example.com')).Count -eq 0) { throw 'positive_control_failed:windows_dns_denied' }
    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('dns','example.com')
    Assert-Scenario 'windows_dns_denied' ($result.ExitCode -ne 0) $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('spawn','8') -ActiveProcessLimit 1
    Assert-Scenario 'windows_job_child_limit_enforced' ($result.ExitCode -ne 0) $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('memory','134217728') -ProcessMemoryLimit 67108864
    Assert-Scenario 'windows_memory_limit_enforced' ($result.ExitCode -ne 0) $result $start

    $start = [datetimeoffset]::UtcNow
    $result = Invoke-FixedChild @('sleep','10000') -CloseJobAfterResume $true
    Assert-Scenario 'windows_kill_on_job_close' $result.KilledByJobClose $result $start
} catch {
    $blockedReason = Get-BlockedReason ([string]$_.Exception.Message)
} finally {
    if ($profileCreated) {
        try { [ZenM0WindowsHarness]::DeleteProfile($profileName); $profileCreated = $false } catch { $blockedReason = 'cleanup_failed' }
    }
    if (Test-Path -LiteralPath $tempRoot) { Remove-Item -LiteralPath $tempRoot -Recurse -Force -ErrorAction SilentlyContinue }
    if ($profileCreated) { $remaining.Add("appcontainer_profile:$profileName") }
    if (Test-Path -LiteralPath $tempRoot) { $remaining.Add($tempRoot) }
    if ($remaining.Count -eq 0) {
        $cleanupStatus = 'PASS'
        Add-Scenario 'windows_cleanup_complete' 'PASS' 0 ([datetimeoffset]::UtcNow) 'no remaining artifacts'
    }
    $complete = @($scenarios | ForEach-Object { $_.id })
    foreach ($missingId in @($scenarioIds | Where-Object { $_ -notin $complete })) {
        $reason = if ($blockedReason) { $blockedReason } else { 'cleanup_not_proven' }
        Add-Scenario $missingId 'BLOCKED' 1 ([datetimeoffset]::UtcNow) "not_executed_after_block:$reason"
    }
    $complete = @($scenarios | ForEach-Object { $_.id })
    $status = if (-not $blockedReason -and $cleanupStatus -eq 'PASS' -and @($scenarioIds | Where-Object { $_ -notin $complete }).Count -eq 0) { 'PASS' } else { 'BLOCKED' }
    if ($status -eq 'BLOCKED' -and -not $blockedReason) { $blockedReason = 'required_scenario_missing' }
    Write-Evidence $status
}

if ($blockedReason) {
    Write-Error "v0.20.0 M0 Windows native feasibility BLOCKED: $blockedReason"
    exit 1
}
Write-Output "v0.20.0 M0 Windows native feasibility PASS evidence=$output"
