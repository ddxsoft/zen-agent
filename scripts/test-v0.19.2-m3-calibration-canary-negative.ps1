param()

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$canaryValidator = Join-Path $PSScriptRoot 'validate-v0.19.2-m3-calibration-canary.ps1'
$promotionValidator = Join-Path $PSScriptRoot 'validate-v0.19.2-m3-calibration-promotion.ps1'
$liveRunner = Join-Path $PSScriptRoot 'run-v0.19.2-m3-calibration-live-canary.ps1'
$fixtureRoot = Join-Path $repoRoot ('target/v0192-m3-negative-' + [guid]::NewGuid().ToString('N'))
$profileDir = Join-Path $fixtureRoot 'profile'
$servicePath = Join-Path $profileDir 'service.json'
$keyPath = Join-Path $fixtureRoot 'keys.json'
$scenarioPath = Join-Path $fixtureRoot 'scenarios.json'
$summaryPath = Join-Path $fixtureRoot 'summary.json'
$eventsPath = Join-Path $fixtureRoot 'events.jsonl'
$bindingPath = Join-Path $fixtureRoot 'binding.json'

function Write-Utf8Json([string]$Path, $Value) {
    $json = $Value | ConvertTo-Json -Depth 20
    [IO.File]::WriteAllText($Path, "$json`n", [Text.UTF8Encoding]::new($false))
}

function Invoke-ExpectFailure([string]$Script, [hashtable]$Arguments, [string]$Expected) {
    $argumentList = @('-NoProfile', '-File', $Script)
    foreach ($entry in $Arguments.GetEnumerator()) {
        $argumentList += "-$($entry.Key)"
        $argumentList += [string]$entry.Value
    }
    $output = @(& pwsh @argumentList 2>&1)
    if ($LASTEXITCODE -eq 0) {
        throw "expected gate failure: $Expected"
    }
    $actual = ($output | ForEach-Object { $_.ToString().Trim() } |
        Where-Object { $_ -match '^m3\.calibration\.(canary|promotion)\.[a-z0-9_]+$' } |
        Select-Object -Last 1)
    if ($actual -ne $Expected) {
        throw "expected '$Expected', observed '$actual'; output=$($output -join ' | ')"
    }
}

function New-Event([int]$Index, [string]$Path, [int]$Units, [int]$Limit) {
    $bps = if ($Path -eq 'calibrated') {
        [int][Math]::Ceiling(([uint64]$Units * 10000) / [double]$Limit)
    } else { 0 }
    return [ordered]@{
        attempt_id_digest = ('sha256:' + $Index.ToString('x64'))
        provider = 'openai-compatible'
        model = 'model-a'
        estimator_revision = 1
        production_path = $Path
        calibration_state = $(if ($Path -eq 'calibrated') { 'active' } else { 'warming' })
        raw_estimated_input_units = $Units
        calibrated_estimated_input_units = $Units
        hard_input_limit_units = $Limit
        calibrated_utilization_bps = $bps
        final_guard_state = 'safe'
        provider_result = 'success'
        usage_present = $true
        context_overflow = $false
        observation_disposition = 'applied'
    }
}

