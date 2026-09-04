param()

$evidenceWriter = Join-Path $PSScriptRoot 'write-v0.19.2-m6-evidence.ps1'
$decisionWriter = Join-Path $PSScriptRoot 'write-v0.19.2-m6-release-decision.ps1'
if (-not (Test-Path $evidenceWriter) -or -not (Test-Path $decisionWriter)) { throw 'v0192-m6.generator.writer_missing' }
$root=Join-Path (Split-Path $PSScriptRoot -Parent) ('target/v0.19.2-m6/generator-negative-'+[guid]::NewGuid().ToString('N'));[IO.Directory]::CreateDirectory($root)|Out-Null
try {[IO.File]::WriteAllText((Join-Path $root 'gate-results.v1.json'),'{"status":"BLOCKED","results":[]}',[Text.UTF8Encoding]::new($false));$repo=Split-Path $PSScriptRoot -Parent;$o=@(& pwsh -NoProfile -File $decisionWriter -EvidenceCommitSha ('a'*40) -EvidenceRoot $root -RepositoryRoot $repo 2>&1);if($LASTEXITCODE -eq 0 -or @($o|Where-Object {$_ -eq 'BLOCKED'}).Count -ne 1){throw 'v0192-m6.generator.blocked_projection'};Write-Output 'v0.19.2 M6 generator contract status=PASS'}finally{Remove-Item $root -Recurse -Force -ErrorAction SilentlyContinue}
