$ErrorActionPreference = 'Stop'
$projectRoot = Split-Path -Parent $PSScriptRoot
$profileRoot = Join-Path $projectRoot '.zen-agent'
$secureKey = (Get-Content (Join-Path $profileRoot 'secrets/zenkb-local.dpapi') -Raw).Trim() | ConvertTo-SecureString
$env:ZENKB_LOCAL_KEY = [System.Net.NetworkCredential]::new('', $secureKey).Password
$env:ZENKB_SEARCH_BUDGET_MS = '15000'
$env:ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED = 'true'
$logRoot = Join-Path $projectRoot 'target/run-logs'
New-Item -ItemType Directory -Path $logRoot -Force | Out-Null
try {
    $service = Start-Process -FilePath (Join-Path $projectRoot 'target/release/zen-agent-service.exe') -ArgumentList @('serve', '--profile-dir', $profileRoot) -WorkingDirectory $projectRoot -WindowStyle Hidden -RedirectStandardOutput (Join-Path $logRoot 'service.stdout.log') -RedirectStandardError (Join-Path $logRoot 'service.stderr.log') -PassThru
    Write-Output "Zen service PID: $($service.Id)"
} finally {
    Remove-Item Env:ZENKB_LOCAL_KEY -ErrorAction SilentlyContinue
    Remove-Item Env:ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED -ErrorAction SilentlyContinue
}
