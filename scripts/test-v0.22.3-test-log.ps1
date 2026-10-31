param([string]$ActualSemanticLog)
$ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'v0223-test-log.ps1')
function Assert([bool]$Condition,[string]$Message) { if (-not $Condition) { throw $Message } }
$fixture = @('test semantic ... capacity 1000: p95=51ms', 'capacity 10000: p95=452ms', 'ok', 'test history ... {"cases":80}', 'ok', 'test rejected ... panic message', 'FAILED', 'test snapshot ... ignored, helper', 'test result: FAILED. 2 passed; 1 failed; 1 ignored; 0 measured; 0 filtered out; finished in 1s')
$p=Read-V0223TestLog $fixture
Assert ($p.tests.Count -eq 4) 'multiline output must preserve every discovered test'
Assert ($p.complete) 'valid complete Rust summary must reconcile'
Assert (@($p.tests | Where-Object status -eq 'ok').Count -eq 2) 'passed count'
Assert (@($p.tests | Where-Object status -eq 'FAILED').Count -eq 1) 'failure must remain failed'
Assert (@($p.tests | Where-Object status -eq 'ignored').Count -eq 1) 'ignored must remain ignored'
foreach ($invalid in @(@('error: compile failed'), @('running 0 tests','test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s'), @('test missing ... output only'), @('test a ... ok','test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s'), @('test a ... FAILED','test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0s'))) {
    Assert (-not (Read-V0223TestLog $invalid).complete) 'missing/zero/mismatched summary cannot pass'
}
if ($ActualSemanticLog) {
    $real=Read-V0223TestLog (Get-Content -LiteralPath $ActualSemanticLog)
    Assert ($real.tests.Count -eq 3 -and $real.complete) 'actual semantic three-test log must reconcile'
}
Write-Output 'PASS: multiline, failure, ignored, zero/absent/mismatched summary and optional actual semantic log'
