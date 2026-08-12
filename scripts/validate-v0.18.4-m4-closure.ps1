# Mechanical M4 qualification-closure validator.
# Success is Qualification-closed only; serialized workspace gate stays NOT RUN; never Release-ready.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][string]$FocusedEvidence,
    [Parameter(Mandatory)][string]$SecurityEvidence,
    [Parameter(Mandatory)][string]$PerformanceEvidence,
    [Parameter(Mandatory)][string]$WindowsEvidence,
    [Parameter(Mandatory)][string]$LinuxEvidence,
    [Parameter(Mandatory)][string]$RollbackEvidence,
    [Parameter(Mandatory)][string]$ArtifactEvidence,
    [string]$OutputPath = 'target/v0.18.4-m4/closure-decision.json'
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

$requiredScenarioIds = @(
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

$allowedBinaryNames = @('zen-agent-service.exe', 'zen.exe', 'zen-agent-acp.exe', 'zen-agent-channeld.exe')
$falseReadyClass = -join @('Implemented', ' / ', 'Release-ready')

function Resolve-InWorkspace([string]$Path) {
    $resolved = [System.IO.Path]::GetFullPath($Path, $workspaceRoot)
    $prefix = $workspaceRoot.TrimEnd([System.IO.Path]::DirectorySeparatorChar) + [System.IO.Path]::DirectorySeparatorChar
    if (-not $resolved.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw "path must remain inside the workspace: $Path"
    }
    $resolved
}

function Read-Json([string]$Path) {
    $resolved = Resolve-InWorkspace $Path
    if (-not (Test-Path -LiteralPath $resolved)) {
        throw "evidence missing: $resolved"
    }
    Get-Content -Raw -LiteralPath $resolved | ConvertFrom-Json
}

function Write-Decision([string]$Status, [string]$Classification, [string]$Reason, [hashtable]$Extra) {
    $resolved = Resolve-InWorkspace $OutputPath
    $parent = Split-Path -Parent $resolved
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $payload = [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m4-closure'
        candidate_sha = $CandidateSha
        status = $Status
        classification = $Classification
        release_ready = $false
        v0_18_terminal_experience = 'INCOMPLETE'
        serialized_workspace_final_gate = 'NOT RUN'
        reason = $Reason
        completed_utc = [DateTime]::UtcNow.ToString('o')
    }
    foreach ($key in $Extra.Keys) {
        $payload[$key] = $Extra[$key]
    }
    $payload | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $resolved -Encoding utf8
    $resolved
}

function Assert-NoForbiddenLabels([string]$Text, [string]$Surface) {
    foreach ($token in @('NOT OBSERVED', 'NOT_OBSERVED', 'Conditional', 'CONDITIONAL')) {
        if ($Text -match [regex]::Escape($token)) {
            throw "${Surface} contains forbidden classification token: $token"
        }
    }
    if ($Text.Contains($falseReadyClass)) {
        throw "${Surface} contains forbidden release classification claim"
    }
    if ($Text -cmatch 'v0_18_terminal_experience["\s:=\]]+\s*COMPLETE' -or $Text -cmatch 'Terminal Experience:\s*COMPLETE') {
        throw "${Surface} contains forbidden COMPLETE claim"
    }
    if ($Text -match '"release_ready"\s*:\s*true' -or $Text -match 'release_ready\s*=\s*true') {
        throw "${Surface} claims release_ready true (forbidden in this plan)"
    }
    if ($Text -match 'serialized_workspace_final_gate["\s:=\]]+\s*"?PASS"?') {
        throw "${Surface} claims serialized workspace final gate PASS (forbidden)"
    }
}

function Assert-PlatformMatrix($Evidence, [string]$ExpectedPlatform) {
    if ([string]$Evidence.platform -cne $ExpectedPlatform) {
        throw "platform mismatch: expected $ExpectedPlatform got $($Evidence.platform)"
    }
    if ([string]$Evidence.status -cne 'PASS') {
        throw "$ExpectedPlatform status must be PASS"
    }
    if ([string]$Evidence.candidate_sha -cne $CandidateSha) {
        throw "$ExpectedPlatform candidate SHA mismatch"
    }
    if ([string]$Evidence.artifact_version -cne '0.18.4') {
        throw "$ExpectedPlatform artifact_version must be 0.18.4"
    }
    if ([string]$Evidence.serialized_workspace_final_gate -cne 'NOT RUN') {
        throw "$ExpectedPlatform falsely claimed serialized workspace final gate"
    }
    if ($ExpectedPlatform -eq 'linux') {
        if ([bool]$Evidence.inferred_from_windows) {
            throw 'Linux inferred_from_windows: true is prohibited'
        }
        if ([string]$Evidence.os_name -cne 'Linux') {
            throw "linux OS mismatch: $($Evidence.os_name)"
        }
        if ([string]$Evidence.pty_backend -notmatch 'native PTY') {
            throw 'linux pty_backend must record native PTY'
        }
    }
    else {
        if ([string]$Evidence.os_name -cne 'Windows_NT') {
            throw "windows OS mismatch: $($Evidence.os_name)"
        }
        if ([string]$Evidence.pty_backend -notmatch 'ConPTY') {
            throw 'windows pty_backend must record ConPTY'
        }
    }

    $scenarios = @($Evidence.scenarios)
    if ($scenarios.Count -eq 0) {
        throw "$ExpectedPlatform scenarios missing"
    }
    $ids = @($scenarios | ForEach-Object { [string]$_.id })
    $dupes = @($ids | Group-Object | Where-Object { $_.Count -gt 1 } | ForEach-Object { $_.Name })
    if ($dupes.Count -gt 0) {
        throw "$ExpectedPlatform duplicate scenario: $($dupes -join ',')"
    }
    foreach ($required in $requiredScenarioIds) {
        if ($ids -notcontains $required) {
            throw "$ExpectedPlatform missing scenario: $required"
        }
    }
    if ($ids.Count -ne $requiredScenarioIds.Count) {
        throw "$ExpectedPlatform scenario count mismatch: $($ids.Count)"
    }
    foreach ($row in $scenarios) {
        if ([int]$row.discovered_tests -le 0) {
            throw "$ExpectedPlatform zero discovery: $($row.id)"
        }
        if ([int]$row.exit_code -ne 0) {
            throw "$ExpectedPlatform nonzero exit: $($row.id)"
        }
        if (-not [bool]$row.sentinel_absent) {
            throw "$ExpectedPlatform sentinel_absent false: $($row.id)"
        }
        if (-not [bool]$row.terminal_restored) {
            throw "$ExpectedPlatform terminal_restored false: $($row.id)"
        }
    }
}

function Assert-Focused($Evidence) {
    if ([string]$Evidence.status -cne 'PASS') { throw 'focused status must be PASS' }
    if ([string]$Evidence.candidate_sha -cne $CandidateSha) { throw 'focused candidate SHA mismatch' }
    $rows = @($Evidence.packages)
    if ($rows.Count -ne 7) { throw "focused package count mismatch: $($rows.Count)" }
    $names = @($rows | ForEach-Object { [string]$_.package })
    foreach ($required in @(
            'zen-agent-client'
            'zen-agent-presentation'
            'zen-agent-tui-app'
            'zen-agent-cli'
            'zen-agent-tui'
            'zen-agent-service'
            'zen-agent-acp'
        )) {
        if ($names -notcontains $required) {
            throw "focused missing package: $required"
        }
    }
    foreach ($row in $rows) {
        if ([int]$row.discovered_tests -le 0) {
            throw "focused zero discovery: $($row.package)"
        }
        if ([int]$row.exit_code -ne 0) {
            throw "focused nonzero exit: $($row.package)"
        }
    }
}

function Assert-Artifact($Evidence) {
    if ([string]$Evidence.status -cne 'PASS') { throw 'artifact status must be PASS' }
    if ([string]$Evidence.candidate_sha -cne $CandidateSha) { throw 'artifact candidate SHA mismatch' }
    if ([string]$Evidence.artifact_version -cne '0.18.4') { throw 'artifact_version must be 0.18.4' }
    $forbidden = @($Evidence.forbidden_present)
    if ($forbidden.Count -ne 0) {
        throw "forbidden binaries present: $($forbidden -join ',')"
    }
    $allowed = @($Evidence.allowed)
    $names = @($allowed | ForEach-Object { [string]$_.name } | Sort-Object)
    if (($names -join ',') -ne (($allowedBinaryNames | Sort-Object) -join ',')) {
        throw "allowed binary set mismatch: $($names -join ',')"
    }
    foreach ($entry in $allowed) {
        if ([string]$entry.source_sha -cne $CandidateSha) {
            throw "artifact mixed source_sha: $($entry.name)"
        }
        if ([string]$entry.artifact_version -cne '0.18.4') {
            throw "artifact mixed artifact_version: $($entry.name)"
        }
        if ([string]::IsNullOrWhiteSpace([string]$entry.sha256)) {
            throw "artifact hash missing: $($entry.name)"
        }
    }
}

function Assert-Rollback($Evidence) {
    if ([string]$Evidence.status -cne 'PASS') { throw 'rollback status must be PASS' }
    if ([string]$Evidence.candidate_sha -cne $CandidateSha) { throw 'rollback candidate SHA mismatch' }
    if ([string]$Evidence.previous_sha -cne '703ab302f1950da3bcf839444f7c1d4356bef3a2') {
        throw 'rollback previous SHA mismatch'
    }
    if ([int]$Evidence.checks_total -ne 7) { throw 'rollback checks_total must be 7' }
    if ([int]$Evidence.candidate_binaries -ne 4) { throw 'rollback candidate_binaries must be 4' }
    if ([int]$Evidence.previous_binaries -ne 5) { throw 'rollback previous_binaries must be 5' }
    if ([int]$Evidence.migration_commands -ne 0) { throw 'rollback migration_commands must be 0' }
    if ([int]$Evidence.data_deletions -ne 0) { throw 'rollback data_deletions must be 0' }
}

try {
    $focusedPath = Resolve-InWorkspace $FocusedEvidence
    $securityPath = Resolve-InWorkspace $SecurityEvidence
    $performancePath = Resolve-InWorkspace $PerformanceEvidence
    $windowsPath = Resolve-InWorkspace $WindowsEvidence
    $linuxPath = Resolve-InWorkspace $LinuxEvidence
    $rollbackPath = Resolve-InWorkspace $RollbackEvidence
    $artifactPath = Resolve-InWorkspace $ArtifactEvidence

    $focused = Read-Json $FocusedEvidence
    $security = Read-Json $SecurityEvidence
    $performance = Read-Json $PerformanceEvidence
    $windows = Read-Json $WindowsEvidence
    $linux = Read-Json $LinuxEvidence
    $rollback = Read-Json $RollbackEvidence
    $artifact = Read-Json $ArtifactEvidence

    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $focusedPath)) 'focused'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $securityPath)) 'security'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $performancePath)) 'performance'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $windowsPath)) 'windows'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $linuxPath)) 'linux'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $rollbackPath)) 'rollback'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath $artifactPath)) 'artifact'

    Assert-Focused $focused
    if ([string]$security.status -cne 'PASS') { throw 'security status must be PASS' }
    if ([string]$performance.status -cne 'PASS') { throw 'performance status must be PASS' }
    Assert-PlatformMatrix $windows 'windows'
    Assert-PlatformMatrix $linux 'linux'
    Assert-Rollback $rollback
    Assert-Artifact $artifact

    $shas = @(
        @(
            $focused.candidate_sha
            $security.candidate_sha
            $performance.candidate_sha
            $windows.candidate_sha
            $linux.candidate_sha
            $rollback.candidate_sha
            $artifact.candidate_sha
        ) | ForEach-Object { [string]$_ } | Sort-Object -Unique
    )
    if ($shas.Count -ne 1) {
        throw "mixed candidate SHA across manifests: $($shas -join ',')"
    }
    if ([string]$shas[0] -cne $CandidateSha) {
        throw "manifest candidate SHA does not match requested candidate: $($shas[0])"
    }

    if ([int]$security.legacy_fallback_references -ne 0) {
        throw "legacy_fallback_references must be 0; observed=$($security.legacy_fallback_references)"
    }
    if (-not [bool]$performance.baseline_comparable) {
        throw 'performance baseline_comparable must be true'
    }
    foreach ($metric in @($performance.metrics)) {
        if ([string]$metric.result -cne 'PASS') {
            throw "performance regression/failure: $($metric.scenario)"
        }
    }

    $path = Write-Decision 'PASS' 'Implemented / Qualification-closed' 'focused+security+performance+platform+rollback+artifact PASS; serialized NOT RUN' (@{
            focused = 'PASS'
            security = 'PASS'
            performance = 'PASS'
            windows_conpty = 'PASS'
            linux_pty = 'PASS'
            matching_set_rollback = 'PASS'
            artifact_allowlist = 'PASS'
            same_candidate_sha = $true
            platform_inference = $false
        })
    Write-Host 'M4 closure PASS (Qualification-closed; release_ready=false; serialized NOT RUN)'
    Write-Host "Wrote $path"
}
catch {
    $path = Write-Decision 'BLOCKED' 'Blocked' $_.Exception.Message (@{
            focused = $null
            security = $null
            performance = $null
            windows_conpty = $null
            linux_pty = $null
            matching_set_rollback = $null
            artifact_allowlist = $null
            same_candidate_sha = $false
            platform_inference = $null
            failed_row = $_.Exception.Message
        })
    Write-Host "M4 closure BLOCKED: $($_.Exception.Message)"
    Write-Host "Wrote $path"
    throw
}
