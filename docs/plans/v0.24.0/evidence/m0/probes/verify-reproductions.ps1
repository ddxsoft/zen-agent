$ErrorActionPreference='Stop'
$root='docs/plans/v0.24.0/evidence/m0'
function Read-Record([string]$name) { Get-Content -LiteralPath (Join-Path $root "logs/$name.json") -Raw -Encoding UTF8 | ConvertFrom-Json }
function Require([bool]$condition,[string]$message) { if(-not $condition) { throw $message } }
$targets=@()
foreach($batch in @('t23-app','t23-adapters','t23-domain','t23-channeld')) {
 $summary=(& (Join-Path $PSScriptRoot 'summarize-tests.ps1') -Prefix $batch -Exact | Out-String)|ConvertFrom-Json
 foreach($target in $summary.targets) {
  Require ($null -ne $target.passed -and ($target.passed+$target.failed+$target.ignored) -gt 0) "No discovery $batch/$($target.target)"
  $targets+=$target
 }
}
$passed=($targets|Measure-Object passed -Sum).Sum
$failed=($targets|Measure-Object failed -Sum).Sum
$ignored=($targets|Measure-Object ignored -Sum).Sum
Require ($targets.Count -eq 22 -and $passed -eq 108 -and $failed -eq 1 -and $ignored -eq 0) 'Test count drift'
$snapshots=Read-Record 't23-source-snapshots'
$sourceIds=@($snapshots.records.id)+@('t23-maintenance-r01')
foreach($id in $sourceIds) {
 $binding=Read-Record "$id-binding"
 $algorithm=[Security.Cryptography.SHA256]::Create()
 try { $hash=[BitConverter]::ToString($algorithm.ComputeHash([IO.File]::ReadAllBytes((Join-Path (Get-Location) "$root/logs/$id-source.rs")))).Replace('-','').ToLowerInvariant() } finally { $algorithm.Dispose() }
 Require ($hash -eq $binding.probe_sha256) "Source snapshot mismatch $id"
 Require ((Read-Record "$id-compile").exit_code -eq 0) "Compile failed $id"
 if($id -ne 't23-model-memory-r01') { Require ((Read-Record "$id-run").exit_code -eq 0) "Observation failed $id" }
}
$frontier=Read-Record 't23-frontier-context-r01-data'
Require ($frontier.scenarios.Count -eq 4) 'Missing Frontier mode'
foreach($s in $frontier.scenarios) {
 Require ($s.after_seed_requests[0].early_rule_marker -and $s.after_seed_requests[0].workspace_a -and $s.after_seed_requests[0].network_prohibition) 'Seed constraint absent'
 Require ($s.history_page_has_rule -and $s.history_page_has_p314_nonce) 'History lost'
 if($s.variant -in @('default_rollout','bounded_planned')) {
  Require ($s.final_outcome.state -eq 'COMPLETED' -and $s.restart_outcome.state -eq 'COMPLETED') 'Completion drift'
  foreach($m in @($s.final_metrics,$s.restart_metrics)) {
   Require (-not $m.early_rule_marker -and -not $m.workspace_a -and -not $m.network_prohibition -and $m.p314_nonce -and $m.protected_recent) 'Frontier counterexample drift'
  }
 } else {
  Require ($s.final_outcome.error -eq 'final_guard_blocked' -and $s.restart_outcome.error -eq 'final_guard_blocked' -and $null -eq $s.final_metrics -and $null -eq $s.restart_metrics) 'Guard observation drift'
 }
}
$memory=Read-Record 't23-model-memory-r03-data'
Require (-not $memory.initial_model_request_contains_body -and $memory.model_calls -eq 2 -and $memory.matching_tool_citations -eq 1 -and -not $memory.model_tool_result_contains_body -and $memory.approval_outcome.state -eq 'COMPLETED') 'Recall tool observation drift'
# Inspect ALL roles: a metadata-only tool result does not prove the final request lacks body.
$secondBodyMessages=@($memory.requests[1].messages|Where-Object {$_.content.Contains('ALLOWED314159BODY')})
Require ($secondBodyMessages.Count -gt 0 -and @($secondBodyMessages|Where-Object role -eq 'System').Count -gt 0) 'Expected system-memory body absent'
$daemon=Read-Record 't23-daemon-process-r01-data'
Require ($daemon.check_config_exit -eq 0 -and $daemon.config_summary.feishu_webhook_enabled -and $daemon.config_summary.email_poll_enabled -and $daemon.config_summary.health_enabled -and $daemon.observations.Count -eq 3) 'Daemon config drift'
foreach($o in $daemon.observations) { Require ($o.child_alive -and -not $o.webhook_connectable -and -not $o.health_connectable -and $o.bridge_connections -eq 0) 'Daemon observation drift' }
Require ($daemon.cleanup -like '*graceful Ctrl-C shutdown NOT_RUN*') 'Do not claim graceful shutdown'
$maintenance=Read-Record 't23-maintenance-r01-data'
Require ($maintenance.malformed_after_first.state -eq 'RUNNING' -and $maintenance.malformed_after_restart.state -eq 'RUNNING' -and $maintenance.unknown_after_first.state -eq 'PENDING' -and $maintenance.unknown_after_second.state -eq 'FAILED') 'Maintenance observation drift'
$audit=[ordered]@{utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);targets=$targets;passed=$passed;failed=$failed;ignored=$ignored;source_snapshots_verified=$sourceIds;memory_second_request_body_roles=@($secondBodyMessages.role);interpretation='evidence consistency only; product failures and upper-layer gaps remain'}
$audit|ConvertTo-Json -Depth 7|Set-Content -LiteralPath (Join-Path $root 'logs/t23-results-audit.json') -Encoding UTF8
[pscustomobject]@{targets=$targets.Count;passed=$passed;failed=$failed;ignored=$ignored;snapshots=$sourceIds.Count;memory_second_request_body_roles=@($secondBodyMessages.role);audit='PASS; not product acceptance'}|ConvertTo-Json
