param(
    [Parameter(Mandatory)][string]$ProfileDir,
    [Parameter(Mandatory)][string]$WorkspaceId,
    [Parameter(Mandatory)][ValidateSet('legacy','planned')][string]$ExpectedMode,
    [Parameter(Mandatory)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'

if ($env:ZEN_AGENT_M4_LIVE_CANARY_ACK -ne 'I_ACCEPT_PROVIDER_COST') {
    throw 'm4.live_canary.provider_cost_ack_missing'
}
if ($ExpectedMode -ne 'legacy') {
    throw 'm4.live_canary.task0_requires_legacy_mode'
}

$repoRoot = Split-Path -Parent $PSScriptRoot
$sourceProfile = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $ProfileDir))
$sourceServiceConfigPath = Join-Path $sourceProfile 'service.json'
if (-not (Test-Path -LiteralPath $sourceServiceConfigPath -PathType Leaf)) {
    throw 'm4.live_canary.service_config_missing'
}

$serviceExe = Join-Path $repoRoot 'target/debug/zen-agent-service.exe'
$cliExe = Join-Path $repoRoot 'target/debug/zen.exe'
if (-not (Test-Path -LiteralPath $serviceExe -PathType Leaf) -or
    -not (Test-Path -LiteralPath $cliExe -PathType Leaf)) {
    throw 'm4.live_canary.debug_binaries_missing'
}

$sourceConfig = Get-Content -Raw -LiteralPath $sourceServiceConfigPath | ConvertFrom-Json
$credentialEnvironmentName = [string]$sourceConfig.chat_model.api_key_env
if ([string]::IsNullOrWhiteSpace($credentialEnvironmentName)) {
    throw 'm4.live_canary.credential_reference_missing'
}
if ([string]::IsNullOrWhiteSpace([Environment]::GetEnvironmentVariable($credentialEnvironmentName, 'Process'))) {
    throw 'm4.live_canary.credential_unresolved'
}

$outputFullPath = [System.IO.Path]::GetFullPath((Join-Path $repoRoot $OutputPath))
$outputDirectory = Split-Path -Parent $outputFullPath
New-Item -ItemType Directory -Force -Path $outputDirectory | Out-Null
$eventOutputPath = [System.IO.Path]::ChangeExtension($outputFullPath, '.runtime-events.jsonl')
Remove-Item -LiteralPath $outputFullPath -Force -ErrorAction SilentlyContinue
Remove-Item -LiteralPath $eventOutputPath -Force -ErrorAction SilentlyContinue
$runRoot = Join-Path $outputDirectory ('.live-canary-' + [guid]::NewGuid().ToString('N'))
$runRoot = [System.IO.Path]::GetFullPath($runRoot)
$expectedRunRootPrefix = $outputDirectory.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $runRoot.StartsWith($expectedRunRootPrefix, [System.StringComparison]::OrdinalIgnoreCase) -or
    -not (Split-Path -Leaf $runRoot).StartsWith('.live-canary-', [System.StringComparison]::Ordinal)) {
    throw 'm4.live_canary.unsafe_run_root'
}
$runProfile = Join-Path $runRoot 'profile'
$serviceStdout = Join-Path $runRoot 'service.stdout.log'
$serviceStderr = Join-Path $runRoot 'service.stderr.log'
$extractorPath = Join-Path $runRoot 'extract_sanitized_events.py'
$serviceProcess = $null

function Wait-ForTcpEndpoint {
    param([Parameter(Mandatory)][int]$Port)
    $deadline = [DateTimeOffset]::UtcNow.AddSeconds(30)
    while ([DateTimeOffset]::UtcNow -lt $deadline) {
        $client = [System.Net.Sockets.TcpClient]::new()
        try {
            $pending = $client.ConnectAsync('127.0.0.1', $Port)
            if ($pending.Wait(250) -and $client.Connected) {
                return
            }
        } catch {
        } finally {
            $client.Dispose()
        }
        Start-Sleep -Milliseconds 100
    }
    throw 'm4.live_canary.service_start_timeout'
}

$pythonExtractor = @'
import json
import sqlite3
import sys

db_path, session_id, events_path = sys.argv[1:4]
connection = sqlite3.connect(db_path)
rows = connection.execute(
    "SELECT event_kind, payload_json FROM runtime_events "
    "WHERE session_id = ? AND event_kind IN "
    "('ProviderUsageRecorded','ProviderErrorClassified','ContextFinalGuardEvaluated') "
    "ORDER BY sequence_no",
    (session_id,),
).fetchall()
connection.close()

