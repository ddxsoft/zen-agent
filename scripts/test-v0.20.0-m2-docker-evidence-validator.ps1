[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$validator = Join-Path $PSScriptRoot 'validate-v0.20.0-m2-docker-evidence.ps1'
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("zen-m2-validator-{0}" -f [guid]::NewGuid().ToString('N'))
$sha = 'a' * 40; $tree = 'b' * 40; $digest = 'c' * 64
$scenarioIds = @(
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

function Assert-True([bool]$Condition, [string]$Reason) { if (-not $Condition) { throw "m2.validator_test.$Reason" } }
function Write-Json($Value, [string]$Path) { [IO.File]::WriteAllText($Path, ($Value | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false)) }
function New-Evidence([string]$HostKind) {
    $os = if ($HostKind -eq 'windows_host') { 'Windows' } else { 'Linux' }
    return [ordered]@{
        schema_revision = 'v0.20.0-m2-docker-live-v1'; host_kind = $HostKind; status = 'PASS'
        candidate = [ordered]@{ sha = $sha; tree = $tree; dirty_paths = @() }
        runner = [ordered]@{ identity = 'unprotected-local-runner'; os = $os; os_build_or_kernel = 'test'; architecture = 'x86_64' }
        docker = [ordered]@{ cli_path = $(if ($HostKind -eq 'windows_host') { 'C:\docker.exe' } else { '/usr/bin/docker' }); cli_trust_root = $(if ($HostKind -eq 'windows_host') { 'C:\' } else { '/usr' }); cli_sha256 = $digest; cli_policy_digest = $digest; cli_authority_digest = $digest; cli_version = '27.3.1'; endpoint = $(if ($HostKind -eq 'windows_host') { 'npipe:////./pipe/docker_engine' } else { 'unix:///var/run/docker.sock' }); endpoint_authority_digest = $digest; daemon_version = '27.3.1'; api_version = '1.47'; os = 'linux'; architecture = 'amd64'; storage_driver = 'overlay2' }
        service_root = [ordered]@{ path = $(if ($HostKind -eq 'windows_host') { 'C:\service' } else { '/var/lib/zen-agent' }); authority_digest = $digest; control_root_authority_digest = $digest }
        image = [ordered]@{ repo_digest = "agentos/runner@sha256:$digest"; id = "sha256:$digest"; manifest_digest = "sha256:$digest"; config_digest = "sha256:$digest"; identity_manifest_sha256 = $digest }
        test = [ordered]@{ source_sha256 = $digest; command_sha256 = $digest; executable_sha256 = $digest; raw_log_sha256 = $digest }
        scenarios = @($scenarioIds | ForEach-Object { [ordered]@{ id = $_; outcome = 'PASS'; positive_control = 'PASS'; duration_ms = 1; raw_log_sha256 = $digest } })
        cleanup = [ordered]@{ status = 'PASS'; remaining_artifacts = @() }
        blocked_reason = $null; started_at = '2026-09-12T00:00:00Z'; finished_at = '2026-09-12T00:00:01Z'
    }
}
function Invoke-Validator([string]$Windows, [string]$Gate = 'Development', [string]$Linux = '') {
    $previous = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $arguments = @('-NoProfile','-File',$validator,'-WindowsEvidence',$Windows,'-Gate',$Gate)
        if (-not [string]::IsNullOrWhiteSpace($Linux)) { $arguments += @('-LinuxEvidence',$Linux) }
        $lines = & (Join-Path $PSHOME 'pwsh.exe') @arguments 2>&1
        return [pscustomobject]@{ Code = $LASTEXITCODE; Text = ($lines -join "`n") }
    } finally { $ErrorActionPreference = $previous }
}
function Assert-PairRejected([string]$Name, [scriptblock]$Mutate) {
    $windows = New-Evidence 'windows_host'; $linux = New-Evidence 'linux_host'
    & $Mutate $windows $linux
    $windowsPath = Join-Path $tempRoot 'pair-windows.json'; $linuxPath = Join-Path $tempRoot 'pair-linux.json'
    Write-Json $windows $windowsPath; Write-Json $linux $linuxPath
    $result = Invoke-Validator $windowsPath 'CrossPlatform' $linuxPath
    Assert-True ($result.Code -ne 0 -and -not $result.Text.Contains('decision=PAIR_PASS')) "pair_mutation_accepted:$Name"
}
function Assert-Rejected([string]$Name, [scriptblock]$Mutate) {
    $windows = New-Evidence 'windows_host'
    & $Mutate $windows
    Write-Json $windows (Join-Path $tempRoot 'windows.json')
    $result = Invoke-Validator (Join-Path $tempRoot 'windows.json')
    Assert-True ($result.Code -ne 0 -and -not $result.Text.Contains('decision=DEV_PASS')) "mutation_accepted:$Name"
}

New-Item -ItemType Directory -Path $tempRoot | Out-Null
try {
    $windowsPath = Join-Path $tempRoot 'windows.json'
    Write-Json (New-Evidence 'windows_host') $windowsPath
    $valid = Invoke-Validator $windowsPath
    Assert-True ($valid.Code -eq 0 -and $valid.Text.Contains('decision=DEV_PASS')) "windows_evidence_rejected:$($valid.Text)"
    Assert-True (-not $valid.Text.Contains('QUALIFIED_PASS')) 'qualification_decision_emitted'

    $linuxPath = Join-Path $tempRoot 'linux.json'
    Write-Json (New-Evidence 'linux_host') $linuxPath
    $pair = Invoke-Validator $windowsPath 'CrossPlatform' $linuxPath
    Assert-True ($pair.Code -eq 0 -and $pair.Text.Contains('decision=PAIR_PASS')) "complete_pair_rejected:$($pair.Text)"
    Assert-True (-not $pair.Text.Contains('QUALIFIED_PASS')) 'pair_claimed_qualification'
    $missingLinux = Invoke-Validator $windowsPath 'CrossPlatform'
    Assert-True ($missingLinux.Code -ne 0 -and -not $missingLinux.Text.Contains('decision=PAIR_PASS')) 'cross_platform_without_linux_accepted'

    Assert-Rejected dirty { param($w,$l) $w.candidate.dirty_paths = @('changed') }
    Assert-Rejected duplicate { param($w,$l) $w.scenarios += $w.scenarios[0] }
    Assert-Rejected missing { param($w,$l) $w.scenarios = @($w.scenarios | Select-Object -Skip 1) }
    Assert-Rejected positive_control { param($w,$l) $w.scenarios[0].positive_control = 'BLOCKED' }
    Assert-Rejected schema { param($w,$l) $w.schema_revision = 'future' }
    Assert-Rejected cleanup { param($w,$l) $w.cleanup.remaining_artifacts = @('container:x'); $w.cleanup.status = 'BLOCKED' }
    Assert-Rejected candidate_sha { param($w) $w.candidate.sha = 'bad' }
    Assert-Rejected candidate_tree { param($w) $w.candidate.tree = 'bad' }
    Assert-Rejected image { param($w) $w.image.id = 'bad' }
    Assert-Rejected manifest { param($w) $w.image.identity_manifest_sha256 = 'bad' }
    Assert-Rejected test_source { param($w) $w.test.source_sha256 = 'bad' }
    Assert-Rejected test_command { param($w) $w.test.command_sha256 = 'bad' }
    Assert-Rejected raw_hash { param($w,$l) $w.scenarios[0].raw_log_sha256 = 'bad' }
    Assert-Rejected cli_authority { param($w,$l) $w.docker.cli_authority_digest = '0' * 64 }
    Assert-Rejected cli_policy { param($w,$l) $w.docker.cli_policy_digest = '0' * 64 }
    Assert-Rejected service_authority { param($w,$l) $w.service_root.authority_digest = '0' * 64 }
    Assert-Rejected run_log { param($w,$l) $w.test.raw_log_sha256 = '0' * 64 }
    Assert-Rejected unknown_field { param($w,$l) $w | Add-Member injected $true }
    Assert-Rejected injected_decision { param($w,$l) $w | Add-Member decision 'QUALIFIED_PASS' }

    Assert-PairRejected sha { param($w,$l) $l.candidate.sha = 'd' * 40 }
    Assert-PairRejected tree { param($w,$l) $l.candidate.tree = 'd' * 40 }
    Assert-PairRejected image { param($w,$l) $l.image.id = 'sha256:' + ('d' * 64) }
    Assert-PairRejected manifest { param($w,$l) $l.image.identity_manifest_sha256 = 'd' * 64 }
    Assert-PairRejected test_source { param($w,$l) $l.test.source_sha256 = 'd' * 64 }
    Assert-PairRejected test_command { param($w,$l) $l.test.command_sha256 = 'd' * 64 }

    $unknownGate = Invoke-Validator $windowsPath 'Qualification'
    Assert-True ($unknownGate.Code -ne 0 -and -not $unknownGate.Text.Contains('QUALIFIED_PASS')) 'qualification_mode_accepted'
    Write-Output 'v0.20.0 M2 Docker evidence validator tests status=PASS cases=30 gates=windows-development,cross-platform-pair'
} finally {
    if (Test-Path -LiteralPath $tempRoot) { Remove-Item -LiteralPath $tempRoot -Recurse -Force }
}
