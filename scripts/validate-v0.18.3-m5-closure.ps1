# M5 closure truth-table validator. Derives classification mechanically; never invents Linux observations.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$CandidateSha,
    [string]$FocusedEvidencePath = 'target/v0.18.3-m5/focused-gates.json',
    [string]$WindowsEvidencePath = 'target/v0.18.3-m5/windows-platform.json',
    [string]$LinuxEvidencePath = 'target/v0.18.3-m5/linux-platform.json',
    [string]$RollbackEvidencePath,
    [string]$OutputPath = 'target/v0.18.3-m5/closure-decision.json',
    [string]$ExpectedClassification,
    [ValidateSet('true', 'false')][string]$ExpectedV0184Entry,
    [string]$ReleaseClosurePath,
    [string]$FrozenCandidateSha,
    [string]$SimulateNonDocumentChange,
    [switch]$RecordLinuxNotObserved,
    [switch]$ValidateDocuments,
    [string[]]$DocumentPaths
)

$ErrorActionPreference = 'Stop'
$workspaceRoot = [System.IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))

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

function Write-Json([string]$Path, [object]$Object) {
    $resolved = Resolve-InWorkspace $Path
    $parent = Split-Path -Parent $resolved
    if (-not (Test-Path -LiteralPath $parent)) {
        New-Item -ItemType Directory -Path $parent -Force | Out-Null
    }
    $Object | ConvertTo-Json -Depth 12 | Set-Content -LiteralPath $resolved -Encoding utf8
    $resolved
}

# --- RecordLinuxNotObserved branch (Task 2) ---
if ($RecordLinuxNotObserved) {
    $linuxPath = Resolve-InWorkspace $LinuxEvidencePath
    if (Test-Path -LiteralPath $linuxPath) {
        throw "linux evidence already exists; refusing to overwrite: $linuxPath"
    }
    $payload = [ordered]@{
        schema_version = 1
        platform = 'linux'
        candidate_sha = $CandidateSha
        status = 'NOT_OBSERVED'
        commands_executed = 0
        reason = 'no Linux runner attached during M5 execution'
        inferred_from_windows = $false
        owner = 'v0.18.3 Linux PTY qualification before v0.18.4 entry'
    }
    $written = Write-Json $LinuxEvidencePath $payload
    Write-Host "Wrote Linux NOT_OBSERVED evidence: $written"
    return
}

if ($SimulateNonDocumentChange) {
    throw "non-document change after freeze: $SimulateNonDocumentChange (post-candidate descendant must stay under docs/)"
}

function Assert-FocusedIntegrity($Focused) {
    if ($Focused.candidate_sha -ne $CandidateSha) {
        throw "focused candidate SHA mismatch: $($Focused.candidate_sha) vs $CandidateSha"
    }
    foreach ($cmd in @($Focused.commands) + @($Focused.packages)) {
        if ($null -eq $cmd) { continue }
        if ([int]$cmd.discovered_tests -le 0) {
            throw "zero discovery in focused evidence: $($cmd.command)"
        }
        if ([int]$cmd.exit_code -ne 0) {
            throw "nonzero command exit in focused evidence (exit_code=$($cmd.exit_code)): $($cmd.command)"
        }
    }
    foreach ($scan in @($Focused.scans)) {
        if ($null -eq $scan) { continue }
        if (-not [bool]$scan.passed) {
            $name = [string]$scan.name
            if ($name -match 'security|sentinel') {
                throw "security scan failed: $name ($($scan.detail))"
            }
            throw "scan failed: $name ($($scan.detail))"
        }
    }
    if ($Focused.status -eq 'PASS') {
        if ($Focused.m4_core.status -ne 'PASS') {
            throw "focused PASS requires m4_core PASS"
        }
        if ($Focused.policy -ne 'Next' -and $Focused.artifact_version -ne '0.18.3') {
            # keep soft; artifact checked separately
        }
        if ($Focused.artifact_version -ne '0.18.3') {
            throw "artifact_version must be 0.18.3"
        }
    }
}

function Assert-WindowsIntegrity($Windows) {
    if ($Windows.platform -ne 'windows') {
        throw "windows evidence platform must be 'windows'"
    }
    if ($Windows.candidate_sha -ne $CandidateSha) {
        throw "windows SHA mismatch: $($Windows.candidate_sha) vs candidate $CandidateSha"
    }
}

