param()

$validatorPath = Join-Path $PSScriptRoot 'validate-v0.19.2-m6-qualification.ps1'
if (-not (Test-Path -LiteralPath $validatorPath -PathType Leaf)) { throw 'v0192-m6.provider_continuity.validator_missing' }
$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$root = Join-Path $repoRoot ('target/v0.19.2-m6/provider-continuity-' + [guid]::NewGuid().ToString('N'))
[IO.Directory]::CreateDirectory($root) | Out-Null
try {
  $path = 'crates/zen-agent-domain/src/semantic_fold.rs'
  $manifest = [ordered]@{ schema_revision='v0.19.2-m6-candidate-manifest-v1';status='PASS';candidate_source_sha=('a'*40);m5_bound_path_blobs=[ordered]@{ $path=('0'*40) } }
  $manifestPath=Join-Path $root 'candidate-manifest.v1.json'
  [IO.File]::WriteAllText($manifestPath, (($manifest|ConvertTo-Json -Compress)+"`n"), [Text.UTF8Encoding]::new($false))
  $result=@(& pwsh -NoProfile -File $validatorPath -Mode SourceCandidate -RepositoryRoot $repoRoot -ManifestPath $manifestPath -EvidenceRoot $root 2>&1)
  if ($LASTEXITCODE -eq 0 -or @($result|Where-Object {$_ -eq 'BLOCKED'}).Count -ne 1) { throw 'v0192-m6.provider_continuity.drift_not_blocked' }
  Write-Output 'v0.19.2 M6 provider continuity contract status=PASS'
} finally { Remove-Item -LiteralPath $root -Recurse -Force -ErrorAction SilentlyContinue }
