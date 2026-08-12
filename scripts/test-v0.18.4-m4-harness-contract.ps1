# Source-contract harness for v0.18.4 M4 focused/artifact/closure validators.
# RED until the three validators exist with frozen Qualification-closed contracts.

[CmdletBinding()]
param()

$ErrorActionPreference = 'Stop'

$focused = Join-Path $PSScriptRoot 'validate-v0.18.4-m4-focused-gates.ps1'
$artifact = Join-Path $PSScriptRoot 'validate-v0.18.4-m4-artifact-manifest.ps1'
$closure = Join-Path $PSScriptRoot 'validate-v0.18.4-m4-closure.ps1'

foreach ($path in @($focused, $artifact, $closure)) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "RED: missing validator $($path | Split-Path -Leaf)"
    }
}

$focusedText = Get-Content -Raw -LiteralPath $focused
$artifactText = Get-Content -Raw -LiteralPath $artifact
$closureText = Get-Content -Raw -LiteralPath $closure

$packages = @(
    'zen-agent-client'
    'zen-agent-presentation'
    'zen-agent-tui-app'
    'zen-agent-cli'
    'zen-agent-tui'
    'zen-agent-service'
    'zen-agent-acp'
)
foreach ($pkg in $packages) {
    if (-not $focusedText.Contains($pkg)) {
        throw "focused-gates runner missing package: $pkg"
    }
}

foreach ($name in @(
        'zen-agent-service'
        'zen'
        'zen-agent-acp'
        'zen-agent-channeld'
        'zen-agent-cli'
        'zen-agent-tui'
        'zen-m3-next-rehearsal'
        'zen-agent-tui-terminal-restore-probe'
    )) {
    if (-not $artifactText.Contains($name)) {
        throw "artifact-manifest builder missing binary name: $name"
    }
}

if ($closureText -match 'Conditional|CONDITIONAL') {
    # Allowed only when rejecting Conditional as a forbidden token.
    if ($closureText -notmatch 'forbidden|reject|Assert-NoForbidden|must not|never emit') {
        throw 'closure validator mentions Conditional without a rejection contract'
    }
}

if ($closureText -notmatch 'serialized_workspace_final_gate') {
    throw 'closure validator must record serialized_workspace_final_gate'
}
if ($closureText -notmatch 'NOT RUN') {
    throw 'closure validator must hard-code serialized gate as NOT RUN'
}
if ($closureText -notmatch 'Qualification-closed') {
    throw 'closure success path must use Qualification-closed'
}
if ($closureText -notmatch 'INCOMPLETE') {
    throw 'closure success path must keep v0.18 Terminal Experience INCOMPLETE'
}

# Success path must never unlock Release-ready / COMPLETE / serialized PASS.
if ($closureText -match 'release_ready\s*=\s*\$true') {
    throw 'closure validator must not set release_ready = $true'
}
if ($closureText -match 'Implemented / Release-ready') {
    throw 'closure validator must not emit Implemented / Release-ready'
}
if ($closureText -cmatch 'Terminal Experience:\s*COMPLETE|v0_18_terminal_experience.*=.*COMPLETE|(?<![A-Za-z_])COMPLETE(?![A-Za-z_])') {
    # COMPLETE is only allowed inside rejection/forbidden checks.
    $lines = $closureText -split "`r?`n"
    $bad = @($lines | Where-Object {
            $_ -cmatch '(?<![A-Za-z_])COMPLETE(?![A-Za-z_])' -and
            $_ -notmatch 'forbidden|reject|Assert-|throw|must not|never|INCOMPLETE|-cmatch|-match'
        })
    if ($bad.Count -gt 0) {
        throw "closure validator appears to emit COMPLETE on a success path: $($bad[0])"
    }
}

# Plan forbids running the unique serialized workspace command.
$serializedCmd = 'cargo test -q -j 1'
foreach ($pair in @(
        @{ Name = 'focused'; Text = $focusedText }
        @{ Name = 'artifact'; Text = $artifactText }
        @{ Name = 'closure'; Text = $closureText }
    )) {
    if ($pair.Text.Contains($serializedCmd) -and $pair.Text -notmatch 'must not|Do not|forbidden|reject|NOT RUN|never') {
        throw "$($pair.Name) validator must not require cargo test -q -j 1 PASS"
    }
}
if ($closureText -match "status\s*-eq\s*'PASS'.*serialized|serialized.*status\s*-eq\s*'PASS'") {
    throw 'closure validator must not require serialized evidence PASS'
}
if ($closureText -match 'SerializedEvidence') {
    throw 'closure validator must not accept SerializedEvidence in this plan'
}

Write-Host 'M4 harness contract PASS'