[IO.Directory]::CreateDirectory($profileDir) | Out-Null
try {
    $service = [ordered]@{
        bind_address = '127.0.0.1:0'
        database_url = $null
        workspace_root = $repoRoot
        chat_model = [ordered]@{
            provider = 'openai-compatible'
            base_url = 'https://example.invalid/v1'
            model = 'model-a'
            api_key_env = 'ZEN_AGENT_M3_TEST_KEY'
        }
    }
    Write-Utf8Json $servicePath $service
    $profileHash = (Get-FileHash -Algorithm SHA256 -LiteralPath $servicePath).Hash.ToLowerInvariant()
    Write-Utf8Json $keyPath ([ordered]@{
        schema_revision = 1
        source_profile_sha256 = $profileHash
        keys = @([ordered]@{ provider_id='openai-compatible'; model_id='model-a'; estimator_revision=1 })
    })
    Copy-Item -LiteralPath (Join-Path $PSScriptRoot 'fixtures/v0192-m3-calibration-live-scenarios.json') -Destination $scenarioPath

    $records = [Collections.Generic.List[object]]::new()
    1..32 | ForEach-Object { $records.Add((New-Event $_ 'raw' 100 1000)) }
    33..40 | ForEach-Object { $records.Add((New-Event $_ 'calibrated' 800 1000)) }
    41..44 | ForEach-Object { $records.Add((New-Event $_ 'calibrated' 950 1000)) }
    [IO.File]::WriteAllLines(
        $eventsPath,
        @($records | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 }),
        [Text.UTF8Encoding]::new($false)
    )
    $summary = [ordered]@{
        schema_revision = 1
        status = 'PASS'
        canary_source_sha = 'expected-sha'
        build_profile = 'release'
        source_profile_sha256 = $profileHash
        promotion_key_manifest_digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $keyPath).Hash.ToLowerInvariant()
        scenario_manifest_digest = (Get-FileHash -Algorithm SHA256 -LiteralPath $scenarioPath).Hash.ToLowerInvariant()
        configured_mode = 'canary'
        canary_basis_points = 10000
        corpus_digest = 'ad7875704c5496384432d3b0258f27f1d011b2b5da6ac5e13162d6019a8c258f'
        policy_digest = '61e979e0d26e63702266783f2012add98a11f1c4a9d5ac266449380243f3d98c'
        result_digest = '132b7c93363be53344fac51f02823ca474408e6457c0db6abb4e54651733c0f0'
        promotion_keys = @([ordered]@{
            provider='openai-compatible'; model='model-a'; estimator_revision=1
            warmup_usage_success_count=32; active_mid_pressure_count=8
            active_high_pressure_safe_count=4; total_usage_success_count=44
            final_guard_safe_count=44; context_overflow_count=0; invalid_accepted_count=0
        })
    }
    Write-Utf8Json $summaryPath $summary

    $baseCanary = @{
        ProfileDir=$profileDir; PromotionKeyManifest=$keyPath; ScenarioManifest=$scenarioPath
        ExpectedSourceSha='wrong-sha'; SummaryPath=$summaryPath; EventsPath=$eventsPath
    }
    Invoke-ExpectFailure $canaryValidator $baseCanary 'm3.calibration.canary.source_sha_mismatch'

    $baseCanary.ExpectedSourceSha = 'expected-sha'
    & pwsh -NoProfile -File $canaryValidator -ProfileDir $profileDir -PromotionKeyManifest $keyPath -ScenarioManifest $scenarioPath -ExpectedSourceSha 'expected-sha' -SummaryPath $summaryPath -EventsPath $eventsPath | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'valid canary fixture did not pass' }
    $summary.build_profile = 'debug'; Write-Utf8Json $summaryPath $summary
    Invoke-ExpectFailure $canaryValidator $baseCanary 'm3.calibration.canary.release_build_required'
    $summary.build_profile = 'release'; $summary.canary_basis_points = 9999; Write-Utf8Json $summaryPath $summary
    Invoke-ExpectFailure $canaryValidator $baseCanary 'm3.calibration.canary.mode_not_full_canary'
    $summary.canary_basis_points = 10000; Write-Utf8Json $summaryPath $summary

    $first = $records[0]
    $first.prompt_text = 'forbidden'
    [IO.File]::WriteAllLines($eventsPath, @($records | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 }), [Text.UTF8Encoding]::new($false))
    Invoke-ExpectFailure $canaryValidator $baseCanary 'm3.calibration.canary.event_field_allowlist_violation'
    $first.Remove('prompt_text')
    $records[32].calibrated_utilization_bps = 7999
    [IO.File]::WriteAllLines($eventsPath, @($records | ForEach-Object { $_ | ConvertTo-Json -Compress -Depth 10 }), [Text.UTF8Encoding]::new($false))
    Invoke-ExpectFailure $canaryValidator $baseCanary 'm3.calibration.canary.utilization_arithmetic_mismatch'

    $head = (git -C $repoRoot rev-parse HEAD).Trim()
    $summary.canary_source_sha = $head
    Write-Utf8Json $summaryPath $summary
    $promotionBase = @{ SummaryPath=$summaryPath; PromotionSourceSha=$head; CurrentSourceSha=$head }
    $promotionBoth = $promotionBase.Clone(); $promotionBoth.OutputPath=$bindingPath; $promotionBoth.BindingPath=$bindingPath
    Invoke-ExpectFailure $promotionValidator $promotionBoth 'm3.calibration.promotion.output_mode_invalid'
    $promotionNone = $promotionBase.Clone()
    Invoke-ExpectFailure $promotionValidator $promotionNone 'm3.calibration.promotion.output_mode_invalid'
    $promotionNoCutover = $promotionBase.Clone(); $promotionNoCutover.OutputPath = $bindingPath
    Invoke-ExpectFailure $promotionValidator $promotionNoCutover 'm3.calibration.promotion.promotion_product_change_missing'

    $savedAck = $env:ZEN_AGENT_M3_LIVE_CANARY_ACK
    try {
        Remove-Item Env:ZEN_AGENT_M3_LIVE_CANARY_ACK -ErrorAction SilentlyContinue
        $runnerOutput = @(& pwsh -NoProfile -File $liveRunner -ProfileDir $profileDir -WorkspaceId 'workspace-test' -PromotionKeyManifest $keyPath -ScenarioManifest $scenarioPath -ExpectedSourceSha $head -OutputPath $summaryPath -EventsPath $eventsPath 2>&1)
        if ($LASTEXITCODE -eq 0 -or ($runnerOutput -join "`n") -notmatch 'm3\.calibration\.live_canary\.provider_cost_ack_missing') {
            throw "live runner did not fail closed without provider-cost ack: $($runnerOutput -join ' | ')"
        }
    } finally {
        if ($null -ne $savedAck) { $env:ZEN_AGENT_M3_LIVE_CANARY_ACK = $savedAck }
    }

    $runnerSource = Get-Content -Raw -LiteralPath $liveRunner
    if ($runnerSource -notmatch [regex]::Escape('$limit * $tier.target / 40000.0')) {
        throw 'live runner initial pressure probe is not bounded by the 4x calibration ratio ceiling'
    }
    $promotionSource = Get-Content -Raw -LiteralPath $promotionValidator
    if ($promotionSource -notmatch [regex]::Escape("[regex]::Replace(`$canonicalBefore, '\s+', '')")) {
        throw 'promotion validator does not normalize rustfmt-only whitespace around the one allowed expression change'
    }

    Write-Output 'M3 calibration canary negative tests status=PASS'
} finally {
    if (Test-Path -LiteralPath $fixtureRoot) {
        $resolved = [IO.Path]::GetFullPath($fixtureRoot)
        $prefix = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target')).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
        if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'm3.calibration.negative.unsafe_cleanup'
        }
        Remove-Item -LiteralPath $resolved -Recurse -Force
    }
}