usage = []
errors = []
guards = []
sanitized = []
for kind, payload_json in rows:
    payload = json.loads(payload_json)
    if kind == 'ProviderUsageRecorded':
        usage.append(payload)
        allowed = {
            'provider': payload.get('provider'),
            'model': payload.get('model'),
            'input_tokens': payload.get('input_tokens'),
            'output_tokens': payload.get('output_tokens'),
            'total_tokens': payload.get('total_tokens'),
            'estimator_revision': payload.get('estimator_revision'),
            'estimated_input_units': payload.get('estimated_input_units'),
            'observed_ratio_millis': payload.get('observed_ratio_millis'),
            'calibration_state': payload.get('calibration_state'),
        }
    elif kind == 'ProviderErrorClassified':
        errors.append(payload)
        allowed = {
            'provider': payload.get('provider'),
            'model': payload.get('model'),
            'category': payload.get('category'),
            'retryable': payload.get('retryable'),
            'fallback_allowed': payload.get('fallback_allowed'),
            'recovery_disposition': payload.get('recovery_disposition'),
        }
    else:
        guards.append(payload)
        allowed = {
            'provider': payload.get('provider'),
            'model': payload.get('model'),
            'state': payload.get('state'),
            'reason': payload.get('reason'),
            'estimated_input_units': payload.get('estimated_input_units'),
            'hard_input_limit_units': payload.get('hard_input_limit_units'),
            'remaining_reducible_stage_count': payload.get('remaining_reducible_stage_count'),
            'degraded_stage_count': payload.get('degraded_stage_count'),
            'provider_call_allowed': payload.get('provider_call_allowed'),
        }
    sanitized.append({'event_kind': kind, 'payload': allowed})

context_overflow_categories = {'prompt_too_long', 'context_length_exceeded', 'context_overflow'}
context_overflow_count = sum(
    1 for error in errors if error.get('category') in context_overflow_categories
)
if not usage:
    raise SystemExit('m4.live_canary.provider_usage_required')
if context_overflow_count != 0:
    raise SystemExit('m4.live_canary.context_overflow_detected')

result = usage[-1]
matching_guards = [
    guard for guard in guards
    if guard.get('attempt_id') == result.get('invocation_id')
    and guard.get('provider') == result.get('provider')
    and guard.get('model') == result.get('model')
]
if len(matching_guards) != 1:
    raise SystemExit('m4.live_canary.final_guard_match_count')
guard = matching_guards[0]
if str(guard.get('state', '')).lower() != 'safe' or guard.get('provider_call_allowed') is not True:
    raise SystemExit('m4.live_canary.final_guard_not_safe')

with open(events_path, 'w', encoding='utf-8', newline='\n') as handle:
    for event in sanitized:
        handle.write(json.dumps(event, sort_keys=True, separators=(',', ':')) + '\n')

actual = result.get('input_tokens')
estimated = result.get('estimated_input_units')
underestimate = None if actual is None or estimated is None else max(0, int(actual) - int(estimated))
summary = {
    'provider': result.get('provider'),
    'model': result.get('model'),
    'guard_state': str(guard.get('state', '')).lower(),
    'guard_reason': guard.get('reason'),
    'estimated_input_units': guard.get('estimated_input_units'),
    'hard_input_limit_units': guard.get('hard_input_limit_units'),
    'provider_call_allowed': guard.get('provider_call_allowed'),
    'provider_result_count': 1,
    'provider_usage_count': len(usage),
    'provider_error_count': len(errors),
    'provider_context_overflow_count': context_overflow_count,
    'actual_input_tokens': actual,
    'usage_estimated_input_units': estimated,
    'underestimate_units': underestimate,
}
print(json.dumps(summary, sort_keys=True, separators=(',', ':')))
'@

