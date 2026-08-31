param(
    [Parameter(Mandatory)][string]$ProfileDir,
    [Parameter(Mandatory)][string]$WorkspaceId,
    [Parameter(Mandatory)][string]$PromotionKeyManifest,
    [Parameter(Mandatory)][string]$ScenarioManifest,
    [Parameter(Mandatory)][string]$ExpectedSourceSha,
    [Parameter(Mandatory)][string]$OutputPath,
    [Parameter(Mandatory)][string]$EventsPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot

function Stop-Canary([string]$Reason) { throw "m3.calibration.live_canary.$Reason" }
function Resolve-RepoPath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}
function Write-Utf8Json([string]$Path, $Value) {
    [IO.File]::WriteAllText($Path, (($Value | ConvertTo-Json -Depth 30) + "`n"), [Text.UTF8Encoding]::new($false))
}
function Wait-ForTcpEndpoint([int]$Port) {
    $deadline = [DateTimeOffset]::UtcNow.AddSeconds(30)
    while ([DateTimeOffset]::UtcNow -lt $deadline) {
        $client = [Net.Sockets.TcpClient]::new()
        try {
            $pending = $client.ConnectAsync('127.0.0.1', $Port)
            if ($pending.Wait(250) -and $client.Connected) { return }
        } catch {} finally { $client.Dispose() }
        Start-Sleep -Milliseconds 100
    }
    Stop-Canary 'service_start_timeout'
}
function Resolve-Credential([string]$Name) {
    if ([string]::IsNullOrWhiteSpace($Name)) { Stop-Canary 'credential_reference_missing' }
    $value = [Environment]::GetEnvironmentVariable($Name, 'Process')
    if ([string]::IsNullOrWhiteSpace($value)) { $value = [Environment]::GetEnvironmentVariable($Name, 'User') }
    if ([string]::IsNullOrWhiteSpace($value)) { Stop-Canary 'credential_unresolved' }
    [Environment]::SetEnvironmentVariable($Name, $value, 'Process')
}
function Key-Id($Provider, $Model, $Revision) { "$Provider`n$Model`n$Revision" }

if ($env:ZEN_AGENT_M3_LIVE_CANARY_ACK -ne 'I_ACCEPT_PROVIDER_COST') { Stop-Canary 'provider_cost_ack_missing' }
$head = (git -C $repoRoot rev-parse HEAD).Trim()
if ($LASTEXITCODE -ne 0 -or $head -ne $ExpectedSourceSha) { Stop-Canary 'source_sha_mismatch' }
if (-not [string]::IsNullOrWhiteSpace(((git -C $repoRoot status --porcelain) -join ''))) { Stop-Canary 'dirty_tree' }

$profile = Resolve-RepoPath $ProfileDir
$servicePath = Join-Path $profile 'service.json'
$keyPath = Resolve-RepoPath $PromotionKeyManifest
$scenarioPath = Resolve-RepoPath $ScenarioManifest
$outputFullPath = Resolve-RepoPath $OutputPath
$eventsFullPath = Resolve-RepoPath $EventsPath
foreach ($required in @($servicePath, $keyPath, $scenarioPath)) {
    if (-not (Test-Path -LiteralPath $required -PathType Leaf)) { Stop-Canary 'input_missing' }
}
$serviceExe = Join-Path $repoRoot 'target/release/zen-agent-service.exe'
$cliExe = Join-Path $repoRoot 'target/release/zen.exe'
if (-not (Test-Path -LiteralPath $serviceExe -PathType Leaf) -or -not (Test-Path -LiteralPath $cliExe -PathType Leaf)) {
    Stop-Canary 'release_binaries_missing'
}

$sourceProfileHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $servicePath).Hash.ToLowerInvariant()
$keys = Get-Content -Raw -LiteralPath $keyPath | ConvertFrom-Json
$scenario = Get-Content -Raw -LiteralPath $scenarioPath | ConvertFrom-Json
$source = Get-Content -Raw -LiteralPath $servicePath | ConvertFrom-Json
if ($sourceProfileHash -ne [string]$keys.source_profile_sha256) { Stop-Canary 'source_profile_sha_mismatch' }
if ($source.chat_model.PSObject.Properties.Name -contains 'api_key' -and
    -not [string]::IsNullOrWhiteSpace([string]$source.chat_model.api_key)) {
    Stop-Canary 'inline_credential_forbidden'
}