function Assert-LinuxIntegrity($Linux) {
    if ($Linux.platform -ne 'linux') {
        throw "linux evidence platform must be 'linux'"
    }
    if ($Linux.candidate_sha -ne $CandidateSha) {
        throw "linux SHA mismatch: $($Linux.candidate_sha) vs candidate $CandidateSha"
    }
    if ([bool]$Linux.inferred_from_windows) {
        throw 'Linux inferred_from_windows: true is prohibited'
    }

    $status = [string]$Linux.status
    $commandsExecuted = 0
    if ($null -ne $Linux.commands_executed) {
        $commandsExecuted = [int]$Linux.commands_executed
    }
    elseif ($null -ne $Linux.scenarios) {
        $commandsExecuted = @($Linux.scenarios).Count
    }

    if ($status -eq 'NOT_OBSERVED') {
        if ($commandsExecuted -ne 0) {
            throw 'NOT_OBSERVED linux evidence must have commands_executed 0'
        }
        return
    }

    if ($commandsExecuted -le 0 -and $status -eq 'PASS') {
        throw 'linux_claim_without_linux_os: PASS/observed status with commands_executed 0'
    }
    if ($Linux.PSObject.Properties.Name -contains 'os_name') {
        $os = [string]$Linux.os_name
        if ($os -and $os -ne 'Linux' -and $status -ne 'NOT_OBSERVED') {
            throw "linux_claim_without_linux_os: observed linux status requires Linux OS, got $os"
        }
    }

    if ($status -eq 'NON_CORE_FAIL') {
        $failed = @($Linux.scenarios | Where-Object { [int]$_.exit_code -ne 0 })
        foreach ($f in $failed) {
            if ([bool]$f.core_behavior) {
                throw "linux_core_failure_classified_non_core: scenario $($f.id) has core_behavior true under NON_CORE_FAIL"
            }
        }
    }

    if ($status -in @('PASS', 'NON_CORE_FAIL', 'CORE_FAIL') -and $commandsExecuted -eq 0) {
        throw 'observed linux status cannot claim commands_executed 0'
    }
}

function Get-CorePass($Focused, $Windows) {
    $focusedPass = ($Focused.status -eq 'PASS') -and ($Focused.m4_core.status -eq 'PASS')
    $windowsPass = ($Windows.status -eq 'PASS')
    [pscustomobject]@{
        CorePass = [bool]$focusedPass
        WindowsPass = [bool]$windowsPass
        CoreOrWindowsFail = (-not $focusedPass) -or (-not $windowsPass)
    }
}

function Derive-Classification($Focused, $Windows, $Linux, $Rollback) {
    $gates = Get-CorePass $Focused $Windows
    $linuxStatus = [string]$Linux.status

    if ($gates.CoreOrWindowsFail) {
        if ($null -eq $Rollback) {
            throw 'rollback required but missing: core/Windows FAIL needs Level 2 rollback evidence'
        }
        $level2 = $false
        if ($null -ne $Rollback.level2_complete) { $level2 = [bool]$Rollback.level2_complete }
        $finalKnown = $false
        if ($null -ne $Rollback.final_default_known) { $finalKnown = [bool]$Rollback.final_default_known }
        $restoreFail = $Rollback.restore_failure
        $statusOk = ([string]$Rollback.status -eq 'PASS') -and $level2 -and $finalKnown -and ($null -eq $restoreFail)

        if (-not $statusOk) {
            return [ordered]@{
                classification = 'Blocked — rollback incomplete'
                v0_18_4_entry = $false
                production_default = 'unknown'
                allow_release_closure = $false
                reason = 'Level 2 restore missing/fails or final default unknown'
            }
        }
        return [ordered]@{
            classification = 'Implemented / Default-not-switched / Conditional'
            v0_18_4_entry = $false
            production_default = 'Legacy'
            allow_release_closure = $true
            reason = 'core/Windows FAIL recovered via Level 2'
        }
    }

    # Core + Windows PASS path
    switch ($linuxStatus) {
        'PASS' {
            return [ordered]@{
                classification = 'Implemented / Default-switched'
                v0_18_4_entry = $true
                production_default = 'Chat-first'
                allow_release_closure = $true
                reason = 'core PASS + Windows PASS + Linux PASS'
            }
        }
        'NOT_OBSERVED' {
            return [ordered]@{
                classification = 'Implemented / Default-switched / Conditional'
                v0_18_4_entry = $false
                production_default = 'Chat-first'
                allow_release_closure = $true
                reason = 'core PASS + Windows PASS + Linux NOT_OBSERVED'
            }
        }
        'NON_CORE_FAIL' {
            return [ordered]@{
                classification = 'Implemented / Default-switched / Conditional'
                v0_18_4_entry = $false
                production_default = 'Chat-first'
                allow_release_closure = $true
                reason = 'core PASS + Windows PASS + Linux NON_CORE_FAIL'
            }
        }
        'CORE_FAIL' {
            if ($null -eq $Rollback) {
                throw 'rollback required but missing: Linux CORE_FAIL needs Level 2 rollback evidence'
            }
            $level2 = [bool]$Rollback.level2_complete
            $finalKnown = [bool]$Rollback.final_default_known
            if (([string]$Rollback.status -ne 'PASS') -or (-not $level2) -or (-not $finalKnown) -or ($null -ne $Rollback.restore_failure)) {
                return [ordered]@{
                    classification = 'Blocked — rollback incomplete'
                    v0_18_4_entry = $false
                    production_default = 'unknown'
                    allow_release_closure = $false
                    reason = 'Linux CORE_FAIL and Level 2 incomplete'
                }
            }
            return [ordered]@{
                classification = 'Implemented / Default-not-switched / Conditional'
                v0_18_4_entry = $false
                production_default = 'Legacy'
                allow_release_closure = $true
                reason = 'Linux CORE_FAIL recovered via Level 2'
            }
        }
        default {
            throw "unsupported linux status: $linuxStatus"
        }
    }
}

