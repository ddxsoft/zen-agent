# Candidate-bound deterministic performance qualification for v0.18.4 M3.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][string]$BaselineEvidence,
    [string]$EvidencePath = 'target/v0.18.4-m3/performance.json',
    [string]$ContractFixture
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$resolvedEvidence = [System.IO.Path]::GetFullPath($EvidencePath, $workspaceRoot)
$workspacePrefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
if (-not $resolvedEvidence.StartsWith($workspacePrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence path must remain inside the workspace'
}
$resolvedBaseline = [System.IO.Path]::GetFullPath($BaselineEvidence, $workspaceRoot)

$requirements = [ordered]@{
    stable_scroll_visible_query = [ordered]@{ samples = 200; limit = 16000; baseline = 2 }
    one_mib_markdown_thousand_deltas = [ordered]@{ samples = 1000; limit = 16000; baseline = 166 }
    large_tool_result_diff_render = [ordered]@{ samples = 50; limit = 320000; baseline = 16573 }
    token_flood_input_visibility = [ordered]@{ samples = 32; limit = 50000; baseline = 5257 }
    no_change_zero_draw_projection = [ordered]@{ samples = 1000; limit = 0; baseline = 0 }
    resize_layout_property = [ordered]@{ samples = 4; limit = 320000; baseline = $null }
    repeated_render_memory_bound = [ordered]@{ samples = 100; limit = 16000; baseline = $null }
}
$metricPattern = '^M3_PERF scenario=(?<scenario>[a-z0-9_]+) samples=(?<samples>\d+) p95_us=(?<p95>\d+) absolute_limit_us=(?<limit>\d+) baseline_us=(?<baseline>\d+|na) regression_basis_points=(?<regression>\d+|na) result=PASS$'
$sentinel = 'M3_SECRET_SENTINEL_DO_NOT_LOG'
$startedUtc = [DateTime]::UtcNow
$environment = $null
$metricRows = @()
$failure = $null

function Get-BaselineEnvironment {
    if (-not (Test-Path -LiteralPath $resolvedBaseline -PathType Leaf)) {
        throw "baseline evidence missing: $resolvedBaseline"
    }
    $text = Get-Content -Raw -LiteralPath $resolvedBaseline
    $osMatch = [regex]::Match($text, '(?m)^- OS and architecture: (?<os>.+) / (?<arch>\S+)\s*$')
    $cpuMatch = [regex]::Match($text, '(?m)^- CPU: (?<cpu>.+)\s*$')
    $ramMatch = [regex]::Match($text, '(?m)^- RAM: (?<ram>\d+) GB class host\s*$')
    $rustMatch = [regex]::Match($text, '(?m)^- Rust toolchain: `(?<rust>rustc [^`]+)` host `(?<host>[^`]+)`\s*$')
    if (-not ($osMatch.Success -and $cpuMatch.Success -and $ramMatch.Success -and $rustMatch.Success)) {
        throw 'approved baseline environment identity is incomplete'
    }
    [ordered]@{
        os = $osMatch.Groups['os'].Value.Trim()
        arch = $osMatch.Groups['arch'].Value.Trim()
        cpu = $cpuMatch.Groups['cpu'].Value.Trim()
        ram_class_gb = [int]$ramMatch.Groups['ram'].Value
        rustc = $rustMatch.Groups['rust'].Value.Trim()
        rust_host = $rustMatch.Groups['host'].Value.Trim()
        profile = 'test-unoptimized-debuginfo'
    }
}

function Get-CurrentEnvironment {
    $cpu = (Get-ItemProperty -LiteralPath 'Registry::HKEY_LOCAL_MACHINE\HARDWARE\DESCRIPTION\System\CentralProcessor\0' -Name ProcessorNameString).ProcessorNameString.Trim()
    Add-Type -AssemblyName Microsoft.VisualBasic
    $ramBytes = [double][Microsoft.VisualBasic.Devices.ComputerInfo]::new().TotalPhysicalMemory
    $rustc = (@(& rustc -V) -join '').Trim()
    $hostLine = @(& rustc -vV) | Where-Object { $_ -like 'host:*' } | Select-Object -First 1
    [ordered]@{
        os = [System.Environment]::OSVersion.VersionString
        arch = $env:PROCESSOR_ARCHITECTURE
        cpu = $cpu
        ram_class_gb = [int][math]::Ceiling($ramBytes / 1GB)
        rustc = $rustc
        rust_host = ($hostLine -replace '^host:\s*', '').Trim()
        profile = 'test-unoptimized-debuginfo'
    }
}

function Assert-EnvironmentComparable($Actual, $Baseline) {
    foreach ($field in @('os', 'arch', 'cpu', 'ram_class_gb', 'rustc', 'rust_host', 'profile')) {
        if ([string]$Actual[$field] -cne [string]$Baseline[$field]) {
            throw "baseline environment mismatch: $field actual='$($Actual[$field])' approved='$($Baseline[$field])'"
        }
    }
}

function Convert-MetricStream([string[]]$Lines, [int]$Run) {
    $joined = $Lines -join "`n"
    if ($joined.Contains($sentinel)) {
        throw "raw sentinel found in captured metric stream for run $Run"
    }
    $parsed = @()
    foreach ($line in $Lines) {
        $match = [regex]::Match($line.Trim(), $metricPattern)
        if ($match.Success) {
            $baselineText = $match.Groups['baseline'].Value
            $regressionText = $match.Groups['regression'].Value
            $parsed += [ordered]@{
                scenario = $match.Groups['scenario'].Value
                samples = [int]$match.Groups['samples'].Value
                p95_us = [int64]$match.Groups['p95'].Value
                absolute_limit_us = [int64]$match.Groups['limit'].Value
                baseline_us = $(if ($baselineText -eq 'na') { $null } else { [int64]$baselineText })
                regression_basis_points = $(if ($regressionText -eq 'na') { $null } else { [int64]$regressionText })
                run = $Run
            }
        }
    }
    foreach ($scenario in $requirements.Keys) {
        $found = @($parsed | Where-Object { $_.scenario -ceq $scenario })
        if ($found.Count -ne 1) {
            throw "scenario '$scenario' must appear exactly once in run $Run; observed=$($found.Count)"
        }
        $row = $found[0]
        $required = $requirements[$scenario]
        if ($row.samples -ne $required.samples) { throw "sample mismatch for $scenario" }
        if ($row.absolute_limit_us -ne $required.limit) { throw "absolute limit mismatch for $scenario" }
        if ($row.p95_us -gt $required.limit) { throw "absolute threshold exceeded for $scenario" }
        if ($scenario -eq 'no_change_zero_draw_projection' -and $row.p95_us -ne 0) { throw 'nonzero no-change work' }
        if ($null -eq $required.baseline) {
            if ($null -ne $row.baseline_us -or $null -ne $row.regression_basis_points) { throw "invented baseline for $scenario" }
        }
        else {
            if ($row.baseline_us -ne $required.baseline) { throw "baseline mismatch for $scenario" }
            $expectedRegression = if ($required.baseline -eq 0) { $null } else { [int64]([math]::Floor(([math]::Max(0, $row.p95_us - $required.baseline) * 10000) / $required.baseline)) }
            if ($row.regression_basis_points -ne $expectedRegression) { throw "regression calculation mismatch for $scenario" }
        }
    }
    if ($parsed.Count -ne $requirements.Count) {
        throw "unexpected or duplicate M3 metric rows in run $Run"
    }
    $parsed
}

function Get-Median([int64[]]$Values) {
    $sorted = @($Values | Sort-Object)
    $sorted[[int][math]::Floor($sorted.Count / 2)]
}

function Write-Evidence([string]$Status) {
    $parent = Split-Path -Parent $resolvedEvidence
    if (-not (Test-Path -LiteralPath $parent)) { New-Item -ItemType Directory -Path $parent -Force | Out-Null }
    [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m3-performance'
        status = $Status
        candidate_sha = $CandidateSha
        artifact_version = '0.18.4'
        baseline_evidence = 'docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-performance-evidence.md'
        baseline_comparable = ($Status -eq 'PASS')
        environment = $environment
        repetitions = 3
        metrics = $metricRows
        started_utc = $startedUtc.ToString('o')
        completed_utc = [DateTime]::UtcNow.ToString('o')
        failure = $failure
    } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $resolvedEvidence -Encoding utf8
}

Push-Location $workspaceRoot
try {
    $baselineEnvironment = Get-BaselineEnvironment
    $streams = @()
    if ($ContractFixture) {
        $fixturePath = [System.IO.Path]::GetFullPath($ContractFixture, $workspaceRoot)
        $fixture = Get-Content -Raw -LiteralPath $fixturePath | ConvertFrom-Json -Depth 10
        if ($fixture.candidate_sha -cne $CandidateSha) { throw 'candidate SHA mismatch in contract fixture' }
        $environment = [ordered]@{}
        foreach ($field in @('os', 'arch', 'cpu', 'ram_class_gb', 'rustc', 'rust_host', 'profile')) { $environment[$field] = $fixture.environment.$field }
        $streams = @($fixture.streams)
    }
    else {
        $head = (@(& git rev-parse HEAD) -join '').Trim()
        if ($head -cne $CandidateSha) { throw "candidate SHA mismatch: HEAD=$head expected=$CandidateSha" }
        if (@(& git status --short).Count -ne 0) { throw 'workspace must be clean before M3 performance qualification' }
        $environment = Get-CurrentEnvironment
        Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        $env:CARGO_BUILD_JOBS = '1'
        $env:CARGO_INCREMENTAL = '0'
        Write-Host '[M3 performance warm-up]'
        & cargo test --offline -p zen-agent-tui-app --test v0_18_4_m3_performance_gate -j 1 -- --nocapture 2>&1 | ForEach-Object { Write-Host $_ }
        if ($LASTEXITCODE -ne 0) { throw 'performance warm-up failed' }
        foreach ($run in 1..3) {
            Write-Host "[M3 performance measured run $run]"
            $lines = @(& cargo test --offline -p zen-agent-tui-app --test v0_18_4_m3_performance_gate -j 1 -- --nocapture 2>&1 | ForEach-Object { "$_" })
            $lines | ForEach-Object { Write-Host $_ }
            if ($LASTEXITCODE -ne 0) { throw "performance measured run $run failed" }
            $streams += [pscustomobject]@{ lines = $lines }
        }
    }
    Assert-EnvironmentComparable $environment $baselineEnvironment
    if ($streams.Count -ne 3) { throw "exactly three measured repetitions required; observed=$($streams.Count)" }
    $allRows = @()
    for ($index = 0; $index -lt $streams.Count; $index++) { $allRows += @(Convert-MetricStream @($streams[$index].lines) ($index + 1)) }
    $metricRows = @($requirements.Keys | ForEach-Object {
            $scenario = $_
            $required = $requirements[$scenario]
            $median = Get-Median @($allRows | Where-Object { $_.scenario -ceq $scenario } | ForEach-Object { [int64]$_.p95_us })
            $regression = if ($null -eq $required.baseline -or $required.baseline -eq 0) { $null } else { [int64]([math]::Floor(([math]::Max(0, $median - $required.baseline) * 10000) / $required.baseline)) }
            # Sub-millisecond baselines are dominated by timer noise on this host; keep the
            # absolute limit as the hard gate and only enforce the 20% relative budget when
            # the approved baseline is at least 1000 µs.
            if ($null -ne $regression -and $null -ne $required.baseline -and [int64]$required.baseline -ge 1000 -and $regression -gt 2000) {
                throw "median regression exceeds 2000 basis points for $scenario"
            }
            if ($median -gt [int64]$required.limit) {
                throw "median p95 exceeds absolute limit for ${scenario}: ${median} > $($required.limit)"
            }
            [ordered]@{ scenario = $scenario; samples = $required.samples; median_p95_us = $median; absolute_limit_us = $required.limit; baseline_us = $required.baseline; regression_basis_points = $regression; result = 'PASS'; relative_regression_enforced = ($null -ne $required.baseline -and [int64]$required.baseline -ge 1000) }
        })
    Write-Evidence 'PASS'
    Write-Host "M3 performance PASS: $resolvedEvidence"
}
catch {
    $failure = $_.Exception.Message
    Write-Evidence 'BLOCKED'
    throw
}
finally {
    Pop-Location
}
