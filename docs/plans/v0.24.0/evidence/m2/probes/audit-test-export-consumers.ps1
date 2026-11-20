param(
    [string]$RepoRoot = (Get-Location).Path,
    [Parameter(Mandatory = $true)][string]$OutputPath
)

$ErrorActionPreference = 'Stop'
$RepoRoot = (Resolve-Path -LiteralPath $RepoRoot).Path
$baselinePath = Join-Path $RepoRoot 'docs/plans/v0.24.0/evidence/m0/logs/t22-test-exports.json'
$baseline = Get-Content -Raw -Encoding UTF8 -LiteralPath $baselinePath | ConvertFrom-Json
$names = @($baseline.symbols.name | Sort-Object -Unique)
if ($names.Count -ne $baseline.symbols.Count) { throw 'Duplicate baseline candidate names' }
$encoding = New-Object System.Text.UTF8Encoding($false)
$patternsPath = [IO.Path]::GetTempFileName()
$references = @{}
Push-Location -LiteralPath $RepoRoot
try {
    [IO.File]::WriteAllLines($patternsPath, [string[]]$names, $encoding)
    $output = @(& rg --json -w -f $patternsPath crates bins scripts packaging `
        -g '*.rs' -g '*.ps1' -g '*.json' -g '*.toml' -g '*.txt')
    if ($LASTEXITCODE -notin @(0, 1)) { throw "rg failed: $LASTEXITCODE" }
    foreach ($line in $output) {
        $record = $line | ConvertFrom-Json
        if ($record.type -ne 'match') { continue }
        $path = $record.data.path.text.Replace('\', '/')
        foreach ($submatch in $record.data.submatches) {
            $name = $submatch.match.text
            if (-not $references.ContainsKey($name)) {
                $references[$name] = New-Object System.Collections.Generic.List[object]
            }
            $references[$name].Add([ordered]@{ path = $path; line = $record.data.line_number })
        }
    }
    $candidates = @(
        foreach ($name in $names) {
            $hits = @($references[$name] | Where-Object { $_ })
            $testPaths = @($hits | Where-Object { $_.path -match '/tests/' } |
                ForEach-Object { $_.path } | Sort-Object -Unique)
            $status = if ($hits.Count -eq 0) { 'absent' }
                elseif ($testPaths.Count -gt 0) { 'test_consumer_present_requires_owner_review' }
                else { 'source_or_cfg_consumer_review_required' }
            [ordered]@{ name = $name; status = $status; references = $hits; test_paths = $testPaths }
        }
    )
    $summary = [ordered]@{
        baseline_candidate_names = $names.Count
        absent = @($candidates | Where-Object { $_.status -eq 'absent' }).Count
        with_test_paths = @($candidates | Where-Object { $_.test_paths.Count -gt 0 }).Count
        source_or_cfg_review = @($candidates | Where-Object {
            $_.status -eq 'source_or_cfg_consumer_review_required'
        }).Count
    }
    $result = [ordered]@{
        baseline = 'docs/plans/v0.24.0/evidence/m0/logs/t22-test-exports.json'
        scope_roots = @('crates', 'bins', 'scripts', 'packaging')
        scope_extensions = @('rs', 'ps1', 'json', 'toml', 'txt')
        method = 'rg whole-word candidate names; declarations, comments and literals also count'
        rust_name_or_cfg_resolution = $false
        new_candidate_discovery = $false
        summary = $summary
        candidates = $candidates
    }
    $destination = if ([IO.Path]::IsPathRooted($OutputPath)) { $OutputPath }
        else { Join-Path $RepoRoot $OutputPath }
    [IO.File]::WriteAllText($destination, ($result | ConvertTo-Json -Depth 9) + "`n", $encoding)
    $summary | ConvertTo-Json
}
finally {
    Pop-Location
    Remove-Item -LiteralPath $patternsPath
}
