# Run from Windows PowerShell or pwsh. Only -RunLive sends metered requests.
[CmdletBinding()]
param(
    [ValidateSet('Auto', 'Proxy', 'Direct')]
    [string]$Route = 'Auto',
    [switch]$RunLive
)

$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$root = Split-Path -Parent $PSScriptRoot
$chat = (Get-Content -Raw -Encoding UTF8 -LiteralPath (Join-Path $root '.zen-agent/service.json') | ConvertFrom-Json).chat_model
if ($chat.provider -cne 'openai-compatible' -or $chat.model -cne 'deepseek-flash' -or
    $chat.api_key_env -cne 'DEEPSEEK_API_KEY' -or ([string]$chat.base_url).TrimEnd('/') -cne 'https://api.deepseek.com') {
    throw 'Expected the deepseek-flash profile at https://api.deepseek.com. Check the workspace configuration.'
}

function Test-DeepSeekRoute([string]$Mode) {
    # No credential, redirects or curl configuration files in the network check.
    $options = @('-q', '-sS', '--max-time', '12', '--connect-timeout', '6', '-o', 'NUL', '-w', '%{http_code}')
    if ($Mode -eq 'Direct') { $options += @('--noproxy', 'api.deepseek.com') }
    $status = & curl.exe @options 'https://api.deepseek.com/models'
    $code = $LASTEXITCODE
    Write-Host "$Mode connectivity: curl=$code HTTP=$status"
    if ($code -in 5,6,7,28) { return $false }
    if ($code -ne 0 -or $status -notin '200','401') {
        throw "Unexpected TLS or HTTP response on $Mode. No model request sent."
    }
    return $true
}

$proxyConfigured = $env:HTTPS_PROXY -or $env:ALL_PROXY
if ($Route -eq 'Proxy' -and !$proxyConfigured) { throw 'Set HTTPS_PROXY for this shell first.' }
$saved = @{}
foreach ($name in 'NO_PROXY','ZEN_DEEPSEEK_LIVE','RUST_MIN_STACK','CARGO_PROFILE_TEST_DEBUG','CARGO_INCREMENTAL') {
    $saved[$name] = [Environment]::GetEnvironmentVariable($name, 'Process')
}
Push-Location $root
try {
    if ($Route -eq 'Proxy') { $env:NO_PROXY = 'localhost,127.0.0.1,::1' }
    $direct = $Route -eq 'Direct' -or !$proxyConfigured
    if (!$direct -and !(Test-DeepSeekRoute 'Configured')) {
        if ($Route -eq 'Proxy') { throw 'Proxy unavailable. Check the local proxy listener.' }
        $direct = $true
    }
    if ($direct) {
        if (!(Test-DeepSeekRoute 'Direct')) {
            throw 'No usable DeepSeek route. Check DNS and proxy connectivity in a network-enabled Windows terminal.'
        }
        $env:NO_PROXY = (@($saved.NO_PROXY, 'api.deepseek.com') -join ',').Trim(',')
    }
    $env:NO_PROXY = (@($env:NO_PROXY, 'localhost,127.0.0.1,::1') -join ',').Trim(',')
    if (!$RunLive) { Write-Host 'Connectivity only. Use -RunLive for the paid two-child test.'; return }
    if ([string]::IsNullOrWhiteSpace($env:DEEPSEEK_API_KEY)) { throw 'DEEPSEEK_API_KEY is missing.' }
    $env:RUST_MIN_STACK = '16777216'
    $env:CARGO_PROFILE_TEST_DEBUG = '0'
    $env:CARGO_INCREMENTAL = '0'
    $env:ZEN_DEEPSEEK_LIVE = '1'
    & cargo test --locked -j 2 -p zen-agent-service --test deepseek_subagent_live -- --ignored --exact deepseek_review --nocapture
    if ($LASTEXITCODE -ne 0) { throw "DeepSeek validation failed ($LASTEXITCODE)." }
} finally {
    Pop-Location
    foreach ($name in $saved.Keys) {
        [Environment]::SetEnvironmentVariable($name, $saved[$name], 'Process')
    }
}
