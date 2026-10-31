function Read-V0223TestLog([string[]]$Lines) {
    $tests = [Collections.Generic.List[object]]::new()
    $pending = $null
    $expected = @{ok=0;FAILED=0;ignored=0}
    $summaries = 0
    $ambiguous = $false
    foreach ($line in $Lines) {
        if ($line -match '^test (\S+) \.\.\. (.*)$') {
            if ($pending) { $ambiguous = $true }
            $pending = $Matches[1]
            $tail = $Matches[2]
            if ($tail -match '^(ok|FAILED|ignored)(?:[ ,].*)?$') {
                $tests.Add([ordered]@{name=$pending;status=$Matches[1]})
                $pending = $null
            }
        } elseif ($pending -and $line -match '^(ok|FAILED|ignored)(?:[ ,].*)?$') {
            $tests.Add([ordered]@{name=$pending;status=$Matches[1]})
            $pending = $null
        }
        if ($line -match '^test result: (?:ok|FAILED)\. (\d+) passed; (\d+) failed; (\d+) ignored;') {
            $expected.ok += [int]$Matches[1]
            $expected.FAILED += [int]$Matches[2]
            $expected.ignored += [int]$Matches[3]
            $summaries++
        }
    }
    $matchesSummary = @($expected.Keys | Where-Object { @($tests | Where-Object status -eq $_).Count -ne $expected[$_] }).Count -eq 0
    [pscustomobject]@{tests=$tests.ToArray();complete=(-not $pending -and -not $ambiguous -and $summaries -gt 0 -and $tests.Count -gt 0 -and $matchesSummary)}
}
