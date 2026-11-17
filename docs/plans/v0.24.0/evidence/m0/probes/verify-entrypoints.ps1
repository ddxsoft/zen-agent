$ErrorActionPreference='Stop'
$logs='docs/plans/v0.24.0/evidence/m0/logs'
$targets=@()
foreach($id in @('t33-service','t33-mobile-identity','t33-feishu-identity-fixture')){
 $summary=(& (Join-Path $PSScriptRoot 'summarize-tests.ps1') -Prefix $id -Exact|Out-String)|ConvertFrom-Json
 if($summary.exit_code -ne 0 -or $summary.targets.Count -lt 1){throw "Failed/missing $id"}
 foreach($target in $summary.targets){if($null -eq $target.passed -or $target.passed -lt 1 -or $target.failed -ne 0){throw "Bad discovery $id"};$targets+=$target}
}
$passed=($targets|Measure-Object passed -Sum).Sum
if($targets.Count -ne 5 -or $passed -ne 13){throw 'Target count drift'}
$web=Get-Content -LiteralPath "$logs/t33-web-behavior.log" -Encoding Unicode -Raw
if(-not $web.Contains('pass 10') -or -not $web.Contains('fail 0') -or -not $web.Contains('skipped 0')){throw 'Node discovery drift'}
foreach($id in @('t33-web-syntax','t33-web-behavior')){if((Get-Content -LiteralPath "$logs/$id.json" -Encoding UTF8 -Raw|ConvertFrom-Json).exit_code -ne 0){throw "Node failed $id"}}
$initial=Get-Content -LiteralPath "$logs/t33-identity.json" -Encoding UTF8 -Raw|ConvertFrom-Json
if($initial.exit_code -ne 101){throw 'Lost initial recipe failure'}
$audit=[ordered]@{utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);targets=$targets;rust_passed=$passed;rust_failed=0;node_passed=10;node_failed=0;initial_identity_compile_exit=$initial.exit_code;feishu_feature='web-test-fixture (test only)';live_docker=$false;live_identity_provider=$false;unix_mobile_restart='NOT_RUN (zero discovery)';default_stack_experiment='NOT_RUN'}
$audit|ConvertTo-Json -Depth 6|Set-Content -LiteralPath "$logs/t33-results-audit.json" -Encoding UTF8
[pscustomobject]@{rust_targets=$targets.Count;rust_passed=$passed;node_passed=10;initial_compile_failure_preserved=$true;live_docker=$false}|ConvertTo-Json