$routes = [Collections.Generic.List[object]]::new()
$routes.Add([ordered]@{
    provider=$source.chat_model.provider; base_url=$source.chat_model.base_url; model=$source.chat_model.model
    api_key_env=$source.chat_model.api_key_env; timeout_secs=$source.chat_model.timeout_secs
    stream_idle_timeout_secs=$source.chat_model.stream_idle_timeout_secs; capabilities=$source.chat_model.capabilities
})
$fallback = $source.chat_model.reliability.fallback
if ($null -ne $fallback -and $fallback.enabled -eq $true) {
    foreach ($route in @($fallback.routes)) {
        if ($route.PSObject.Properties.Name -contains 'api_key' -and
            -not [string]::IsNullOrWhiteSpace([string]$route.api_key)) {
            Stop-Canary 'inline_credential_forbidden'
        }
        $routes.Add($route)
    }
}
$resolvedIds = @($routes | ForEach-Object { Key-Id ([string]$_.provider) ([string]$_.model) 1 } | Sort-Object)
$expectedIds = @($keys.keys | ForEach-Object { Key-Id ([string]$_.provider_id) ([string]$_.model_id) ([int]$_.estimator_revision) } | Sort-Object)
if (($resolvedIds | Select-Object -Unique).Count -ne $resolvedIds.Count -or ($resolvedIds -join '|') -ne ($expectedIds -join '|')) {
    Stop-Canary 'resolved_key_set_mismatch'
}

