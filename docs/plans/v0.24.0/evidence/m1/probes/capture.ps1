param([Parameter(Mandatory=$true)][string]$Id,[Parameter(Mandatory=$true)][string]$Executable,[string[]]$Arguments=@())
$ErrorActionPreference='Stop'
$root='docs/plans/v0.24.0/evidence/m1'
$logs=Join-Path $root 'logs'
New-Item -ItemType Directory -Force -Path $logs|Out-Null
$recordPath=Join-Path $logs ($Id+'.json')
if(Test-Path -LiteralPath $recordPath){throw 'Choose a fresh command ID'}
$sourceCommit=(& git rev-parse HEAD).Trim()
$modified=@(& git diff --name-only HEAD -- crates bins Cargo.toml Cargo.lock)+@(& git ls-files --others --exclude-standard -- crates bins Cargo.toml Cargo.lock)
$snapshots=@()
foreach($source in @($modified|Where-Object {$_ -and (Test-Path -LiteralPath $_ -PathType Leaf)}|Sort-Object -Unique)){
 $snapshot=Join-Path $logs ($Id+'-source/'+$source)
 New-Item -ItemType Directory -Force -Path (Split-Path $snapshot)|Out-Null
 Copy-Item -LiteralPath $source -Destination $snapshot
 $algorithm=[Security.Cryptography.SHA256]::Create()
 try{$sha=[BitConverter]::ToString($algorithm.ComputeHash([IO.File]::ReadAllBytes((Resolve-Path $snapshot).Path))).Replace('-','').ToLowerInvariant()}finally{$algorithm.Dispose()}
 $snapshots+=[pscustomobject]@{source=$source;snapshot=$snapshot;sha256=$sha}
}
$started=[DateTime]::UtcNow
$timer=[Diagnostics.Stopwatch]::StartNew()
$log=Join-Path $logs ($Id+'.log')
$ErrorActionPreference='Continue'
& $Executable @Arguments *> $log
$exitCode=$LASTEXITCODE
$timer.Stop()
$record=[ordered]@{id=$Id;utc=$started.ToString('o');source_commit=$sourceCommit;source_snapshots=$snapshots;executable=$Executable;arguments=$Arguments;exit_code=$exitCode;elapsed_seconds=[Math]::Round($timer.Elapsed.TotalSeconds,3);log=$log}
$record|ConvertTo-Json -Depth 6|Set-Content -LiteralPath $recordPath -Encoding UTF8
[pscustomobject]@{id=$Id;exit_code=$exitCode;elapsed_seconds=$record.elapsed_seconds;source_snapshots=$snapshots.Count;log=$log}|ConvertTo-Json -Compress
Get-Content -LiteralPath $log -Encoding Unicode -Tail 12|ForEach-Object{if($_.Length -gt 400){$_.Substring(0,400)+' [full output in log]'}else{$_}}
