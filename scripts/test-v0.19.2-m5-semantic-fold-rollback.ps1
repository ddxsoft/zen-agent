param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

$output = @(& cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke semantic_fold_rollback_keeps_guards_and_other_policies_stable -- --exact 2>&1)
if ($LASTEXITCODE -ne 0 -or ($output -join "`n") -notmatch '1 passed') {
  throw "m5.semantic_fold.rollback.failed"
}

Write-Output 'M5_SEMANTIC_FOLD_ROLLBACK_PASS'
