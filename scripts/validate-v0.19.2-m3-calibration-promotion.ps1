param(
    [Parameter(Mandatory)][string]$SummaryPath,
    [Parameter(Mandatory)][string]$PromotionSourceSha,
    [Parameter(Mandatory)][string]$CurrentSourceSha,
    [string]$OutputPath,
    [string]$BindingPath
)

$ErrorActionPreference = 'Stop'
$repoRoot = Split-Path -Parent $PSScriptRoot
$runtimeBuilderPath = 'crates/zen-agent-app/src/app/runtime_builder.rs'
$allowedPaths = @(
    $runtimeBuilderPath,
    'crates/zen-agent-app/tests/v0192_m3_calibration_rollout_smoke.rs',
    'crates/zen-agent-app/tests/v0192_m3_calibration_characterization_smoke.rs',
    'docs/plans/v0.19.2/evidence/v0192-m3-calibration-live-canary-summary.json',
    'docs/plans/v0.19.2/evidence/v0192-m3-calibration-live-canary-events.jsonl'
)

function Stop-Gate([string]$Reason) {
    [Console]::Error.WriteLine("m3.calibration.promotion.$Reason")
    exit 1
}

function Resolve-RepoPath([string]$Path) {
    if ([IO.Path]::IsPathRooted($Path)) { return [IO.Path]::GetFullPath($Path) }
    return [IO.Path]::GetFullPath((Join-Path $repoRoot $Path))
}

function Invoke-Git([string[]]$Arguments, [string]$Reason) {
    $output = @(& git -C $repoRoot @Arguments 2>&1)
    if ($LASTEXITCODE -ne 0) { Stop-Gate $Reason }
    return ($output -join "`n")
}

function Get-TextSha256([string]$Text) {
    $bytes = [Text.UTF8Encoding]::new($false).GetBytes($Text)
    return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes)).ToLowerInvariant()
}

$hasOutput = -not [string]::IsNullOrWhiteSpace($OutputPath)
$hasBinding = -not [string]::IsNullOrWhiteSpace($BindingPath)
if ($hasOutput -eq $hasBinding) { Stop-Gate 'output_mode_invalid' }

$summaryFullPath = Resolve-RepoPath $SummaryPath
if (-not (Test-Path -LiteralPath $summaryFullPath -PathType Leaf)) { Stop-Gate 'summary_missing' }
try { $summary = Get-Content -Raw -LiteralPath $summaryFullPath | ConvertFrom-Json }
catch { Stop-Gate 'summary_invalid' }
if ([string]$summary.status -ne 'PASS' -or [string]::IsNullOrWhiteSpace([string]$summary.canary_source_sha)) {
    Stop-Gate 'summary_not_pass'
}
$canarySourceSha = [string]$summary.canary_source_sha
$promotionSha = (Invoke-Git @('rev-parse', '--verify', "$PromotionSourceSha^{commit}") 'promotion_sha_invalid').Trim()
$currentSha = (Invoke-Git @('rev-parse', '--verify', "$CurrentSourceSha^{commit}") 'current_sha_invalid').Trim()
$canarySha = (Invoke-Git @('rev-parse', '--verify', "$canarySourceSha^{commit}") 'canary_sha_invalid').Trim()

& git -C $repoRoot merge-base --is-ancestor $canarySha $promotionSha 2>$null
if ($LASTEXITCODE -ne 0) { Stop-Gate 'canary_not_ancestor' }

