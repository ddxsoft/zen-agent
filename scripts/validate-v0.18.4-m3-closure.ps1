# Mechanical M3 closure truth validator. PASS or BLOCKED only; no Conditional branch.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [Parameter(Mandatory)][string]$SecurityEvidence,
    [Parameter(Mandatory)][string]$PerformanceEvidence,
    [Parameter(Mandatory)][string]$WindowsEvidence,
    [Parameter(Mandatory)][string]$LinuxEvidence,
    [string]$OutputPath = 'target/v0.18.4-m3/closure-decision.json'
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

function Write-Decision([string]$Status, [string]$M4Entry, [string]$Reason, [hashtable]$Extra) {
    $resolved = Resolve-InWorkspace $OutputPath
    $parent = Split-Path -Parent $resolved
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $payload = [ordered]@{
        schema_version = 1
        milestone = 'v0.18.4-m3-closure'
        candidate_sha = $CandidateSha
        status = $Status
        m4_entry = $M4Entry
        m4_serialized_gate = 'NOT RUN'
        release_ready = $false
        reason = $Reason
        completed_utc = [DateTime]::UtcNow.ToString('o')
    }
    foreach ($key in $Extra.Keys) {
        $payload[$key] = $Extra[$key]
    }
    $payload | ConvertTo-Json -Depth 10 | Set-Content -LiteralPath $resolved -Encoding utf8
    $resolved
}

function Assert-NoForbiddenLabels([string]$Text, [string]$Surface) {
    foreach ($token in @('NOT OBSERVED', 'NOT_OBSERVED', 'Conditional', 'CONDITIONAL')) {
        if ($Text -match [regex]::Escape($token)) {
            throw "${Surface} contains forbidden classification token: $token"
        }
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

try {
    $security = Read-Json $SecurityEvidence
    $performance = Read-Json $PerformanceEvidence
    $windows = Read-Json $WindowsEvidence
    $linux = Read-Json $LinuxEvidence

    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath (Resolve-InWorkspace $SecurityEvidence))) 'security'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath (Resolve-InWorkspace $PerformanceEvidence))) 'performance'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath (Resolve-InWorkspace $WindowsEvidence))) 'windows'
    Assert-NoForbiddenLabels ((Get-Content -Raw -LiteralPath (Resolve-InWorkspace $LinuxEvidence))) 'linux'

    if ([string]$security.status -cne 'PASS') { throw 'security status must be PASS' }
    if ([string]$performance.status -cne 'PASS') { throw 'performance status must be PASS' }
    if ([string]$windows.status -cne 'PASS') { throw 'windows status must be PASS' }
    if ([string]$linux.status -cne 'PASS') { throw 'linux status must be PASS' }

    $shas = @(
        @($security.candidate_sha, $performance.candidate_sha, $windows.candidate_sha, $linux.candidate_sha) |
            ForEach-Object { [string]$_ } |
            Sort-Object -Unique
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
    if ($null -ne $security.secret_sentinel_failures -and [int]$security.secret_sentinel_failures -ne 0) {
        throw 'security secret_sentinel_failures must be 0'
    }
    if ($null -ne $security.dependency_failures -and [int]$security.dependency_failures -ne 0) {
        throw 'security dependency_failures must be 0'
    }

    if (-not [bool]$performance.baseline_comparable) {
        throw 'performance baseline_comparable must be true'
    }
    foreach ($metric in @($performance.metrics)) {
        if ([string]$metric.result -cne 'PASS') {
            throw "performance regression/failure: $($metric.scenario)"
        }
        if ($null -ne $metric.regression_basis_points -and [int64]$metric.regression_basis_points -gt 2000) {
            throw "performance regression exceeds 2000 basis points: $($metric.scenario)"
        }
    }

    Assert-PlatformMatrix $windows 'windows'
    Assert-PlatformMatrix $linux 'linux'

    $path = Write-Decision 'PASS' 'ALLOWED' 'security+performance+windows+linux PASS on one candidate' (@{
            security = 'PASS'
            performance = 'PASS'
            windows_conpty = 'PASS'
            linux_pty = 'PASS'
            same_candidate_sha = $true
            legacy_fallback_reintroduced = $false
            platform_inference = $false
        })
    Write-Host 'M3 closure PASS'
    Write-Host "Wrote $path"
}
catch {
    $path = Write-Decision 'BLOCKED' 'FORBIDDEN' $_.Exception.Message (@{
            security = $null
            performance = $null
            windows_conpty = $null
            linux_pty = $null
            same_candidate_sha = $false
            legacy_fallback_reintroduced = $null
            platform_inference = $null
        })
    Write-Host "M3 closure BLOCKED: $($_.Exception.Message)"
    Write-Host "Wrote $path"
    throw
}
