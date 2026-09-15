[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$cargo = (Get-Command cargo -ErrorAction Stop).Source

Push-Location $repo
try {
    & $cargo test -j 1 -p zen-agent-adapters --test v0200_m5_source_closure
    $exitCode = $LASTEXITCODE
} finally {
    Pop-Location
}

if ($exitCode -eq 0) {
    Write-Output 'v0.20.0 M5 source closure: PASS'
} else {
    Write-Error "v0.20.0 M5 source closure: FAIL (exit=$exitCode)"
}
exit $exitCode