$changed = @((Invoke-Git @('diff', '--name-only', $canarySha, $promotionSha) 'promotion_diff_failed') -split "`n" |
    ForEach-Object { $_.Trim() } | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
if ($changed -notcontains $runtimeBuilderPath) {
    Stop-Gate 'promotion_product_change_missing'
}
$unexpected = @($changed | Where-Object { $allowedPaths -notcontains $_ })
if ($unexpected.Count -ne 0) {
    Stop-Gate 'promotion_path_set_invalid'
}

$before = Invoke-Git @('show', "${canarySha}:$runtimeBuilderPath") 'canary_runtime_builder_missing'
$after = Invoke-Git @('show', "${promotionSha}:$runtimeBuilderPath") 'promotion_runtime_builder_missing'
$coldPattern = 'self\s*\.\s*config\s*\.\s*calibration_rollout_policy\s*\.\s*unwrap_or_default\s*\(\s*\)'
$releasePattern = 'self\s*\.\s*config\s*\.\s*calibration_rollout_policy\s*\.\s*unwrap_or_else\s*\(\s*CalibrationRolloutPolicy\s*::\s*release_default\s*\)'
if (([regex]::Matches($before, $coldPattern)).Count -ne 1 -or
    ([regex]::Matches($before, $releasePattern)).Count -ne 0) {
    Stop-Gate 'canary_fallback_expression_invalid'
}
if (([regex]::Matches($after, $coldPattern)).Count -ne 0 -or
    ([regex]::Matches($after, $releasePattern)).Count -ne 1) {
    Stop-Gate 'promotion_change_invalid'
}
$canonicalBefore = [regex]::Replace($before, $coldPattern, '__CALIBRATION_ROLLOUT_FALLBACK__')
$canonicalAfter = [regex]::Replace($after, $releasePattern, '__CALIBRATION_ROLLOUT_FALLBACK__')
$normalizedBefore = [regex]::Replace($canonicalBefore, '\s+', '')
$normalizedAfter = [regex]::Replace($canonicalAfter, '\s+', '')
if ($normalizedAfter -ne $normalizedBefore) { Stop-Gate 'promotion_change_invalid' }

& git -C $repoRoot merge-base --is-ancestor $promotionSha $currentSha 2>$null
if ($LASTEXITCODE -ne 0) { Stop-Gate 'promotion_not_ancestor_of_current' }
$postPromotionSource = @((Invoke-Git @('diff', '--name-only', $promotionSha, $currentSha) 'current_source_diff_failed') -split "`n" |
    ForEach-Object { $_.Trim() } | Where-Object { -not [string]::IsNullOrWhiteSpace($_) })
$postPromotionProductSource = @($postPromotionSource | Where-Object { $_ -match '^(bins|crates)/[^/]+/src/' })
if ($postPromotionProductSource.Count -ne 0) { Stop-Gate 'post_promotion_product_source_changed' }

$diffText = Invoke-Git @('diff', '--binary', $canarySha, $promotionSha) 'promotion_diff_failed'
$diffDigest = Get-TextSha256 $diffText
if ($hasOutput) {
    $outputFullPath = Resolve-RepoPath $OutputPath
    $parent = Split-Path -Parent $outputFullPath
    if (-not [string]::IsNullOrWhiteSpace($parent)) { [IO.Directory]::CreateDirectory($parent) | Out-Null }
    $binding = [ordered]@{
        schema_revision = 1
        status = 'PASS'
        canary_source_sha = $canarySha
        promotion_source_sha = $promotionSha
        current_source_sha = $currentSha
        promotion_diff_sha256 = $diffDigest
        allowed_paths = $allowedPaths
        product_source_match = $true
    }
    [IO.File]::WriteAllText(
        $outputFullPath,
        (($binding | ConvertTo-Json -Depth 8) + "`n"),
        [Text.UTF8Encoding]::new($false)
    )
} else {
    $bindingFullPath = Resolve-RepoPath $BindingPath
    if (-not (Test-Path -LiteralPath $bindingFullPath -PathType Leaf)) { Stop-Gate 'binding_missing' }
    try { $binding = Get-Content -Raw -LiteralPath $bindingFullPath | ConvertFrom-Json }
    catch { Stop-Gate 'binding_invalid' }
    if ([int]$binding.schema_revision -ne 1 -or [string]$binding.status -ne 'PASS') {
        Stop-Gate 'binding_invalid'
    }
    if ([string]$binding.canary_source_sha -ne $canarySha -or
        [string]$binding.promotion_source_sha -ne $promotionSha -or
        [string]$binding.current_source_sha -ne $promotionSha -or
        [string]$binding.promotion_diff_sha256 -ne $diffDigest -or
        $binding.product_source_match -ne $true -or
        (@($binding.allowed_paths) -join '|') -ne ($allowedPaths -join '|')) {
        Stop-Gate 'binding_mismatch'
    }
}

Write-Output "M3 calibration promotion validation status=PASS promotion_source_sha=$promotionSha"
