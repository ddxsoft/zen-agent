[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$WindowsEvidence,
    [string]$LinuxEvidence = '',
    [Parameter(Mandatory)][ValidateSet('Development','CrossPlatform')][string]$Gate
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$requiredScenarios = @(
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

function Assert-Evidence([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m2.docker_evidence.$Reason" }
}
function Assert-ExactFields($Object, [string[]]$Allowed, [string]$Label) {
    Assert-Evidence ($null -ne $Object) "missing_object:$Label"
    $actual = @($Object.PSObject.Properties.Name | Sort-Object)
    $expected = @($Allowed | Sort-Object)
    Assert-Evidence (($actual -join "`n") -ceq ($expected -join "`n")) "unknown_or_missing_fields:$Label"
}
function Assert-Digest([string]$Value, [string]$Label, [bool]$Prefix = $false) {
    $pattern = if ($Prefix) { '^sha256:[0-9a-f]{64}$' } else { '^[0-9a-f]{64}$' }
    Assert-Evidence ($Value -cmatch $pattern) "digest:$Label"
}
function Resolve-EvidencePath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $repo $Path))
}
function Read-Evidence([string]$Path, [string]$HostKind) {
    $resolved = Resolve-EvidencePath $Path
    Assert-Evidence (Test-Path -LiteralPath $resolved -PathType Leaf) "file_missing:$HostKind"
    $file = Get-Item -LiteralPath $resolved
    Assert-Evidence ($file.Length -gt 0 -and $file.Length -le 2097152) "file_size:$HostKind"
    $doc = Get-Content -Raw -LiteralPath $resolved | ConvertFrom-Json
    Assert-ExactFields $doc @('schema_revision','host_kind','status','candidate','runner','docker','service_root','image','test','scenarios','cleanup','blocked_reason','started_at','finished_at') $HostKind
    Assert-Evidence ($doc.schema_revision -ceq 'v0.20.0-m2-docker-live-v1') "schema:$HostKind"
    Assert-Evidence ($doc.host_kind -ceq $HostKind) "host_kind:$HostKind"
    Assert-Evidence ($doc.status -in @('PASS','BLOCKED')) "status:$HostKind"
    Assert-ExactFields $doc.candidate @('sha','tree','dirty_paths') "candidate:$HostKind"
    Assert-Evidence ([string]$doc.candidate.sha -cmatch '^[0-9a-f]{40}$') "candidate_sha:$HostKind"
    Assert-Evidence ([string]$doc.candidate.tree -cmatch '^[0-9a-f]{40}$') "candidate_tree:$HostKind"
    Assert-Evidence (@($doc.candidate.dirty_paths).Count -le 256) "dirty_paths_bound:$HostKind"
    Assert-ExactFields $doc.runner @('identity','os','os_build_or_kernel','architecture') "runner:$HostKind"
    Assert-Evidence (-not [string]::IsNullOrWhiteSpace([string]$doc.runner.identity) -and ([string]$doc.runner.identity).Length -le 256) "runner_identity:$HostKind"
    $expectedOs = if ($HostKind -eq 'windows_host') { 'Windows' } else { 'Linux' }
    Assert-Evidence ([string]$doc.runner.os -ceq $expectedOs) "runner_os:$HostKind"
    Assert-ExactFields $doc.docker @('cli_path','cli_trust_root','cli_sha256','cli_policy_digest','cli_authority_digest','cli_version','endpoint','endpoint_authority_digest','daemon_version','api_version','os','architecture','storage_driver') "docker:$HostKind"
    Assert-Digest ([string]$doc.docker.cli_sha256) "cli:$HostKind"
    Assert-Digest ([string]$doc.docker.cli_policy_digest) "cli_policy:$HostKind"
    Assert-Digest ([string]$doc.docker.cli_authority_digest) "cli_authority:$HostKind"
    Assert-Digest ([string]$doc.docker.endpoint_authority_digest) "endpoint:$HostKind"
    if ($HostKind -eq 'windows_host') { Assert-Evidence ([string]$doc.docker.endpoint -ceq 'npipe:////./pipe/docker_engine') "endpoint:$HostKind" }
    else { Assert-Evidence ([string]$doc.docker.endpoint -cmatch '^unix:///[^\s]+$') "endpoint:$HostKind" }
    Assert-ExactFields $doc.service_root @('path','authority_digest','control_root_authority_digest') "service_root:$HostKind"
    Assert-Digest ([string]$doc.service_root.authority_digest) "service_root:$HostKind"
    Assert-Digest ([string]$doc.service_root.control_root_authority_digest) "control_root:$HostKind"
    Assert-ExactFields $doc.image @('repo_digest','id','manifest_digest','config_digest','identity_manifest_sha256') "image:$HostKind"
    Assert-Evidence ([string]$doc.image.repo_digest -cmatch '^[^@\s]+@sha256:[0-9a-f]{64}$') "repo_digest:$HostKind"
    Assert-Digest ([string]$doc.image.id) "image_id:$HostKind" $true
    Assert-Digest ([string]$doc.image.manifest_digest) "manifest:$HostKind" $true
    Assert-Digest ([string]$doc.image.config_digest) "config:$HostKind" $true
    Assert-Digest ([string]$doc.image.identity_manifest_sha256) "identity_manifest:$HostKind"
    Assert-ExactFields $doc.test @('source_sha256','command_sha256','executable_sha256','raw_log_sha256') "test:$HostKind"
    Assert-Digest ([string]$doc.test.source_sha256) "test_source:$HostKind"
    Assert-Digest ([string]$doc.test.command_sha256) "test_command:$HostKind"
    Assert-Digest ([string]$doc.test.executable_sha256) "test_executable:$HostKind"
    Assert-Digest ([string]$doc.test.raw_log_sha256) "test_raw_log:$HostKind"
    $ids = @($doc.scenarios | ForEach-Object { [string]$_.id })
    Assert-Evidence ($ids.Count -eq $requiredScenarios.Count -and $ids.Count -eq @($ids | Select-Object -Unique).Count) "duplicate_or_count:$HostKind"
    Assert-Evidence ((@($ids | Sort-Object) -join "`n") -ceq (@($requiredScenarios | Sort-Object) -join "`n")) "scenario_set:$HostKind"
    foreach ($scenario in @($doc.scenarios)) {
        Assert-ExactFields $scenario @('id','outcome','positive_control','duration_ms','raw_log_sha256') "scenario:${HostKind}:$($scenario.id)"
        Assert-Evidence ($scenario.outcome -in @('PASS','BLOCKED')) "scenario_outcome:${HostKind}:$($scenario.id)"
        Assert-Evidence ($scenario.positive_control -in @('PASS','BLOCKED')) "positive_control:${HostKind}:$($scenario.id)"
        Assert-Evidence ([long]$scenario.duration_ms -ge 0 -and [long]$scenario.duration_ms -le 3600000) "duration:${HostKind}:$($scenario.id)"
        Assert-Digest ([string]$scenario.raw_log_sha256) "raw_log:${HostKind}:$($scenario.id)"
    }
    Assert-ExactFields $doc.cleanup @('status','remaining_artifacts') "cleanup:$HostKind"
    Assert-Evidence ($doc.cleanup.status -in @('PASS','BLOCKED') -and @($doc.cleanup.remaining_artifacts).Count -le 256) "cleanup:$HostKind"
    $start = [datetimeoffset]::Parse([string]$doc.started_at); $finish = [datetimeoffset]::Parse([string]$doc.finished_at)
    Assert-Evidence ($finish -ge $start) "time_order:$HostKind"
    if ($doc.status -eq 'PASS') {
        Assert-Evidence (@($doc.candidate.dirty_paths).Count -eq 0) "pass_dirty:$HostKind"
        Assert-Evidence (@($doc.scenarios | Where-Object { $_.outcome -ne 'PASS' -or $_.positive_control -ne 'PASS' }).Count -eq 0) "pass_scenario:$HostKind"
        Assert-Evidence ($doc.cleanup.status -eq 'PASS' -and @($doc.cleanup.remaining_artifacts).Count -eq 0) "pass_cleanup:$HostKind"
        Assert-Evidence ($null -eq $doc.blocked_reason -or [string]::IsNullOrEmpty([string]$doc.blocked_reason)) "pass_reason:$HostKind"
        foreach ($value in @($doc.docker.cli_policy_digest,$doc.docker.cli_authority_digest,$doc.docker.endpoint_authority_digest,$doc.service_root.authority_digest,$doc.service_root.control_root_authority_digest,$doc.test.raw_log_sha256)) {
            Assert-Evidence ([string]$value -cne ('0' * 64)) "pass_observation_digest:$HostKind"
        }
        foreach ($value in @($doc.docker.cli_version,$doc.docker.daemon_version,$doc.docker.api_version,$doc.docker.os,$doc.docker.architecture,$doc.docker.storage_driver)) {
            Assert-Evidence (-not [string]::IsNullOrWhiteSpace([string]$value) -and ([string]$value).Length -le 256) "pass_docker_fact:$HostKind"
        }
    } else {
        Assert-Evidence (-not [string]::IsNullOrWhiteSpace([string]$doc.blocked_reason) -and ([string]$doc.blocked_reason).Length -le 512) "blocked_reason:$HostKind"
    }
    return $doc
}

