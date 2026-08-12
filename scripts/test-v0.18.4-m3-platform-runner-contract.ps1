# Source-contract harness for v0.18.4 M3 Windows/Linux platform runners.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'
$windowsRunner = Join-Path $PSScriptRoot 'validate-v0.18.4-m3-windows-platform.ps1'
$linuxRunner = Join-Path $PSScriptRoot 'validate-v0.18.4-m3-linux-platform.sh'

$requiredIds = @(
    'canonical_root_tui'
    'canonical_chat_tui'
    'canonical_launch_restore'
    'terminal_restore_normal_error_panic'
    'composer_input_paste_submit'
    'resize_scroll_layout'
    'operator_navigation'
    'plain_repl_mode'
    'piped_ask_mode'
    'each_line_mode'
    'ctrl_c_ctrl_q'
    'artifact_identity_and_sentinel'
)

if (-not (Test-Path -LiteralPath $windowsRunner)) {
    throw 'RED: missing windows platform runner validate-v0.18.4-m3-windows-platform.ps1'
}
if (-not (Test-Path -LiteralPath $linuxRunner)) {
    throw 'RED: missing linux platform runner validate-v0.18.4-m3-linux-platform.sh'
}

$windowsText = Get-Content -Raw -LiteralPath $windowsRunner
$linuxText = Get-Content -Raw -LiteralPath $linuxRunner

foreach ($id in $requiredIds) {
    if (-not $windowsText.Contains($id)) {
        throw "windows runner missing scenario id: $id"
    }
    if (-not $linuxText.Contains($id)) {
        throw "linux runner missing scenario id: $id"
    }
}

foreach ($forbidden in @(
        'explicit_root_legacy'
        'explicit_chat_legacy'
        'legacy_shim'
        'next_interaction_restore'
        '--ui legacy'
        'zen-agent-tui.exe'
    )) {
    if ($windowsText.Contains($forbidden) -or $linuxText.Contains($forbidden)) {
        throw "retired scenario: $forbidden"
    }
}

$windowsRequired = @(
    @{ Pattern = 'CandidateSha|candidate_sha'; Name = 'exact SHA' }
    @{ Pattern = 'status --short|workspace must be clean'; Name = 'clean workspace' }
    @{ Pattern = 'discovered_tests|Assert-NonZeroDiscovery|zero discovery'; Name = 'nonzero discovery' }
    @{ Pattern = '\$env:OS|Windows_NT|non-Windows'; Name = 'native OS identity' }
    @{ Pattern = 'sentinel_absent|sentinel'; Name = 'safe-sentinel absence' }
    @{ Pattern = 'terminal_restored|terminal restore'; Name = 'terminal restore' }
    @{ Pattern = "artifact_version\s*=\s*'0\.18\.4'|artifact_version.*=.*0\.18\.4"; Name = 'artifact version 0.18.4' }
)
foreach ($req in $windowsRequired) {
    if ($windowsText -notmatch $req.Pattern) {
        throw "windows runner missing requirement: $($req.Name)"
    }
}

$linuxRequired = @(
    @{ Pattern = 'CANDIDATE_SHA|candidate_sha'; Name = 'exact SHA' }
    @{ Pattern = 'status --porcelain|workspace must be clean'; Name = 'clean workspace' }
    @{ Pattern = 'discovered|discovery|zero'; Name = 'nonzero discovery' }
    @{ Pattern = 'uname -s|Linux'; Name = 'native OS identity' }
    @{ Pattern = 'sentinel'; Name = 'safe-sentinel absence' }
    @{ Pattern = 'terminal_restored|terminal restore|restored'; Name = 'terminal restore' }
    @{ Pattern = '0\.18\.4'; Name = 'artifact version 0.18.4' }
    @{ Pattern = 'inferred_from_windows:\s*false|inferred_from_windows": false'; Name = 'linux inference false' }
)
foreach ($req in $linuxRequired) {
    if ($linuxText -notmatch $req.Pattern) {
        throw "linux runner missing requirement: $($req.Name)"
    }
}

if ($windowsText -notmatch 'non-Windows|OS -ne|Windows_NT') {
    throw 'windows runner must reject non-Windows $env:OS'
}
if ($linuxText -notmatch 'uname -s' -or $linuxText -notmatch 'Linux') {
    throw 'linux runner must reject non-Linux uname -s'
}
if ($linuxText -notmatch '/dev/ptmx' -and $linuxText -notmatch 'native PTY') {
    throw 'linux runner must require native PTY usability'
}
if ($linuxText -notmatch 'python3') {
    throw 'linux runner must serialize JSON with python3'
}

Write-Host 'M3 platform runner contract PASS'
exit 0