$outputDirectory = Split-Path -Parent $outputFullPath
[IO.Directory]::CreateDirectory($outputDirectory) | Out-Null
$runRoot = [IO.Path]::GetFullPath((Join-Path $outputDirectory ('.m3-calibration-canary-' + [guid]::NewGuid().ToString('N'))))
$safePrefix = [IO.Path]::GetFullPath($outputDirectory).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
if (-not $runRoot.StartsWith($safePrefix, [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'unsafe_run_root' }
[IO.Directory]::CreateDirectory($runRoot) | Out-Null
$tempSummary = Join-Path $runRoot 'summary.json'
$tempEvents = Join-Path $runRoot 'events.jsonl'
$extractorPath = Join-Path $runRoot 'extract.py'
$allRecords = [Collections.Generic.List[object]]::new()
$keySummaries = [Collections.Generic.List[object]]::new()

$extractor = @'
import hashlib, json, sqlite3, sys
db_path, session_id, provider, model = sys.argv[1:5]
con = sqlite3.connect(db_path)
rows = con.execute("SELECT event_kind,payload_json FROM runtime_events WHERE session_id=? ORDER BY sequence_no", (session_id,)).fetchall()
con.close()
events = [(kind, json.loads(payload)) for kind, payload in rows]
starts = [p for k,p in events if k == 'ModelCallStarted' and p.get('provider') == provider and p.get('model') == model]
if len(starts) != 1: raise SystemExit('m3.calibration.live_canary.model_call_start_match_count')
start = starts[0]; attempt = start.get('attempt_id')
guards = [p for k,p in events if k == 'ContextFinalGuardEvaluated' and p.get('attempt_id') == attempt]
usage = [p for k,p in events if k == 'ProviderUsageRecorded' and p.get('invocation_id') == attempt]
errors = [p for k,p in events if k == 'ProviderErrorClassified']
degraded = [p for k,p in events if k == 'CalibrationObservationDegraded' and p.get('observation_id')]
if len(guards) != 1: raise SystemExit('m3.calibration.live_canary.final_guard_match_count')
guard = guards[0]
raw = start.get('calibration_raw_estimated_input_units')
effective = start.get('calibration_effective_estimated_input_units')
limit = guard.get('hard_input_limit_units')
path = start.get('calibration_production_path')
if path == 'calibrated':
    if not isinstance(limit, int) or limit <= 0: raise SystemExit('m3.calibration.live_canary.utilization_denominator_zero')
    if not isinstance(effective, int) or effective < 0: raise SystemExit('m3.calibration.live_canary.calibrated_estimate_missing')
    bps = (effective * 10000 + limit - 1) // limit
else: bps = 0
overflow_categories = {'prompt_too_long','context_length_exceeded','context_overflow'}
overflow = any(p.get('category') in overflow_categories for p in errors)
usage_payload = usage[-1] if usage else {}
state = str(usage_payload.get('calibration_state') or start.get('calibration_reason') or '')
if degraded: disposition = 'degraded'
elif state.startswith('invalid_'): disposition = 'rejected'
elif usage: disposition = 'applied'
else: disposition = 'not_observed'
record = {
  'attempt_id_digest':'sha256:' + hashlib.sha256(str(attempt).encode()).hexdigest(),
  'provider':provider, 'model':model, 'estimator_revision':1,
  'production_path':path, 'calibration_state':state,
  'raw_estimated_input_units':raw, 'calibrated_estimated_input_units':effective,
  'hard_input_limit_units':limit, 'calibrated_utilization_bps':bps,
  'final_guard_state':str(guard.get('state','')).lower(),
  'provider_result':'success' if usage else 'failure', 'usage_present':bool(usage),
  'context_overflow':overflow, 'observation_disposition':disposition,
}
print(json.dumps(record, sort_keys=True, separators=(',',':')))
'@
[IO.File]::WriteAllText($extractorPath, $extractor, [Text.UTF8Encoding]::new($false))

function Invoke-OneCall([string]$RunProfile, [string]$DatabasePath, [string]$Provider, [string]$Model, [int]$PromptUnits) {
    $createText = (& $cliExe --profile-dir $RunProfile --output json session create 2>$null) -join [Environment]::NewLine
    if ($LASTEXITCODE -ne 0) { Stop-Canary 'session_create_failed' }
    $created = $createText | ConvertFrom-Json
    if ($created.ok -ne $true -or [string]$created.data.workspace_id -ne $WorkspaceId) { Stop-Canary 'workspace_mismatch' }
    $sessionId = [string]$created.data.session_id
    $body = if ($PromptUnits -le 8) { 'Reply with exactly OK.' } else { 'x' * [Math]::Max(1, ($PromptUnits * 4) - 32) }
    $askOutput = @($body | & $cliExe --profile-dir $RunProfile --output json ask --session-id $sessionId 2>&1)
    $askExitCode = $LASTEXITCODE
    $body = $null
    if ($askExitCode -ne 0) {
        $safeMatch = [regex]::Match(($askOutput -join "`n"), '(?i)"code"\s*:\s*"([a-z0-9_.-]+)"')
        if ($safeMatch.Success) {
            Stop-Canary ('provider_call_failed_' + $safeMatch.Groups[1].Value.ToLowerInvariant())
        }
        Stop-Canary 'provider_call_failed'
    }
    $askText = $askOutput -join [Environment]::NewLine
    $asked = $askText | ConvertFrom-Json
    if ($asked.ok -ne $true) { Stop-Canary 'provider_call_rejected' }
    $extractOutput = @(& python $extractorPath $DatabasePath $sessionId $Provider $Model 2>&1)
    if ($LASTEXITCODE -ne 0) {
        $known = $extractOutput | Where-Object { $_ -match '^m3\.calibration\.live_canary\.' } | Select-Object -Last 1
        if ($known) { throw $known }
        Stop-Canary 'sanitized_export_failed'
    }
    return (($extractOutput -join [Environment]::NewLine) | ConvertFrom-Json)
}

try {
    foreach ($key in @($keys.keys)) {
        $provider = [string]$key.provider_id; $model = [string]$key.model_id
        $selected = $routes | Where-Object { [string]$_.provider -eq $provider -and [string]$_.model -eq $model } | Select-Object -First 1
        if ($null -eq $selected) { Stop-Canary 'route_not_found' }
        Resolve-Credential ([string]$selected.api_key_env)
        $keyRoot = Join-Path $runRoot ([guid]::NewGuid().ToString('N'))
        $runProfile = Join-Path $keyRoot 'profile'; [IO.Directory]::CreateDirectory($runProfile) | Out-Null
        $runConfig = $source | ConvertTo-Json -Depth 30 | ConvertFrom-Json
        $runConfig.bind_address = '127.0.0.1:0'
        $runConfig.database_url = $null
        $runConfig.workspace_root = $repoRoot
        foreach ($entry in @(
            [pscustomobject]@{ Name='provider'; Value=$selected.provider },
            [pscustomobject]@{ Name='base_url'; Value=$selected.base_url },
            [pscustomobject]@{ Name='model'; Value=$selected.model },
            [pscustomobject]@{ Name='api_key_env'; Value=$selected.api_key_env },
            [pscustomobject]@{ Name='timeout_secs'; Value=$selected.timeout_secs },
            [pscustomobject]@{ Name='stream_idle_timeout_secs'; Value=$selected.stream_idle_timeout_secs }
        )) {
            $runConfig.chat_model | Add-Member -NotePropertyName $entry.Name -NotePropertyValue $entry.Value -Force
        }
        if ($null -ne $selected.capabilities) {
            $runConfig.chat_model | Add-Member -NotePropertyName capabilities -NotePropertyValue $selected.capabilities -Force
        }
        $runConfig.chat_model | Add-Member -NotePropertyName reliability -NotePropertyValue ([ordered]@{ fallback=[ordered]@{ enabled=$false; routes=@() } }) -Force
        $runConfig | Add-Member -NotePropertyName calibration_rollout -NotePropertyValue ([ordered]@{ mode='canary'; canary_basis_points=10000; kill_switch=$false }) -Force
        if ($runConfig.PSObject.Properties.Name -contains 'background_scheduler') { $runConfig.background_scheduler = $null }
        $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0); $listener.Start()
        $port = ([Net.IPEndPoint]$listener.LocalEndpoint).Port; $listener.Stop()
        $runConfig.bind_address = "127.0.0.1:$port"
        Write-Utf8Json (Join-Path $runProfile 'service.json') $runConfig
        Write-Utf8Json (Join-Path $runProfile 'client.json') ([ordered]@{ service_endpoint="http://127.0.0.1:$port" })
        $stdout = Join-Path $keyRoot 'service.stdout.log'; $stderr = Join-Path $keyRoot 'service.stderr.log'
        $process = Start-Process -FilePath $serviceExe -ArgumentList @('serve','--profile-dir',$runProfile) -WorkingDirectory $repoRoot -WindowStyle Hidden -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
        try {
            Wait-ForTcpEndpoint $port
            $databasePath = Join-Path $runProfile 'state.sqlite3'
            1..([int]$scenario.warmup_usage_success_minimum) | ForEach-Object {
                $record = Invoke-OneCall $runProfile $databasePath $provider $model 8
                if ($record.usage_present -ne $true) { Stop-Canary 'warmup_usage_missing' }
                $allRecords.Add($record)
            }
            Write-Output "M3 calibration live canary progress route=$provider/$model phase=warmup successes=$($scenario.warmup_usage_success_minimum)"
            $last = $allRecords[$allRecords.Count - 1]
            $limit = [int]$last.hard_input_limit_units
            if ($limit -le 0) { Stop-Canary 'hard_limit_missing' }
            foreach ($tier in @(
                [ordered]@{ name='mid'; minimum=[int]$scenario.active_mid_pressure_minimum; low=[int]$scenario.mid_pressure_min_bps; high=[int]$scenario.mid_pressure_max_bps; target=8000 },
                [ordered]@{ name='high'; minimum=[int]$scenario.active_high_pressure_safe_minimum; low=([int]$scenario.high_pressure_min_exclusive_bps + 1); high=[int]$scenario.high_pressure_max_bps; target=9500 }
            )) {
                $accepted = 0; $attempts = 0; $promptUnits = [Math]::Max(1, [int][Math]::Floor($limit * $tier.target / 40000.0))
                while ($accepted -lt $tier.minimum -and $attempts -lt 24) {
                    $attempts++
                    $record = Invoke-OneCall $runProfile $databasePath $provider $model $promptUnits
                    $allRecords.Add($record)
                    $bps = [int]$record.calibrated_utilization_bps
                    if ($record.usage_present -eq $true -and $record.production_path -eq 'calibrated' -and $record.final_guard_state -eq 'safe' -and $bps -ge $tier.low -and $bps -le $tier.high) { $accepted++ }
                    elseif ($bps -gt 0) { $promptUnits = [Math]::Max(1, [int][Math]::Floor($promptUnits * $tier.target / [double]$bps)) }
                    else { $promptUnits = [Math]::Max(1, [int][Math]::Floor($limit * $tier.target / 40000.0)) }
                }
                if ($accepted -lt $tier.minimum) { Stop-Canary "$($tier.name)_pressure_unreachable" }
                Write-Output "M3 calibration live canary progress route=$provider/$model phase=$($tier.name) successes=$accepted attempts=$attempts"
            }
        } finally {
            if ($null -ne $process -and -not $process.HasExited) { Stop-Process -Id $process.Id -Force -ErrorAction SilentlyContinue; $process.WaitForExit(5000) | Out-Null }
        }
        $matching = @($allRecords | Where-Object { $_.provider -eq $provider -and $_.model -eq $model })
        $usage = @($matching | Where-Object { $_.usage_present -eq $true -and $_.provider_result -eq 'success' })
        $mid = @($usage | Where-Object { $_.production_path -eq 'calibrated' -and [int]$_.calibrated_utilization_bps -ge 7000 -and [int]$_.calibrated_utilization_bps -le 9000 })
        $high = @($usage | Where-Object { $_.production_path -eq 'calibrated' -and [int]$_.calibrated_utilization_bps -gt 9000 -and [int]$_.calibrated_utilization_bps -le 10000 -and $_.final_guard_state -eq 'safe' })
        $warm = @($usage | Where-Object production_path -ne 'calibrated')
        $keySummaries.Add([ordered]@{
            provider=$provider; model=$model; estimator_revision=1
            warmup_usage_success_count=$warm.Count; active_mid_pressure_count=$mid.Count
            active_high_pressure_safe_count=$high.Count; total_usage_success_count=$usage.Count
            final_guard_safe_count=@($matching | Where-Object final_guard_state -eq 'safe').Count
            context_overflow_count=@($matching | Where-Object context_overflow -eq $true).Count
            invalid_accepted_count=@($matching | Where-Object observation_disposition -eq 'invalid_accepted').Count
        })
    }
    [IO.File]::WriteAllLines($tempEvents, @($allRecords | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 }), [Text.UTF8Encoding]::new($false))
    $summary = [ordered]@{
        schema_revision=1; status='PASS'; canary_source_sha=$head; build_profile='release'
        source_profile_sha256=$sourceProfileHash
        promotion_key_manifest_digest=(Get-FileHash -Algorithm SHA256 -LiteralPath $keyPath).Hash.ToLowerInvariant()
        scenario_manifest_digest=(Get-FileHash -Algorithm SHA256 -LiteralPath $scenarioPath).Hash.ToLowerInvariant()
        configured_mode='canary'; canary_basis_points=10000
        corpus_digest='ad7875704c5496384432d3b0258f27f1d011b2b5da6ac5e13162d6019a8c258f'
        policy_digest='61e979e0d26e63702266783f2012add98a11f1c4a9d5ac266449380243f3d98c'
        result_digest='132b7c93363be53344fac51f02823ca474408e6457c0db6abb4e54651733c0f0'
        promotion_keys=@($keySummaries)
    }
    Write-Utf8Json $tempSummary $summary
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'validate-v0.19.2-m3-calibration-canary.ps1') -ProfileDir $profile -PromotionKeyManifest $keyPath -ScenarioManifest $scenarioPath -ExpectedSourceSha $head -SummaryPath $tempSummary -EventsPath $tempEvents
    if ($LASTEXITCODE -ne 0) { Stop-Canary 'validation_failed' }
    [IO.Directory]::CreateDirectory((Split-Path -Parent $eventsFullPath)) | Out-Null
    Move-Item -LiteralPath $tempSummary -Destination $outputFullPath -Force
    Move-Item -LiteralPath $tempEvents -Destination $eventsFullPath -Force
    Write-Output "M3 calibration live canary status=PASS output=$OutputPath events=$EventsPath"
} finally {
    if (Test-Path -LiteralPath $runRoot) {
        if (-not $runRoot.StartsWith($safePrefix, [StringComparison]::OrdinalIgnoreCase)) { Stop-Canary 'unsafe_cleanup' }
        Remove-Item -LiteralPath $runRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