$focused = Read-Json $FocusedEvidencePath
$windows = Read-Json $WindowsEvidencePath
$linux = Read-Json $LinuxEvidencePath
$rollback = $null
if ($RollbackEvidencePath) {
    $rollback = Read-Json $RollbackEvidencePath
}

Assert-FocusedIntegrity $focused
Assert-WindowsIntegrity $windows
Assert-LinuxIntegrity $linux

if ($FrozenCandidateSha) {
    if ($FrozenCandidateSha -ne $CandidateSha) {
        throw "frozen candidate SHA mismatch"
    }
    $changed = @(& git -C $workspaceRoot diff --name-only "$FrozenCandidateSha..HEAD")
    $invalid = @($changed | Where-Object { $_ -and ($_ -notlike 'docs/*') })
    if ($invalid.Count -ne 0) {
        throw "non-document change after freeze: $($invalid -join ', ')"
    }
}

$decision = Derive-Classification $focused $windows $linux $rollback

if ($ReleaseClosurePath) {
    $wantsClosure = $false
    if ($null -ne $rollback -and $null -ne $rollback.allow_release_closure) {
        $wantsClosure = [bool]$rollback.allow_release_closure
    }
    elseif (Test-Path -LiteralPath (Join-Path $workspaceRoot $ReleaseClosurePath)) {
        $wantsClosure = $true
    }
    else {
        # Explicit path argument means caller is attempting to create/validate a release closure.
        $wantsClosure = $true
    }
    if ($wantsClosure -and -not [bool]$decision.allow_release_closure) {
        throw "Blocked — rollback incomplete; release closure is prohibited"
    }
    if (($decision.classification -match 'Blocked') -and $wantsClosure) {
        throw "rollback failure with release closure: Blocked status cannot create release closure"
    }
}

$expectedEntry = $null
if ($PSBoundParameters.ContainsKey('ExpectedV0184Entry') -and $ExpectedV0184Entry) {
    $expectedEntry = ($ExpectedV0184Entry -eq 'true')
}

if ($ExpectedClassification) {
    if ($decision.classification -ne $ExpectedClassification) {
        if (($null -ne $expectedEntry) -and $expectedEntry -and -not [bool]$decision.v0_18_4_entry) {
            throw "conditional marked v0.18.4 eligible but derived entry is FORBIDDEN (classification=$($decision.classification))"
        }
        throw "classification mismatch: expected '$ExpectedClassification', derived '$($decision.classification)'"
    }
}

if ($null -ne $expectedEntry) {
    if ($expectedEntry -ne [bool]$decision.v0_18_4_entry) {
        if ($expectedEntry -and ($decision.classification -match 'Conditional')) {
            throw "conditional marked v0.18.4 eligible but Conditional classification forbids entry"
        }
        throw "v0.18.4 entry mismatch: expected $expectedEntry, derived $($decision.v0_18_4_entry)"
    }
}

if ($ValidateDocuments) {
    if (-not $DocumentPaths -or $DocumentPaths.Count -eq 0) {
        throw 'ValidateDocuments requires -DocumentPaths'
    }
    foreach ($doc in $DocumentPaths) {
        $resolved = Resolve-InWorkspace $doc
        if (-not (Test-Path -LiteralPath $resolved)) {
            throw "required document missing: $doc"
        }
        $text = Get-Content -Raw -LiteralPath $resolved
        if ($text -notmatch [regex]::Escape($decision.classification) -and $doc -match 'release-closure|m5-implementation-evidence') {
            throw "document status does not match closure-decision: $doc"
        }
    }
}

$output = [ordered]@{
    schema_version = 1
    candidate_sha = $CandidateSha
    focused_status = $focused.status
    windows_status = $windows.status
    linux_status = $linux.status
    classification = $decision.classification
    v0_18_4_entry = [bool]$decision.v0_18_4_entry
    production_default = $decision.production_default
    allow_release_closure = [bool]$decision.allow_release_closure
    reason = $decision.reason
    artifact_version = '0.18.3'
    policy = 'Next'
    completed_utc = [DateTime]::UtcNow.ToString('o')
}

$written = Write-Json $OutputPath $output
Write-Host "M5 closure decision: $($decision.classification) (v0.18.4 entry=$($decision.v0_18_4_entry))"
Write-Host "Wrote $written"
