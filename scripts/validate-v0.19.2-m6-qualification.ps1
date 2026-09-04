param(
    [Parameter(Mandatory)][ValidateSet('SourceCandidate','EvidenceCommit','DecisionCommit')][string]$Mode,
    [Parameter(Mandatory)][string]$RepositoryRoot,
    [Parameter(Mandatory)][string]$ManifestPath,
    [Parameter(Mandatory)][string]$EvidenceRoot
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
function Stop-V0192M6Validation([string]$Reason) { Write-Output 'BLOCKED'; [Console]::Error.WriteLine("v0192-m6.validation:$Reason"); exit 1 }
function Test-UnsafeValue($Value) {
    if ($null -eq $Value) { return $false }
    if ($Value -is [Collections.IDictionary]) { return @($Value.Values | Where-Object { Test-UnsafeValue $_ }).Count -gt 0 }
    if ($Value -is [Collections.IEnumerable] -and $Value -isnot [string]) { return @($Value | Where-Object { Test-UnsafeValue $_ }).Count -gt 0 }
    return ([string]$Value -match '(?i)(api[_-]?key|authorization|bearer\s|secret|password)')
}
try {
    $repo = [IO.Path]::GetFullPath($RepositoryRoot)
    if (-not (Test-Path -LiteralPath $ManifestPath -PathType Leaf)) { Stop-V0192M6Validation 'manifest_missing' }
    $manifest = Get-Content -Raw -LiteralPath $ManifestPath | ConvertFrom-Json -AsHashtable
    if ($manifest.schema_revision -ne 'v0.19.2-m6-candidate-manifest-v1' -or $manifest.status -ne 'PASS') { Stop-V0192M6Validation 'manifest_schema_or_status' }
    if ([string]$manifest.candidate_source_sha -notmatch '^[0-9a-f]{40}$') { Stop-V0192M6Validation 'candidate_sha' }
    if (Test-UnsafeValue $manifest) { Stop-V0192M6Validation 'unsafe_value' }
    foreach ($entry in $manifest.m5_bound_path_blobs.GetEnumerator()) {
        $current = (& git -C $repo hash-object -- $entry.Key).Trim()
        if ($LASTEXITCODE -ne 0 -or $current -cne $entry.Value) { Stop-V0192M6Validation "m5_continuity:$($entry.Key)" }
    }
    if ($Mode -eq 'SourceCandidate') {
        if (-not (Test-Path -LiteralPath $EvidenceRoot -PathType Container)) { Stop-V0192M6Validation 'evidence_root_missing' }
        Write-Output 'PASS'; exit 0
    }
    Stop-V0192M6Validation 'mode_not_ready'
} catch { Stop-V0192M6Validation $_.Exception.Message }
