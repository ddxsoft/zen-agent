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
$started = [datetimeoffset]::UtcNow
$blocked = [Collections.Generic.List[string]]::new()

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

if ($env:OS -ne 'Windows_NT') { $blocked.Add('not_windows') }
$actualSha = (git -C $repo rev-parse HEAD).Trim()
if ($actualSha -cne $CandidateSha) { $blocked.Add("candidate_sha_mismatch:$actualSha") }
$dirty = @(git -C $repo status --porcelain)
if ($dirty.Count -ne 0) { $blocked.Add('workspace_not_clean') }

$principal = [Security.Principal.WindowsPrincipal]::new([Security.Principal.WindowsIdentity]::GetCurrent())
$isAdmin = $principal.IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)
if (-not $isAdmin) { $blocked.Add('wfp_policy_privilege_unavailable') }
if ([string]::IsNullOrWhiteSpace($env:CI_RUNNER_ID)) { $blocked.Add('protected_runner_identity_missing') }

$volume = Get-Volume -DriveLetter ([IO.Path]::GetPathRoot($repo).Substring(0,1)) -ErrorAction SilentlyContinue
if (-not $volume -or $volume.FileSystemType -ne 'NTFS') { $blocked.Add('ntfs_required') }
foreach ($serviceName in @('bfe','mpssvc')) {
    $service = Get-Service -Name $serviceName -ErrorAction SilentlyContinue
    if (-not $service -or $service.Status -ne 'Running') { $blocked.Add("service_unavailable:$serviceName") }
}

$nativeLibrary = @'
using System;
using System.Runtime.InteropServices;
public static class ZenM0NativeLibrary {
    [DllImport("kernel32", CharSet=CharSet.Unicode, SetLastError=true)]
    public static extern IntPtr LoadLibrary(string name);
    [DllImport("kernel32", CharSet=CharSet.Ansi, SetLastError=true)]
    public static extern IntPtr GetProcAddress(IntPtr module, string name);
}
'@
try {
    Add-Type -TypeDefinition $nativeLibrary -ErrorAction Stop
    $userenv = [ZenM0NativeLibrary]::LoadLibrary('userenv.dll')
    $kernel32 = [ZenM0NativeLibrary]::LoadLibrary('kernel32.dll')
    foreach ($entry in @(
        @($userenv,'CreateAppContainerProfile'),
        @($userenv,'DeriveAppContainerSidFromAppContainerName'),
        @($userenv,'DeleteAppContainerProfile'),
        @($kernel32,'InitializeProcThreadAttributeList'),
        @($kernel32,'UpdateProcThreadAttribute'),
        @($kernel32,'CreateProcessW')
    )) {
        if ($entry[0] -eq [IntPtr]::Zero -or [ZenM0NativeLibrary]::GetProcAddress($entry[0], [string]$entry[1]) -eq [IntPtr]::Zero) {
            $blocked.Add("native_api_missing:$($entry[1])")
        }
    }
} catch {
    $blocked.Add('native_api_probe_failed')
}

# M0 does not accept API presence as enforcement evidence. Until a protected
# runner executes the disposable AppContainer + WFP child harness, every
# required isolation scenario remains BLOCKED.
$blocked.Add('appcontainer_wfp_execution_harness_not_qualified')
$reason = ($blocked | Select-Object -Unique) -join ';'
$scenarios = foreach ($id in $scenarioIds) {
    [ordered]@{
        id = $id; outcome = 'BLOCKED'; exit_code = 1
        started_at = $started.ToUniversalTime().ToString('o')
        finished_at = [datetimeoffset]::UtcNow.ToString('o')
        raw_output_sha256 = Get-TextHash "$id`n$reason"
    }
}
$document = [ordered]@{
    schema_revision = 'v0.20.0-m0-feasibility-v1'
    platform = 'windows_native'
    status = 'BLOCKED'
    candidate_sha = $CandidateSha
    dirty_paths = @($dirty | ForEach-Object { ([string]$_).Substring(3).Replace('\','/') })
    runner = [ordered]@{
        os = [Runtime.InteropServices.RuntimeInformation]::OSDescription
        os_build_or_kernel = [Environment]::OSVersion.VersionString
        architecture = [Runtime.InteropServices.RuntimeInformation]::OSArchitecture.ToString()
        identity = if ($env:CI_RUNNER_ID) { $env:CI_RUNNER_ID } else { 'unprotected-local-runner' }
        toolchain = $PSVersionTable.PSVersion.ToString()
    }
    mechanism = [ordered]@{
        filesystem = 'appcontainer_sid_staging_acl_candidate'
        network = 'appcontainer_wfp_network_deny_candidate'
        process = 'restricted_token_job_object_suspended_candidate'
        resources = 'job_object_limits_candidate'
    }
    scenarios = @($scenarios)
    cleanup = [ordered]@{ status = 'PASS'; remaining_artifacts = @() }
    blocked_reason = $reason
}
[IO.File]::WriteAllText($output, ($document | ConvertTo-Json -Depth 20) + "`n", [Text.UTF8Encoding]::new($false))
Write-Error "v0.20.0 M0 Windows native feasibility BLOCKED: $reason"
exit 1
