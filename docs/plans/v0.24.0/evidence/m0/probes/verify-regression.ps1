$ErrorActionPreference = 'Stop'
$root = 'docs/plans/v0.24.0/evidence/m0/logs'
$summaryScript = Join-Path $PSScriptRoot 'summarize-tests.ps1'
$targets = @()
$expected = @{}
foreach ($batchId in @('t21-app','t21-adapters','t21-service')) {
    $summary = (& $summaryScript -Prefix $batchId -Exact | Out-String) | ConvertFrom-Json
    foreach ($target in $summary.targets) {
        if ($null -eq $target.passed -or $null -eq $target.failed) { throw "Missing summary $batchId/$($target.target)" }
        $targets += $target
        foreach ($case in $target.failures) { $expected[($batchId+'|'+$target.target+'|'+$case)] = $false }
    }
}
$reruns = @()
foreach ($recordFile in Get-ChildItem -LiteralPath $root -Filter 't21*-r??.json') {
    $record = Get-Content -LiteralPath $recordFile.FullName -Raw -Encoding UTF8 | ConvertFrom-Json
    if ($record.id -notmatch '^(t21-(?:app|adapters|service))-r\d{2}$') { continue }
    $batchId = $Matches[1]
    $testIndex = [array]::IndexOf($record.arguments,'--test')
    $testTarget = $record.arguments[$testIndex+1]
    $case = $record.arguments[$testIndex+2]
    $key = $batchId+'|'+$testTarget+'|'+$case
    if (!$expected.ContainsKey($key) -or $expected[$key]) { throw "Unexpected/duplicate rerun $key" }
    $summary = (& $summaryScript -Prefix $record.id -Exact | Out-String) | ConvertFrom-Json
    if ($summary.targets.Count -ne 1) { throw "Wrong discovery $($record.id)" }
    $actual = $summary.targets[0]
    $original = $targets | Where-Object { $_.batch -eq $batchId -and $_.target -eq $testTarget }
    $expectedFiltered = $original.passed+$original.failed+$original.ignored-1
    if ($record.exit_code -ne 101 -or $actual.passed -ne 0 -or $actual.failed -ne 1 -or $actual.ignored -ne 0 -or $actual.filtered -ne $expectedFiltered -or $actual.failures.Count -ne 1 -or $actual.failures[0] -ne $case) { throw "Rerun changed outcome $($record.id)" }
    $expected[$key]=$true
    $reruns += [pscustomobject]@{ id=$record.id; target=$testTarget; case=$case; exit_code=$record.exit_code; passed=$actual.passed; failed=$actual.failed; filtered=$actual.filtered }
}
if ($targets.Count -ne 12 -or $expected.Count -ne 23 -or @($expected.Values | Where-Object { !$_ }).Count -ne 0) { throw 'Incomplete baseline/rerun audit' }
$audit = [ordered]@{ utc=[DateTime]::UtcNow.ToString('o'); source_commit=(& git rev-parse HEAD); initial_targets=$targets; initial_passed=($targets | Measure-Object passed -Sum).Sum; initial_failed=($targets | Measure-Object failed -Sum).Sum; initial_ignored=($targets | Measure-Object ignored -Sum).Sum; individually_reproduced=$reruns }
$audit | ConvertTo-Json -Depth 7 | Set-Content -LiteralPath (Join-Path $root 't21-rerun-results.json') -Encoding UTF8
[pscustomobject]@{initial_targets=$targets.Count; passed=$audit.initial_passed; failed=$audit.initial_failed; ignored=$audit.initial_ignored; individually_reproduced=$reruns.Count; audit='t21-rerun-results.json'} | ConvertTo-Json
