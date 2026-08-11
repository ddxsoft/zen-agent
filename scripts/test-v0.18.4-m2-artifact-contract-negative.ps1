[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Get-Location).Path)
$stage = Join-Path $workspaceRoot 'target/v0.18.4-m2-artifact-negative'
New-Item -ItemType Directory -Force -Path $stage | Out-Null

$metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE -ne 0) {
    throw 'cargo metadata failed'
}
$cli = $metadata.packages | Where-Object name -eq 'zen-agent-cli'
$tui = $metadata.packages | Where-Object name -eq 'zen-agent-tui'
$probe = $tui.targets | Where-Object name -eq 'zen-agent-tui-terminal-restore-probe'
if ($null -eq $probe) {
    throw 'negative fixture probe source target missing'
}
$legacyTui = $probe | ConvertTo-Json -Depth 20 | ConvertFrom-Json
$legacyTui.name = 'zen-agent-tui'
$cli.targets = @($cli.targets | Where-Object {
    (@($_.kind) -notcontains 'bin') -or $_.name -eq 'zen'
})
$tui.targets = @($tui.targets | Where-Object {
    (@($_.kind) -notcontains 'bin') -or $_.name -eq 'zen-agent-tui-terminal-restore-probe'
})
$tui.targets = @($tui.targets) + @($legacyTui)

$metadataPath = Join-Path $stage 'metadata.json'
$metadata | ConvertTo-Json -Depth 100 | Set-Content -LiteralPath $metadataPath -Encoding utf8
$validator = Join-Path $workspaceRoot 'scripts/test-v0.18.4-m2-artifact-contract.ps1'
$pwsh = (Get-Process -Id $PID).Path
$output = & $pwsh -NoProfile -File $validator -MetadataPath $metadataPath 2>&1
$exitCode = $LASTEXITCODE
if ($exitCode -eq 0) {
    throw 'negative artifact metadata was accepted'
}
if (($output -join "`n") -notmatch 'forbidden binary target') {
    throw "wrong negative failure: $($output -join "`n")"
}

Write-Output 'M2_ARTIFACT_NEGATIVE_PASS case=forbidden-binary-target'
