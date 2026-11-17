$ErrorActionPreference='Stop'
$logs='docs/plans/v0.24.0/evidence/m0/logs'
function Read-Json([string]$name) {Get-Content -LiteralPath "$logs/$name.json" -Encoding UTF8 -Raw|ConvertFrom-Json}
function Require([bool]$condition,[string]$message) {if(-not $condition){throw $message}}
$unit=Get-Content -LiteralPath "$logs/t32-approval-unit.log" -Encoding Unicode -Raw
Require ($unit.Contains('2 passed; 2 failed; 0 ignored') -and $unit.Contains('SKIP: file symlink fixture') -and $unit.Contains('team.migration_required') -and (Read-Json 't32-approval-unit').exit_code -eq 101) 'Unit evidence drift'
$memory=Get-Content -LiteralPath "$logs/t32-memory.log" -Encoding Unicode -Raw
Require ($memory.Contains('4 passed; 0 failed; 0 ignored') -and (Read-Json 't32-memory').exit_code -eq 0) 'Memory evidence drift'
$mobile=(& (Join-Path $PSScriptRoot 'summarize-tests.ps1') -Prefix 't32-mobile' -Exact|Out-String)|ConvertFrom-Json
Require ($mobile.targets.Count -eq 2 -and $mobile.targets[0].passed -eq 1 -and $mobile.targets[1].passed -eq 0) 'Mobile discovery drift'
foreach($id in @('t32-approval-recovery-r01','t32-approval-interruption-r01')) {
 $binding=Read-Json "$id-binding"
 $algorithm=[Security.Cryptography.SHA256]::Create()
 try {$hash=[BitConverter]::ToString($algorithm.ComputeHash([IO.File]::ReadAllBytes((Join-Path (Get-Location) "$logs/$id-source.rs")))).Replace('-','').ToLowerInvariant()}finally{$algorithm.Dispose()}
 Require ($hash -eq $binding.probe_sha256 -and (Read-Json "$id-compile").exit_code -eq 0 -and (Read-Json "$id-run").exit_code -eq 0) "Observation/provenance drift $id"
}
$recovery=Read-Json 't32-approval-recovery-r01-data'
Require ($recovery.local_prepared -eq 1 -and $recovery.local_repeat -eq 0 -and $recovery.epoch_unchanged -and $recovery.migration_backup_matches_prepared -and $recovery.rollback_overwrite_refused) 'Recovery metadata drift'
foreach($state in @($recovery.after,$recovery.rollback,$recovery.restored)){Require ($state.active_legacy_requests -eq 0 -and $state.remembered -eq 0 -and $state.history_tasks -eq 1) 'Unsafe recovery state'}
$interruption=Read-Json 't32-approval-interruption-r01-data'
Require ($interruption.kill_requested_after_observed_backup_verified -and $interruption.marker_after_child_exit.phase -eq 'BACKUP_VERIFIED' -and $interruption.backup_matches -and $interruption.active_requests -eq 0 -and $interruption.remembered -eq 0 -and $interruption.inactive_audit -eq 2 -and $interruption.history_tasks -eq 1 -and $interruption.repeat_kind -eq 'AlreadyFenced') 'Interruption observation drift'
$audit=[ordered]@{utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);cargo_passed=7;cargo_failed=2;internal_skip_counted_as_cargo_pass=1;validated_test_passed=6;zero_discovery_targets=@('mobile_restart_smoke');observation_programs_passed=2;provenance_checked=$true;approved_minimum_version=$null;old_binary='NOT_RUN';future_schema='NOT_IMPLEMENTED';interpretation='consistency only; M0 version/recovery decisions remain blocked'}
$audit|ConvertTo-Json -Depth 5|Set-Content -LiteralPath "$logs/t32-results-audit.json" -Encoding UTF8
$audit|ConvertTo-Json -Depth 5
