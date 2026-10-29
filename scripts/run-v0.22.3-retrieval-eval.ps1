[CmdletBinding()]
param(
    [ValidateSet('Lexical','Semantic','History','All')][string]$Mode = 'Lexical',
    [string]$ModelDir,
    [Parameter(Mandatory)][string]$OutputDir
)
$ErrorActionPreference = 'Stop'
$repository = Split-Path -Parent $PSScriptRoot
if ($Mode -in @('Semantic','All')) {
    if (-not $ModelDir -or -not (Test-Path -LiteralPath $ModelDir -PathType Container)) {
        throw 'semantic.model_missing: provide an existing local ModelDir'
    }
}
if ($Mode -in @('History','All')) { throw 'history.not_implemented: M2 tools have not been implemented' }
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
    } else {
        cargo test --locked --offline -j 1 -p zen-agent-app --test v0223_retrieval_eval capture_real_lexical_baseline -- --exact --nocapture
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