$windows = Read-Evidence $WindowsEvidence 'windows_host'
$decision = if ($Gate -eq 'Development') {
    if ($windows.status -eq 'PASS') { 'DEV_PASS' } else { 'BLOCKED' }
} else {
    Assert-Evidence (-not [string]::IsNullOrWhiteSpace($LinuxEvidence)) 'file_missing:linux_host'
    $linux = Read-Evidence $LinuxEvidence 'linux_host'
    $pairDecision = if ($windows.status -eq 'PASS' -and $linux.status -eq 'PASS') { 'PAIR_PASS' } else { 'BLOCKED' }
    if ($pairDecision -eq 'PAIR_PASS') {
        Assert-Evidence ([string]$windows.candidate.sha -ceq [string]$linux.candidate.sha) 'mixed_candidate_sha'
        Assert-Evidence ([string]$windows.candidate.tree -ceq [string]$linux.candidate.tree) 'mixed_candidate_tree'
        foreach ($field in @('repo_digest','id','manifest_digest','config_digest','identity_manifest_sha256')) {
            Assert-Evidence ([string]$windows.image.$field -ceq [string]$linux.image.$field) "mixed_image:$field"
        }
        foreach ($field in @('source_sha256','command_sha256')) {
            Assert-Evidence ([string]$windows.test.$field -ceq [string]$linux.test.$field) "mixed_test:$field"
        }
    }
    $pairDecision
}
Write-Output "v0.20.0 M2 Docker evidence decision=$decision gate=$Gate candidate_sha=$($windows.candidate.sha)"
if ($decision -notin @('DEV_PASS','PAIR_PASS')) { exit 2 }
