$ErrorActionPreference='Stop'
$root='docs/plans/v0.24.0/evidence/m0'
$inventory=Get-Content -LiteralPath (Join-Path $root 'logs/t22-gates-inventory.json') -Encoding UTF8 -Raw | ConvertFrom-Json
$actualTargets=@()
foreach($batch in @('t22-app','t22-adapters','t22-cli','t22-tui','t22-service')) {
    $summary=(& (Join-Path $PSScriptRoot 'summarize-tests.ps1') -Prefix $batch -Exact | Out-String) | ConvertFrom-Json
    foreach($target in $summary.targets) {
        $gate=@($inventory.gates | Where-Object { [IO.Path]::GetFileNameWithoutExtension($_.file) -eq $target.target })
        if($gate.Count -ne 1 -or $null -eq $target.passed -or $gate[0].tests.Count -ne ($target.passed+$target.failed+$target.ignored+$target.filtered)) { throw "Discovery mismatch $batch/$($target.target)" }
        $hashAlgorithm=[Security.Cryptography.SHA256]::Create()
        try { $sourceHash=[BitConverter]::ToString($hashAlgorithm.ComputeHash([IO.File]::ReadAllBytes((Join-Path (Get-Location) $gate[0].file)))).Replace('-','').ToLowerInvariant() } finally { $hashAlgorithm.Dispose() }
        if($sourceHash -ne $gate[0].sha256) { throw "Source changed $($gate[0].file)" }
        $actualTargets+=$target
    }
}
if($actualTargets.Count -ne 8) { throw 'Missing required target' }
$guards=@($inventory.gates.tests | Where-Object legacy_facade_early_return).Count
$audit=[ordered]@{utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);targets=$actualTargets;passed=($actualTargets|Measure-Object passed -Sum).Sum;failed=($actualTargets|Measure-Object failed -Sum).Sum;ignored=($actualTargets|Measure-Object ignored -Sum).Sum;source_test_functions=@($inventory.gates.tests).Count;lexical_assertions=($inventory.gates.tests.assertion_lines | Measure-Object).Count;legacy_early_return_tests=$guards;legacy_facade_exists=(Test-Path 'crates/zen-agent-app/src/session_runtime.rs')}
$audit|ConvertTo-Json -Depth 7|Set-Content -LiteralPath (Join-Path $root 'logs/t22-results-audit.json') -Encoding UTF8
[pscustomobject]@{targets=$actualTargets.Count;passed=$audit.passed;failed=$audit.failed;ignored=$audit.ignored;source_test_functions=$audit.source_test_functions;source_hashes_match=$true;legacy_early_return_tests=$guards}|ConvertTo-Json
