# Source-contract harness for M5 Windows/Linux platform runners.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$workspace = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$windowsRunner = Join-Path $PSScriptRoot 'validate-v0.18.3-m5-windows-platform.ps1'
$linuxRunner = Join-Path $PSScriptRoot 'validate-v0.18.3-m5-linux-platform.sh'

$requiredIds = @(
    'default_root_next'
    'default_chat_next'
    'explicit_root_legacy'
    'explicit_chat_legacy'
    'legacy_shim'
    'next_interaction_restore'
    'plain_repl_mode'
    'piped_ask_mode'
    'each_line_mode'
)

if (-not (Test-Path -LiteralPath $windowsRunner)) {
    throw 'RED: missing windows platform runner validate-v0.18.3-m5-windows-platform.ps1'
}
if (-not (Test-Path -LiteralPath $linuxRunner)) {
    throw 'RED: missing linux platform runner validate-v0.18.3-m5-linux-platform.sh'
}

$windowsText = Get-Content -Raw -LiteralPath $windowsRunner
$linuxText = Get-Content -Raw -LiteralPath $linuxRunner

foreach ($id in $requiredIds) {
    if ($windowsText -notmatch [regex]::Escape($id)) {
        throw "windows runner missing scenario id: $id"
    }
    if ($linuxText -notmatch [regex]::Escape($id)) {
        throw "linux runner missing scenario id: $id"
    }
}

$windowsRequired = @(
    @{ Pattern = 'CandidateSha|candidate_sha'; Name = 'exact SHA' }
    @{ Pattern = 'discovered_tests|Assert-NonZeroDiscovery|zero discovery'; Name = 'nonzero discovery' }
    @{ Pattern = '\$env:OS|Windows_NT|non-Windows'; Name = 'native OS identity' }
    @{ Pattern = 'sentinel_absent|sentinel'; Name = 'safe-sentinel absence' }
    @{ Pattern = 'terminal_restored|terminal restore'; Name = 'terminal restore' }
)
foreach ($req in $windowsRequired) {
    if ($windowsText -notmatch $req.Pattern) {
        throw "windows runner missing requirement: $($req.Name)"
    }
}

$linuxRequired = @(
    @{ Pattern = 'CANDIDATE_SHA|candidate_sha'; Name = 'exact SHA' }
    @{ Pattern = 'discovered|discovery|zero'; Name = 'nonzero discovery' }
    @{ Pattern = 'uname -s|Linux'; Name = 'native OS identity' }
    @{ Pattern = 'sentinel'; Name = 'safe-sentinel absence' }
    @{ Pattern = 'terminal_restored|terminal restore|restored'; Name = 'terminal restore' }
)
foreach ($req in $linuxRequired) {
    if ($linuxText -notmatch $req.Pattern) {
        throw "linux runner missing requirement: $($req.Name)"
    }
}

# Explicit rejection of wrong OS
if ($windowsText -notmatch 'non-Windows|OS -ne|Windows_NT') {
    throw 'windows runner must reject non-Windows $env:OS'
}
if ($linuxText -notmatch 'uname -s' -or $linuxText -notmatch 'Linux') {
    throw 'linux runner must reject non-Linux uname -s'
}

Write-Host 'M5 platform runner contract PASS'
exit 0
