[CmdletBinding()]
param(
    [ValidateSet('Lexical','Semantic','History','All')][string]$Mode = 'Lexical',
    [string]$ModelDir,
    [Parameter(Mandatory)][string]$OutputDir,
    [string]$CompatibleManifest,
    [string]$AnswerReview,
    [switch]$Recheck
)
$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
if ($Recheck -and $Mode -ne 'All') { throw 'qualification.recheck_requires_all_mode' }
if ($Mode -in @('Semantic','All')) {
    if (-not $ModelDir -or -not (Test-Path -LiteralPath $ModelDir -PathType Container)) {
        throw 'semantic.model_missing: provide an existing local ModelDir'
    }
}
if ($Mode -eq 'All') {
    & (Join-Path $PSScriptRoot 'run-v0.22.3-qualification.ps1') -ModelDir $ModelDir -OutputDir $OutputDir -CompatibleManifest $CompatibleManifest -AnswerReview $AnswerReview -Recheck:$Recheck
    return
}
$previous = $env:ZEN_V0223_EVAL_OUTPUT
$previousModel = $env:ZEN_V0223_MODEL_DIR
$resolvedModel = if ($ModelDir) { (Resolve-Path -LiteralPath $ModelDir).Path } else { $null }
Push-Location $repository
try {
    $env:ZEN_V0223_EVAL_OUTPUT = if ([IO.Path]::IsPathRooted($OutputDir)) {
        [IO.Path]::GetFullPath($OutputDir)
    } else { [IO.Path]::GetFullPath((Join-Path $repository $OutputDir)) }
    if ($Mode -eq 'Semantic') {
        $env:ZEN_V0223_MODEL_DIR = $resolvedModel
        cargo test --locked --offline -j 1 -p zen-agent-app --features local-embeddings --test v0223_retrieval_eval semantic_live -- --nocapture --test-threads=1
        if ($LASTEXITCODE -ne 0) { throw "semantic qualification failed: exit $LASTEXITCODE" }
        $summary = Join-Path $env:ZEN_V0223_EVAL_OUTPUT 'semantic-summary.json'
    } elseif ($Mode -eq 'History') {
        $previousHistory = $env:ZEN_V0223_HISTORY_EVAL_OUTPUT
        try {
            $env:ZEN_V0223_HISTORY_EVAL_OUTPUT = $env:ZEN_V0223_EVAL_OUTPUT
            cargo test --locked --offline -j 1 -p zen-agent-app --features local-embeddings --test v0223_retrieval_eval history_eval:: -- --nocapture --test-threads=1
            if ($LASTEXITCODE -ne 0) { throw "history evaluation failed: exit $LASTEXITCODE" }
            $summary = Join-Path $env:ZEN_V0223_EVAL_OUTPUT 'history80-summary.json'
        } finally { $env:ZEN_V0223_HISTORY_EVAL_OUTPUT = $previousHistory }
    } else {
        cargo test --locked --offline -j 1 -p zen-agent-app --features local-embeddings --test v0223_retrieval_eval capture_real_lexical_baseline -- --exact --nocapture
        if ($LASTEXITCODE -ne 0) { throw "lexical evaluation failed: exit $LASTEXITCODE" }
        $summary = Join-Path $env:ZEN_V0223_EVAL_OUTPUT 'summary.json'
    }
    if (-not (Test-Path -LiteralPath $summary)) { throw 'evaluation did not produce summary.json' }
    Write-Output $summary
} finally {
    $env:ZEN_V0223_EVAL_OUTPUT = $previous
    $env:ZEN_V0223_MODEL_DIR = $previousModel
    Pop-Location
}
