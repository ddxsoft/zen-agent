param(
 [Parameter(Mandatory=$true)][string]$Id,
 [Parameter(Mandatory=$true)][string]$Source,
 [Parameter(Mandatory=$true)][string]$BaselineLog,
 [Parameter(Mandatory=$true)][string]$Package,
 [Parameter(Mandatory=$true)][string]$TestTarget,
 [Parameter(Mandatory=$true)][string[]]$ExternNames,
 [string[]]$RunArguments=@()
)
$ErrorActionPreference='Stop'
$capture=Join-Path $PSScriptRoot 'capture.ps1'
$logs='docs/plans/v0.24.0/evidence/m0/logs'
if(Test-Path (Join-Path $logs ($Id+'-compile.json'))){throw 'Choose a fresh observation ID'}
$sourceSnapshot=Join-Path $logs ($Id+'-source.rs')
if(Test-Path -LiteralPath $sourceSnapshot){throw 'Source snapshot already exists; choose a fresh observation ID'}
Copy-Item -LiteralPath $Source -Destination $sourceSnapshot
$depRoot=(Resolve-Path 'target/v024-m0/win10-x64-rust1991/default/debug/deps').Path
$fingerprints=Join-Path (Split-Path $depRoot) '.fingerprint'
$baseline=(Get-Content -LiteralPath $BaselineLog -Encoding Unicode -Raw)-replace '\s',''
$targetHashes=@([regex]::Matches($baseline,([regex]::Escape($TestTarget)+'-([a-f0-9]{16})\.exe'))|ForEach-Object{$_.Groups[1].Value}|Sort-Object -Unique)
if($targetHashes.Count -ne 1){throw 'Baseline must identify exactly one compiled integration target'}
$metadataPath=Join-Path $fingerprints ($Package+'-'+$targetHashes[0]+'/test-integration-test-'+$TestTarget+'.json')
$metadata=Get-Content -LiteralPath $metadataPath -Raw -Encoding UTF8|ConvertFrom-Json
$outputDir=Join-Path (Get-Location) 'target/v024-m0/win10-x64-rust1991/m0-probes'
New-Item -ItemType Directory -Force -Path $outputDir|Out-Null
$executable=Join-Path $outputDir ($Id+'.exe')
$rustArgs=@('--edition=2021','--crate-name',('zen_m0_'+$Id.Replace('-','_')),$Source,'-L',"dependency=$depRoot",'-C','debuginfo=0','-C','opt-level=0','-o',$executable)
$bindings=@()
foreach($name in $ExternNames){
 $edge=@($metadata.deps|Where-Object{$_[1] -eq $name})
 if($edge.Count -ne 1){throw "Missing/ambiguous direct dependency $name"}
 $expected=$edge[0][3].ToString()
 $candidates=@(Get-ChildItem -LiteralPath $depRoot -Filter "lib$name-*.rlib")+@(Get-ChildItem -LiteralPath $depRoot -Filter "$name-*.dll")
 $matching=@()
 foreach($candidate in $candidates){
  $hash=$candidate.BaseName.Split('-')[-1]
  $dirs=@(Get-ChildItem -LiteralPath $fingerprints -Directory -Filter "*-$hash"|Where-Object{Test-Path (Join-Path $_.FullName "lib-$name")})
  foreach($dir in $dirs){
   $hex=(Get-Content -LiteralPath (Join-Path $dir.FullName "lib-$name") -Raw).Trim()
   if($hex.Length -ne 16){continue}
   $bytes=for($offset=0;$offset -lt 16;$offset+=2){[Convert]::ToByte($hex.Substring($offset,2),16)}
   if([BitConverter]::ToUInt64([byte[]]$bytes,0).ToString() -eq $expected){$matching+=$candidate}
  }
 }
 if($matching.Count -ne 1){throw "Expected one exact fingerprint match for $name, got $($matching.Count)"}
 $rustArgs+=@('--extern',($name+'='+$matching[0].FullName))
 $bindings+=[pscustomobject]@{name=$name;expected_fingerprint=$expected;artifact=$matching[0].FullName}
}
Get-ChildItem 'target/v024-m0/win10-x64-rust1991/default/debug/build' -Directory|ForEach-Object{
 $native=Join-Path $_.FullName 'out'
 if(Test-Path -LiteralPath $native){$rustArgs+=@('-L',"native=$native")}
}
function Sha256([string]$path){
 $algorithm=[Security.Cryptography.SHA256]::Create()
 try{[BitConverter]::ToString($algorithm.ComputeHash([IO.File]::ReadAllBytes((Resolve-Path $path).Path))).Replace('-','').ToLowerInvariant()}finally{$algorithm.Dispose()}
}
[ordered]@{utc=[DateTime]::UtcNow.ToString('o');source_commit=(& git rev-parse HEAD);baseline_log=$BaselineLog;target_metadata=$metadataPath;metadata_sha256=(Sha256 $metadataPath);probe_source=$Source;source_snapshot=$sourceSnapshot;probe_sha256=(Sha256 $Source);bindings=$bindings}|ConvertTo-Json -Depth 6|Set-Content -LiteralPath (Join-Path $logs ($Id+'-binding.json')) -Encoding UTF8
& $capture -Id ($Id+'-compile') -Executable rustc -Arguments $rustArgs
$compile=Get-Content -LiteralPath (Join-Path $logs ($Id+'-compile.json')) -Raw -Encoding UTF8|ConvertFrom-Json
if($compile.exit_code -eq 0){& $capture -Id ($Id+'-run') -Executable $executable -Arguments $RunArguments}
