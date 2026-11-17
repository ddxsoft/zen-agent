param([string]$Suffix = '',[switch]$PrepareOnly)
$ErrorActionPreference = 'Stop'
$capture = Join-Path $PSScriptRoot 'capture.ps1'
$depRoot = (Resolve-Path 'target/v024-m0/win10-x64-rust1991/default/debug/deps').Path
$out = Join-Path (Get-Location) 'target/v024-m0/win10-x64-rust1991/m0-probes/memory-runtime.exe'
New-Item -ItemType Directory -Force -Path (Split-Path $out) | Out-Null
$rustArgs = @('--edition=2021','--crate-name','zen_m0_memory_probe','docs/plans/v0.24.0/evidence/m0/probes/memory-runtime.rs','-L',"dependency=$depRoot",'-C','debuginfo=0','-C','opt-level=0','-o',$out)
$fingerprints = Join-Path (Split-Path $depRoot) '.fingerprint'
$testMetadataFile = Get-ChildItem -LiteralPath $fingerprints -Recurse -Filter 'test-integration-test-sqlite_memory_runtime_smoke.json' | Sort-Object LastWriteTimeUtc -Descending | Where-Object {
 $m = Get-Content $_.FullName -Raw | ConvertFrom-Json
 $features = $m.features | ConvertFrom-Json
 ($features -contains 'local-embeddings') -and ($features -notcontains 'web-test-fixture')
} | Select-Object -First 1
if (-not $testMetadataFile) { throw 'Build the documented same-profile adapters test target first' }
$testMetadata = Get-Content $testMetadataFile.FullName -Raw | ConvertFrom-Json
foreach ($name in @('anyhow','serde_json','tracing','tracing_subscriber','zen_agent_adapters','zen_agent_domain','zen_agent_ports','sqlx','time','tempfile','tokio')) {
 $candidates = @(Get-ChildItem -LiteralPath $depRoot -Filter "lib$name-*.rlib" | Sort-Object LastWriteTimeUtc -Descending)
 $edge = @($testMetadata.deps | Where-Object { $_[1] -eq $name })
 $lib = $null
 if ($edge.Count -gt 0) {
  $expectedFingerprint = $edge[0][3].ToString()
  foreach ($candidate in $candidates) {
   $hash = $candidate.BaseName.Split('-')[-1]
   $fingerprintDir = Get-ChildItem -LiteralPath $fingerprints -Directory -Filter "*-$hash" | Where-Object { Test-Path (Join-Path $_.FullName "lib-$name") } | Select-Object -First 1
   if (-not $fingerprintDir) { continue }
   $fingerprintFile = Join-Path $fingerprintDir.FullName "lib-$name"
   if (-not (Test-Path $fingerprintFile)) { continue }
   $hex = (Get-Content $fingerprintFile -Raw).Trim()
   $bytes = for ($offset=0; $offset -lt 16; $offset+=2) { [Convert]::ToByte($hex.Substring($offset,2),16) }
   if ([BitConverter]::ToUInt64([byte[]]$bytes,0).ToString() -eq $expectedFingerprint) { $lib = $candidate; break }
  }
  if (-not $lib) { throw "No dependency fingerprint match for $name" }
 } else { throw "No direct test-target dependency edge for $name" }
 if (-not $lib) { throw "Missing compiled library $name" }
 $rustArgs += @('--extern',($name + '=' + $lib.FullName))
}
Get-ChildItem 'target/v024-m0/win10-x64-rust1991/default/debug/build' -Directory | ForEach-Object {
 $nativeOut = Join-Path $_.FullName 'out'
 if (Test-Path -LiteralPath $nativeOut) { $rustArgs += @('-L',"native=$nativeOut") }
}
$compileId = "t14-memory-probe-compile$Suffix"
if ($PrepareOnly) {
 $recorded = Get-Content 'docs/plans/v0.24.0/evidence/m0/logs/t14-memory-probe-compiler3.json' -Raw | ConvertFrom-Json
 $equal = (($recorded.arguments | ConvertTo-Json -Compress) -ceq ($rustArgs | ConvertTo-Json -Compress))
 $binding = [ordered]@{id='t14-probe-binding-validation';utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);test_target_metadata=$testMetadataFile.FullName;test_target_sha256=(Get-FileHash $testMetadataFile.FullName -Algorithm SHA256).Hash;matches_recorded_r3_arguments=$equal;probe_sha256=(Get-FileHash 'docs/plans/v0.24.0/evidence/m0/probes/memory-runtime.rs' -Algorithm SHA256).Hash}
 $binding | ConvertTo-Json -Depth 5 | Set-Content 'docs/plans/v0.24.0/evidence/m0/logs/t14-probe-binding-validation.json' -Encoding UTF8
 $binding | ConvertTo-Json -Compress
 if (-not $equal) { throw 'Fresh dependency selection differs from measured r3; inspect before claiming reproducibility' }
 return
}
if (Test-Path "docs/plans/v0.24.0/evidence/m0/logs/$compileId.json") { throw 'Use a new suffix to retain earlier evidence' }
& $capture -Id $compileId -Executable rustc -Arguments $rustArgs
$compile = Get-Content "docs/plans/v0.24.0/evidence/m0/logs/$compileId.json" -Raw | ConvertFrom-Json
if ($compile.exit_code -eq 0) { & $capture -Id "t14-memory-runtime$Suffix" -Executable $out -Arguments @() }
