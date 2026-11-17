param([Parameter(Mandatory=$true)][string]$Prefix, [switch]$Exact)
$root = 'docs/plans/v0.24.0/evidence/m0/logs'
$pattern = if ($Exact) { $Prefix + '.json' } else { $Prefix + '*.json' }
foreach ($recordFile in Get-ChildItem -LiteralPath $root -Filter $pattern) {
    $record = Get-Content -LiteralPath $recordFile.FullName -Encoding UTF8 -Raw | ConvertFrom-Json
    if ($record.executable -ne 'cargo' -or $record.arguments[0] -ne 'test') { continue }
    $targets = @()
    $raw = Get-Content -LiteralPath (Join-Path $root ($record.id + '.log')) -Encoding Unicode -Raw
    # Windows PowerShell wraps native stderr, including long test target names.
    $runs = [regex]::Matches($raw, 'Running tests[\\/](?<target>[\w\s]+?)\.rs')
    for ($index=0; $index -lt $runs.Count; $index++) {
        $run = $runs[$index]
        $end = if ($index+1 -lt $runs.Count) { $runs[$index+1].Index } else { $raw.Length }
        $current = [ordered]@{ batch=$record.id; target=($run.Groups['target'].Value -replace '\s',''); passed=$null; failed=$null; ignored=$null; filtered=$null; seconds=$null; failures=@() }
        foreach ($line in ($raw.Substring($run.Index,$end-$run.Index) -split '\r?\n')) {
          if ($line -match '^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored; \d+ measured; (\d+) filtered out; finished in ([\d.]+)s') {
            # The last summary before the next Cargo target is the top-level one;
            # staging-recovery intentionally runs an ignored helper subprocess.
            $current.passed=[int]$Matches[1]; $current.failed=[int]$Matches[2]
            $current.ignored=[int]$Matches[3]; $current.filtered=[int]$Matches[4]; $current.seconds=[double]$Matches[5]
          }
          if ($line -match '^test ([\w:]+) \.\.\. FAILED$') { $current.failures += $Matches[1] }
        }
        $targets += [pscustomobject]$current
    }
    [pscustomobject]@{ id=$record.id; exit_code=$record.exit_code; targets=$targets } | ConvertTo-Json -Depth 6
}
