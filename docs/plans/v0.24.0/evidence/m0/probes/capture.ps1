param([string]$Id, [string]$Executable, [string[]]$Arguments)
$ErrorActionPreference = 'Continue'
$evidenceRoot = Join-Path (Get-Location) 'docs/plans/v0.24.0/evidence/m0'
$logPath = Join-Path $evidenceRoot ('logs/' + $Id + '.log')
$started = [DateTime]::UtcNow
$sourceCommit = & git rev-parse HEAD
$timer = [Diagnostics.Stopwatch]::StartNew()
& $Executable @Arguments *> $logPath
$commandExit = $LASTEXITCODE
$timer.Stop()
$record = [ordered]@{id=$Id; utc=$started.ToString('o'); source_commit=$sourceCommit; executable=$Executable; arguments=$Arguments; exit_code=$commandExit; elapsed_seconds=[Math]::Round($timer.Elapsed.TotalSeconds,3); log=('logs/' + $Id + '.log')}
$record | ConvertTo-Json -Depth 5 | Set-Content -LiteralPath (Join-Path $evidenceRoot ('logs/' + $Id + '.json')) -Encoding UTF8
[pscustomobject]$record | Select-Object id,source_commit,exit_code,elapsed_seconds,log | ConvertTo-Json -Compress -Depth 5
Get-Content -LiteralPath $logPath -Tail 8 | ForEach-Object { if ($_.Length -gt 400) { $_.Substring(0,400) + " [truncated; full log on disk]" } else { $_ } }
