# Negative contract coverage for the v0.18.4 M3 performance validator.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$validator = Join-Path $PSScriptRoot 'validate-v0.18.4-m3-performance.ps1'
$baseline = Join-Path $workspaceRoot 'docs/plans/v0.18.2/2026-08-09-zen-agent-v0.18.2-m6-performance-evidence.md'
$scratch = Join-Path $workspaceRoot 'target/v0.18.4-m3/performance-negative'
$candidate = '1111111111111111111111111111111111111111'
if (Test-Path -LiteralPath $scratch) { Remove-Item -LiteralPath $scratch -Recurse -Force }
New-Item -ItemType Directory -Path $scratch -Force | Out-Null

$baselineText = Get-Content -Raw -LiteralPath $baseline
$os = [regex]::Match($baselineText, '(?m)^- OS and architecture: (?<os>.+) / (?<arch>\S+)\s*$')
$cpu = [regex]::Match($baselineText, '(?m)^- CPU: (?<cpu>.+)\s*$')
$rust = [regex]::Match($baselineText, '(?m)^- Rust toolchain: `(?<rust>rustc [^`]+)` host `(?<host>[^`]+)`\s*$')
$environment = [ordered]@{ os = $os.Groups['os'].Value.Trim(); arch = $os.Groups['arch'].Value.Trim(); cpu = $cpu.Groups['cpu'].Value.Trim(); ram_class_gb = 16; rustc = $rust.Groups['rust'].Value.Trim(); rust_host = $rust.Groups['host'].Value.Trim(); profile = 'test-unoptimized-debuginfo' }
$validLines = @(
    'M3_PERF scenario=stable_scroll_visible_query samples=200 p95_us=2 absolute_limit_us=16000 baseline_us=2 regression_basis_points=0 result=PASS'
    'M3_PERF scenario=one_mib_markdown_thousand_deltas samples=1000 p95_us=166 absolute_limit_us=16000 baseline_us=166 regression_basis_points=0 result=PASS'
    'M3_PERF scenario=large_tool_result_diff_render samples=50 p95_us=16573 absolute_limit_us=320000 baseline_us=16573 regression_basis_points=0 result=PASS'
    'M3_PERF scenario=token_flood_input_visibility samples=32 p95_us=5257 absolute_limit_us=50000 baseline_us=5257 regression_basis_points=0 result=PASS'
    'M3_PERF scenario=no_change_zero_draw_projection samples=1000 p95_us=0 absolute_limit_us=0 baseline_us=0 regression_basis_points=na result=PASS'
    'M3_PERF scenario=resize_layout_property samples=4 p95_us=80000 absolute_limit_us=320000 baseline_us=na regression_basis_points=na result=PASS'
    'M3_PERF scenario=repeated_render_memory_bound samples=100 p95_us=1 absolute_limit_us=16000 baseline_us=na regression_basis_points=na result=PASS'
)

function Write-Fixture([string]$Name, [object]$Environment, [object[]]$Streams, [string]$FixtureCandidate = $candidate) {
    $path = Join-Path $scratch "$Name.json"
    [ordered]@{ candidate_sha = $FixtureCandidate; environment = $Environment; streams = $Streams } | ConvertTo-Json -Depth 8 | Set-Content -LiteralPath $path -Encoding utf8
    $path
}

function Assert-Rejected([string]$Name, [scriptblock]$Mutate, [string]$FixtureCandidate = $candidate) {
    $streams = @(
        [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
        [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
        [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
    )
    $caseEnvironment = [ordered]@{} + $environment
    & $Mutate $streams $caseEnvironment
    $fixture = Write-Fixture $Name $caseEnvironment $streams $FixtureCandidate
    $evidence = Join-Path $scratch "$Name-evidence.json"
    & pwsh -NoProfile -File $validator -CandidateSha $candidate -BaselineEvidence $baseline -EvidencePath $evidence -ContractFixture $fixture *> $null
    if ($LASTEXITCODE -eq 0) { throw "negative case unexpectedly accepted: $Name" }
    $result = Get-Content -Raw -LiteralPath $evidence | ConvertFrom-Json
    if ($result.status -ne 'BLOCKED') { throw "negative case did not serialize BLOCKED: $Name" }
    Write-Host "PASS negative: $Name"
}

$validStreams = @(
    [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
    [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
    [ordered]@{ lines = @($validLines | ForEach-Object { "$_" }) }
)
$validFixture = Write-Fixture 'valid' $environment $validStreams
$validHashBefore = (Get-FileHash -Algorithm SHA256 -LiteralPath $validFixture).Hash
& pwsh -NoProfile -File $validator -CandidateSha $candidate -BaselineEvidence $baseline -EvidencePath (Join-Path $scratch 'valid-evidence.json') -ContractFixture $validFixture *> $null
if ($LASTEXITCODE -ne 0) { throw 'valid performance fixture was rejected' }

Assert-Rejected 'missing-scenario' { param($s, $e) $s[1].lines = @($s[1].lines | Where-Object { $_ -notlike '*scenario=resize_layout_property *' }) }
Assert-Rejected 'duplicate-scenario' { param($s, $e) $s[1].lines += $s[1].lines[0] }
Assert-Rejected 'interaction-above-16ms' { param($s, $e) $s[1].lines = @($s[1].lines -replace 'p95_us=2 absolute_limit_us=16000', 'p95_us=16001 absolute_limit_us=16000') }
Assert-Rejected 'input-above-50ms' { param($s, $e) $s[1].lines = @($s[1].lines -replace 'p95_us=5257 absolute_limit_us=50000', 'p95_us=50001 absolute_limit_us=50000') }
Assert-Rejected 'nonzero-no-change' { param($s, $e) $s[1].lines = @($s[1].lines -replace 'p95_us=0 absolute_limit_us=0 baseline_us=0', 'p95_us=1 absolute_limit_us=0 baseline_us=0') }
Assert-Rejected 'heap-cardinality-growth' { param($s, $e) $s[1].lines = @($s[1].lines -replace '(scenario=repeated_render_memory_bound .*)result=PASS', '$1result=FAIL') }
Assert-Rejected 'regression-2001-basis-points' {
    param($s, $e)
    foreach ($index in 0..2) {
        $s[$index].lines = @($s[$index].lines -replace 'p95_us=16573 absolute_limit_us=320000 baseline_us=16573 regression_basis_points=0', 'p95_us=19900 absolute_limit_us=320000 baseline_us=16573 regression_basis_points=2008')
    }
}
Assert-Rejected 'baseline-environment-mismatch' { param($s, $e) $e.cpu = 'different cpu class' }
Assert-Rejected 'candidate-sha-mismatch' { param($s, $e) } '2222222222222222222222222222222222222222'
Assert-Rejected 'raw-sentinel' { param($s, $e) $s[1].lines += 'M3_SECRET_SENTINEL_DO_NOT_LOG' }

$validHashAfter = (Get-FileHash -Algorithm SHA256 -LiteralPath $validFixture).Hash
if ($validHashAfter -cne $validHashBefore) { throw 'valid fixture changed during negative testing' }
Write-Host 'M3 performance negative suite PASS (10 rejection branches)'
