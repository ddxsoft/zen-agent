param(
    [Parameter(Mandatory)][ValidatePattern('^[a-z0-9][a-z0-9-]{0,63}$')][string]$RunId,
    [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{40}$')][string]$ExpectedSourceSha,
    [string]$OutputRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$inventoryPath = Join-Path $PSScriptRoot 'fixtures/v0192-m6-qualification-inputs.json'
$commonPath = Join-Path $PSScriptRoot 'v0192-m6-qualification-common.ps1'

function Stop-V0192M6Freeze([string]$Reason) {
    Write-Output 'BLOCKED'
    [Console]::Error.WriteLine("v0192-m6.candidate_freeze:$Reason")
    exit 1
}
function Invoke-V0192M6Git([string[]]$Arguments) {
    $output = @(& git -C $repoRoot @Arguments 2>&1)
    if ($LASTEXITCODE -ne 0) { throw "git_failed:$($Arguments -join ' '):$($output -join ' ')" }
    return ($output -join "`n").Trim()
}
function Get-V0192M6GitBlob([string]$Revision, [string]$Path) {
    return Invoke-V0192M6Git @('rev-parse', "$Revision`:$Path")
}
function Get-V0192M6CurrentBlob([string]$Path) {
    return Invoke-V0192M6Git @('hash-object', '--', $Path)
}

try {
    if (-not (Test-Path -LiteralPath $commonPath -PathType Leaf) -or -not (Test-Path -LiteralPath $inventoryPath -PathType Leaf)) {
        Stop-V0192M6Freeze 'qualification_contract_missing'
    }
    . $commonPath
    $inventory = Get-Content -Raw -LiteralPath $inventoryPath | ConvertFrom-Json -AsHashtable
    $null = Test-V0192M6QualificationInventory -Inventory $inventory

    $defaultOutput = Join-Path $repoRoot "target/v0.19.2-m6/$RunId"
    $resolvedOutput = [IO.Path]::GetFullPath($(if ([string]::IsNullOrWhiteSpace($OutputRoot)) { $defaultOutput } else { $OutputRoot }))
    $allowedRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target/v0.19.2-m6')).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $resolvedOutput.StartsWith($allowedRoot, [StringComparison]::OrdinalIgnoreCase)) { Stop-V0192M6Freeze 'output_root_outside_target' }
    if ((Split-Path -Leaf $resolvedOutput) -cne $RunId) { Stop-V0192M6Freeze 'run_id_output_mismatch' }

    if ((Invoke-V0192M6Git @('branch', '--show-current')) -cne 'master') { Stop-V0192M6Freeze 'branch_not_master' }
    if (-not [string]::IsNullOrWhiteSpace((Invoke-V0192M6Git @('status', '--short')))) { Stop-V0192M6Freeze 'worktree_not_clean' }
    $head = Invoke-V0192M6Git @('rev-parse', 'HEAD')
    if ($head -cne $ExpectedSourceSha) { Stop-V0192M6Freeze 'expected_source_sha_mismatch' }

    $workspaceToml = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'Cargo.toml')
    if ($workspaceToml -notmatch '(?m)^version\s*=\s*"0\.19\.2"\s*$') { Stop-V0192M6Freeze 'workspace_version_drift' }
    $metadata = Invoke-V0192M6Git @('status', '--porcelain=v1') # forces a Git-integrity read before Cargo invokes the lockfile.
    $packageMetadata = @(& cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).packages
    if ($LASTEXITCODE -ne 0 -or $packageMetadata.Count -ne 16 -or @($packageMetadata | Where-Object { $_.version -cne '0.19.2' }).Count -ne 0) {
        Stop-V0192M6Freeze 'package_metadata_version_drift'
    }
    $lockText = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'Cargo.lock')
    foreach ($package in $inventory.packages) {
        if ($lockText -notmatch ('(?ms)\[\[package\]\]\s*name\s*=\s*"' + [regex]::Escape($package) + '"\s*version\s*=\s*"0\.19\.2"')) {
            Stop-V0192M6Freeze "lockfile_version_drift:$package"
        }
    }

    $inputDigests = [ordered]@{}
    foreach ($path in $inventory.qualification_input_paths) {
        $fullPath = Join-Path $repoRoot $path
        if (-not (Test-Path -LiteralPath $fullPath -PathType Leaf)) { Stop-V0192M6Freeze "qualification_input_missing:$path" }
        Assert-V0192M6QualificationInputTextFile -LiteralPath $fullPath
        $inputDigests[$path] = Get-V0192M6Sha256 -LiteralPath $fullPath
    }
    $templateDigests = [ordered]@{}
    foreach ($path in $inventory.decision_template_paths) {
        $fullPath = Join-Path $repoRoot $path
        if (Test-Path -LiteralPath $fullPath -PathType Leaf) {
            Assert-V0192M6QualificationInputTextFile -LiteralPath $fullPath
            $templateDigests[$path] = Get-V0192M6Sha256 -LiteralPath $fullPath
        }
    }

    foreach ($path in $inventory.m5_bound_paths) {
        $sourceBlob = Get-V0192M6GitBlob -Revision $inventory.m5_source_sha -Path $path
        $currentBlob = Get-V0192M6CurrentBlob -Path $path
        if ($sourceBlob -cne $currentBlob) { Stop-V0192M6Freeze "m5_bound_path_drift:$path" }
    }
    foreach ($path in @(
        'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json',
        'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl'
    )) {
        $evidenceBlob = Get-V0192M6GitBlob -Revision $inventory.m5_evidence_commit_sha -Path $path
        $currentBlob = Get-V0192M6CurrentBlob -Path $path
        if ($evidenceBlob -cne $currentBlob) { Stop-V0192M6Freeze "m5_evidence_blob_drift:$path" }
    }
    $m5Summary = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json') | ConvertFrom-Json -AsHashtable
    if ($m5Summary.canary_source_sha -cne $inventory.m5_source_sha) { Stop-V0192M6Freeze 'm5_source_sha_mismatch' }

    [IO.Directory]::CreateDirectory($resolvedOutput) | Out-Null
    $manifestPath = Join-Path $resolvedOutput 'candidate-manifest.v1.json'
    $manifest = [ordered]@{
        schema_revision = 'v0.19.2-m6-candidate-manifest-v1'; status = 'PASS'; run_id = $RunId
        candidate_source_sha = $head; candidate_tree_id = Invoke-V0192M6Git @('rev-parse', 'HEAD^{tree}')
        branch = 'master'; clean_worktree = $true; workspace_version = '0.19.2'
        lockfile_sha256 = Get-V0192M6Sha256 -LiteralPath (Join-Path $repoRoot 'Cargo.lock')
        packages = @($packageMetadata | ForEach-Object { [ordered]@{ name = $_.name; version = $_.version } })
        artifact_names = @($inventory.artifact_names); excluded_test_helpers = @($inventory.excluded_test_helpers)
        scoring_revision = 'v0.19.2-m2-normalized-v2'; evidence_revision = 'v0.19.2-context-evidence-v2'
        estimator_revision = 'v0.19.2-m3-calibrated-v1'; semantic_policy_revision = 'v0.19.2-m5-policy-v7'
        runtime_defaults = [ordered]@{ recall = 'normalized'; calibration = 'calibrated'; semantic_fold = 'disabled'; final_guard = 'unconditional' }
        qualification_input_digests = $inputDigests; decision_template_digests = $templateDigests
        m5_source_sha = $inventory.m5_source_sha; m5_evidence_commit_sha = $inventory.m5_evidence_commit_sha
        m5_bound_path_blobs = [ordered]@{ }
        command_inventory = [ordered]@{ focused = $inventory.focused_commands; state = $inventory.state_commands; package = $inventory.package_commands; static = $inventory.static_commands; serialized = $inventory.serialized_command }
        target_triple = (& rustc -vV | Select-String '^host:' | ForEach-Object { $_.Line.Split(':', 2)[1].Trim() })
        build_profile = 'release'; rustc_version = (& rustc -V); cargo_version = (& cargo -V)
        os_description = [Runtime.InteropServices.RuntimeInformation]::OSDescription; processor_count = [Environment]::ProcessorCount
        created_at = [datetimeoffset]::UtcNow.ToString('o')
    }
    foreach ($path in $inventory.m5_bound_paths) { $manifest.m5_bound_path_blobs[$path] = Get-V0192M6CurrentBlob -Path $path }
    Write-V0192M6CanonicalJson -InputObject $manifest -LiteralPath $manifestPath
    Write-Output 'PASS'
} catch {
    Stop-V0192M6Freeze $_.Exception.Message
}