New-Item -ItemType Directory -Force -Path $runProfile | Out-Null
try {
    $listener = [System.Net.Sockets.TcpListener]::new([System.Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = ([System.Net.IPEndPoint]$listener.LocalEndpoint).Port
    $listener.Stop()

    $runConfig = $sourceConfig
    $runConfig.bind_address = "127.0.0.1:$port"
    $runConfig.database_url = $null
    $runConfig.workspace_root = $repoRoot
    if ($runConfig.PSObject.Properties.Name -contains 'background_scheduler') {
        $runConfig.background_scheduler.enabled = $false
    }
    $runConfig | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath (Join-Path $runProfile 'service.json') -Encoding utf8
    [ordered]@{ service_endpoint = "http://127.0.0.1:$port" } |
        ConvertTo-Json | Set-Content -LiteralPath (Join-Path $runProfile 'client.json') -Encoding utf8

    $serviceProcess = Start-Process -FilePath $serviceExe `
        -ArgumentList @('serve', '--profile-dir', $runProfile) `
        -WorkingDirectory $repoRoot `
        -WindowStyle Hidden `
        -RedirectStandardOutput $serviceStdout `
        -RedirectStandardError $serviceStderr `
        -PassThru
    Wait-ForTcpEndpoint -Port $port

    $createText = (& $cliExe --profile-dir $runProfile --output json session create 2>$null) -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { throw 'm4.live_canary.session_create_failed' }
    $create = $createText | ConvertFrom-Json
    if ($create.ok -ne $true) { throw 'm4.live_canary.session_create_rejected' }
    $sessionId = [string]$create.data.session_id
    $actualWorkspaceId = [string]$create.data.workspace_id
    if ([string]::IsNullOrWhiteSpace($sessionId)) { throw 'm4.live_canary.session_id_missing' }
    if ($actualWorkspaceId -ne $WorkspaceId) {
        throw "m4.live_canary.workspace_mismatch:expected=$WorkspaceId actual=$actualWorkspaceId"
    }

    $promptText = 'Reply with exactly OK.'
    $askText = (& $cliExe --profile-dir $runProfile --output json ask --session-id $sessionId --message $promptText 2>$null) -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { throw 'm4.live_canary.prompt_failed' }
    $ask = $askText | ConvertFrom-Json
    if ($ask.ok -ne $true) { throw 'm4.live_canary.prompt_rejected' }

    $databasePath = Join-Path $runProfile 'state.sqlite3'
    [System.IO.File]::WriteAllText(
        $extractorPath,
        $pythonExtractor,
        [System.Text.UTF8Encoding]::new($false)
    )
    $extractOutput = @(& python $extractorPath $databasePath $sessionId $eventOutputPath 2>&1)
    if ($LASTEXITCODE -ne 0) {
        $knownCode = @(
            $extractOutput |
                ForEach-Object { $_.ToString().Trim() } |
                Where-Object { $_ -match '^m4\.live_canary\.[a-z0-9_]+$' }
        ) | Select-Object -Last 1
        if ($knownCode) { throw $knownCode }
        throw 'm4.live_canary.sanitized_export_failed'
    }
    $extractText = $extractOutput -join [Environment]::NewLine
    if ([string]::IsNullOrWhiteSpace($extractText) -or
        -not (Test-Path -LiteralPath $eventOutputPath -PathType Leaf)) {
        throw 'm4.live_canary.sanitized_export_missing'
    }
    $summary = $extractText | ConvertFrom-Json
    if ($null -eq $summary -or
        [string]::IsNullOrWhiteSpace([string]$summary.provider) -or
        [string]::IsNullOrWhiteSpace([string]$summary.model) -or
        [string]::IsNullOrWhiteSpace([string]$summary.guard_state) -or
        $null -eq $summary.provider_result_count) {
        throw 'm4.live_canary.sanitized_summary_incomplete'
    }
    $manifest = [ordered]@{
        schema_version = 'v0.19.0-m4-live-canary-v1'
        status = 'PASS'
        candidate_sha = (git -C $repoRoot rev-parse HEAD).Trim()
        measured_at = [DateTimeOffset]::UtcNow.ToString('O')
        workspace_id = $WorkspaceId
        mode = $ExpectedMode
        provider = $summary.provider
        model = $summary.model
        guard_state = $summary.guard_state
        guard_reason = $summary.guard_reason
        estimated_input_units = $summary.estimated_input_units
        hard_input_limit_units = $summary.hard_input_limit_units
        provider_call_allowed = $summary.provider_call_allowed
        provider_result_count = $summary.provider_result_count
        provider_usage_count = $summary.provider_usage_count
        provider_error_count = $summary.provider_error_count
        provider_context_overflow_count = $summary.provider_context_overflow_count
        actual_input_tokens = $summary.actual_input_tokens
        usage_estimated_input_units = $summary.usage_estimated_input_units
        underestimate_units = $summary.underestimate_units
        runtime_events_file = [System.IO.Path]::GetFileName($eventOutputPath)
    }
    $manifest | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $outputFullPath -Encoding utf8
    Write-Output "M4 live canary status=PASS mode=$ExpectedMode output=$OutputPath"
} finally {
    if ($null -ne $serviceProcess -and -not $serviceProcess.HasExited) {
        Stop-Process -Id $serviceProcess.Id -Force -ErrorAction SilentlyContinue
        $serviceProcess.WaitForExit(5000) | Out-Null
    }
    if (Test-Path -LiteralPath $runRoot) {
        if (-not $runRoot.StartsWith($expectedRunRootPrefix, [System.StringComparison]::OrdinalIgnoreCase)) {
            throw 'm4.live_canary.cleanup_outside_output_directory'
        }
        Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
