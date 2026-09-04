param([Parameter(Mandatory)][string]$CandidateManifestPath,[Parameter(Mandatory)][string]$RunRoot,[Parameter(Mandatory)][string]$RepositoryRoot)
Set-StrictMode -Version Latest; $ErrorActionPreference='Stop'
. (Join-Path $PSScriptRoot 'v0192-m6-qualification-common.ps1')
function Block([string]$r){Write-Output 'BLOCKED';[Console]::Error.WriteLine("v0192-m6.evidence:$r");exit 1}
try {
  $repo=[IO.Path]::GetFullPath($RepositoryRoot);$manifest=Get-Content -Raw -LiteralPath $CandidateManifestPath|ConvertFrom-Json -AsHashtable
  $gates=Get-Content -Raw -LiteralPath (Join-Path $RunRoot 'gate-results.v1.json')|ConvertFrom-Json -AsHashtable
  if($manifest.status -ne 'PASS' -or $gates.status -ne 'PASS' -or @($gates.results|Where-Object {$_.final_outcome -ne 'PASS'}).Count){Block 'incomplete_gates'}
  if($manifest.candidate_source_sha -cne ((& git -C $repo rev-parse HEAD).Trim())){Block 'source_sha_mismatch'}
  $id=[string]$manifest.run_id;if($id -notmatch '^[a-z0-9][a-z0-9-]{0,63}$'){Block 'run_id'}
  $dest=[IO.Path]::GetFullPath((Join-Path $repo "docs/plans/v0.19.2/evidence/manifests/$id"));$prefix=[IO.Path]::GetFullPath((Join-Path $repo 'docs/plans/v0.19.2/evidence/manifests')).TrimEnd('\')+'\';if(-not $dest.StartsWith($prefix,[StringComparison]::OrdinalIgnoreCase)){Block 'forbidden_output_path'};[IO.Directory]::CreateDirectory($dest)|Out-Null
  foreach($pair in @(@('candidate-manifest.v1.json',$manifest),@('gate-results.v1.json',$gates))){$path=Join-Path $dest $pair[0];if(Test-Path -LiteralPath $path){Block 'overwrite'};Write-V0192M6CanonicalJson -InputObject $pair[1] -LiteralPath $path}
  $checksums=Join-Path $dest 'artifact-checksums.v1.txt';if(Test-Path $checksums){Block 'overwrite'};[IO.File]::WriteAllText($checksums,"# no artifacts generated`n",[Text.UTF8Encoding]::new($false));Write-Output 'PASS'
} catch {Block $_.Exception.Message}
