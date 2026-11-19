param(
 [Parameter(Mandatory=$true)][string]$Id,
 [string]$Cases='',
 [string]$RuntimeState='.superpowers/models/v024-t12/runtime-state.json'
)
$ErrorActionPreference='Stop'
$statePath=(Resolve-Path -LiteralPath $RuntimeState).Path
$state=Get-Content -Raw -Encoding UTF8 -LiteralPath $statePath|ConvertFrom-Json
$uri=[Uri]$state.base_url
if($uri.Scheme -ne 'http' -or $uri.Host -ne '127.0.0.1' -or $uri.AbsolutePath -ne '/v1'){
 throw 'Only an explicit loopback QA runtime is supported'
}
$process=Get-Process -Id $state.pid -ErrorAction Stop
if($process.StartTime.ToUniversalTime().ToString('o') -ne $state.started_utc){
 throw 'QA runtime process identity changed'
}
$tmp=Join-Path (Get-Location) '.superpowers/tmp/v024-t12'
New-Item -ItemType Directory -Force -Path $tmp|Out-Null
$env:TEMP=$tmp
$env:TMP=$tmp
$env:ZEN_V024_QA_BASE_URL=$state.base_url
$env:ZEN_V024_QA_MODEL=$state.model_alias
$env:ZEN_V024_QA_BINDING=$statePath
$env:ZEN_V024_QA_CASES=$Cases
$env:ZEN_V024_QA_OUTPUT=Join-Path (Get-Location) ('target/v024-m1/win10-x64-rust1991/live-qa/'+$Id)
& (Join-Path $PSScriptRoot 'capture.ps1') -Id $Id -Executable 'cargo' -Arguments @(
 'test','--locked','--offline','-j1','-p','zen-agent-service',
 '--target-dir','target/v024-m1/win10-x64-rust1991/default',
 '--test','v024_frontier_live_qa','v024_t12_real_model_pressure_semantic_restart_matrix',
 '--','--ignored','--exact','--nocapture','--test-threads=1'
)
$record=Get-Content -Raw -Encoding UTF8 -LiteralPath ('docs/plans/v0.24.0/evidence/m1/logs/'+$Id+'.json')|ConvertFrom-Json
exit $record.exit_code
