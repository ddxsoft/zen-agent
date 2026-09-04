param(
  [string]$EventFixturePath,
  [string]$ProtoFixturePath,
  [string]$ConflictFixturePath,
  [string]$ResultPath,
  [switch]$ArtifactOnly,
  [switch]$SkipArtifactChecks,
  [switch]$SimulateBaseCompilerFailure
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repoRoot
if (-not $EventFixturePath) { $EventFixturePath = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-context-event.json' }
if (-not $ProtoFixturePath) { $ProtoFixturePath = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics.pb.base64' }
if (-not $ConflictFixturePath) { $ConflictFixturePath = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics-conflict.json' }
if (-not $ResultPath) { $ResultPath = Join-Path $repoRoot 'target/v0192-m4-base-consumer/m4-base-consumer-result.json' }
$oldManifest = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-old-consumer/Cargo.toml'
$utf8 = [System.Text.UTF8Encoding]::new($false)
function Byte-Length([string]$Text) { $utf8.GetByteCount($Text) }
function Json-Bytes($Value) { Byte-Length ($Value | ConvertTo-Json -Depth 50 -Compress) }
function Validate-Strings($Value, [string]$Key = '') {
  if ($null -eq $Value) { return }
  if ($Value -is [string]) {
    $limit = if ($Key -match '(^|_)(provider_id|model_id|checkpoint_id)$') { 128 } elseif ($Key -match 'reason|mode|state|source|selection|outcome|invocation|path|evaluation') { 64 } else { 256 }
    if ((Byte-Length $Value) -gt $limit) { throw "string field exceeds UTF-8 byte limit: $Key" }
    return
  }
  if ($Value -is [System.Collections.IEnumerable] -and $Value -isnot [pscustomobject]) { foreach ($item in $Value) { Validate-Strings $item $Key }; return }
  foreach ($property in $Value.PSObject.Properties) { Validate-Strings $property.Value $property.Name }
}

if (-not $SkipArtifactChecks) {
  & cargo run --offline --quiet --manifest-path $oldManifest -- json $EventFixturePath
  if ($LASTEXITCODE -ne 0) { throw 'frozen serde JSON consumer failed' }
  & cargo run --offline --quiet --manifest-path $oldManifest -- proto $ProtoFixturePath
  if ($LASTEXITCODE -ne 0) { throw 'frozen prost consumer failed' }
  $events = Get-Content -Raw -LiteralPath $EventFixturePath | ConvertFrom-Json
  foreach ($event in $events) {
    $root = $event.payload.context_control_evidence_v2
    if ($null -eq $root -or $root.schema_revision -ne 2) { throw 'missing V2 event evidence' }
    if ((Json-Bytes $root) -gt 8192) { throw 'V2 event evidence exceeds root limit' }
    foreach ($name in @('budget','assembly','reduction','frontier','recall','calibration')) {
      if ($null -eq $root.$name) { throw "missing V2 section: $name" }
      if ((Json-Bytes $root.$name) -gt 2048) { throw "V2 section exceeds limit: $name" }
    }
    Validate-Strings $root
  }
  $conflictText = Get-Content -Raw -LiteralPath $ConflictFixturePath
  if ((Byte-Length $conflictText) -gt 2048) { throw 'conflict artifact exceeds detail limit' }
  $conflict = $conflictText | ConvertFrom-Json
  if ($conflict.authority_source -ne 'v2_section' -or $conflict.conflict_count -ne 1 -or $conflict.conflicts.Count -ne 1 -or $conflict.conflicts[0].reason -ne 'evidence_contract_conflict') { throw 'conflict authority/reason mismatch' }
  $eventText = Get-Content -Raw -LiteralPath $EventFixturePath
  $protoBytes = [Convert]::FromBase64String((Get-Content -Raw -LiteralPath $ProtoFixturePath).Trim())
  $protoDecodedText = $utf8.GetString($protoBytes)
  $safety = Get-Content -Raw (Join-Path $repoRoot 'scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json') | ConvertFrom-Json
  foreach ($case in $safety) {
    if ($case.expected_redacted -and ($eventText.Contains([string]$case.input) -or $protoDecodedText.Contains([string]$case.input) -or $conflictText.Contains([string]$case.input))) { throw "public artifact leaked safety marker: $($case.class)" }
  }
}
if ($ArtifactOnly) { Write-Output 'M4_CONTEXT_EVIDENCE_COMPAT_PASS status=ARTIFACT_PASS'; exit 0 }

$baseSha = '3bae6576ba52bd174de0a511fe400bc78ba1a63b'
if ((git rev-parse 3bae6576) -ne $baseSha) { throw 'frozen base SHA mismatch' }
$baseParent = Join-Path $repoRoot 'target/v0192-m4-base-consumer'
$baseDir = Join-Path $baseParent 'base'
if (Test-Path -LiteralPath $baseDir) {
  $resolved = (Resolve-Path $baseDir).Path
  if (-not $resolved.StartsWith($baseParent, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'base directory escapes target' }
  Remove-Item -LiteralPath $baseDir -Recurse -Force
}
New-Item -ItemType Directory -Path $baseDir -Force | Out-Null
if ($SimulateBaseCompilerFailure) {
  @('[package]','name = "m4-base-compiler-probe"','version = "0.0.0"','edition = "2021"','[lib]','path = "missing.rs"','[workspace]') | Set-Content -LiteralPath (Join-Path $baseDir 'Cargo.toml')
  $baseManifest = Join-Path $baseDir 'Cargo.toml'
  $buildArgs = @('build','-j','1','--offline','--manifest-path',$baseManifest)
} else {
  $archivePath = Join-Path $baseParent 'base.tar'
  & git archive --format=tar --output=$archivePath $baseSha Cargo.toml Cargo.lock crates bins
  if ($LASTEXITCODE -ne 0) { throw 'git archive failed' }
  & tar -xf $archivePath -C $baseDir
  if ($LASTEXITCODE -ne 0) { throw 'base archive extraction failed' }
  $baseManifest = Join-Path $baseDir 'Cargo.toml'
  $buildArgs = @('build','-j','1','--offline','--manifest-path',$baseManifest,'-p','zen-agent-client','-p','zen-agent-cli')
}
$buildCommand = 'cargo ' + ($buildArgs -join ' ')
$buildOutput = & cargo @buildArgs 2>&1
$buildExit = $LASTEXITCODE
$firstError = [string]($buildOutput | Where-Object { $_ -match 'error|failed|cannot' } | Select-Object -First 1)
$consumerExit = -1
$consumerCommand = ''
if ($buildExit -eq 0 -and -not $SimulateBaseCompilerFailure) {
  $testPath = Join-Path $baseDir 'crates/zen-agent-proto/tests/v0192_m4_base_consumer.rs'
  @'
use prost::Message;
use std::fs;
use zen_agent_proto::control::GetSessionDiagnosticsReply;
fn decode(input: &str) -> Vec<u8> { let mut out=Vec::new(); let(mut b,mut n)=(0u32,0u8); for c in input.bytes().filter(|c|!c.is_ascii_whitespace()) {if c==b'='{break} let v=match c{b'A'..=b'Z'=>c-b'A',b'a'..=b'z'=>c-b'a'+26,b'0'..=b'9'=>c-b'0'+52,b'+'=>62,b'/'=>63,_=>panic!("bad base64")}as u32;b=(b<<6)|v;n+=6;if n>=8{n-=8;out.push((b>>n)as u8);b&=(1<<n)-1}}out}
#[test] fn old_generated_contract_decodes_current_fixture(){let p=std::env::var("ZEN_M4_NEW_PROTO_FIXTURE").unwrap();let v=GetSessionDiagnosticsReply::decode(decode(&fs::read_to_string(p).unwrap()).as_slice()).unwrap();assert_eq!((v.latest_context_pressure_state.as_str(),v.latest_context_used_units,v.latest_context_max_units,v.context_effective_units_before,v.context_effective_units_after,v.reduction_apply_mode.as_str(),v.reduction_apply_degraded_reason.as_str()),("ok",810,6278,810,810,"no_apply",""));}
'@ | Set-Content -LiteralPath $testPath
  $env:ZEN_M4_NEW_PROTO_FIXTURE = $ProtoFixturePath
  $consumerArgs = @('test','-j','1','--offline','--manifest-path',$baseManifest,'-p','zen-agent-proto','--test','v0192_m4_base_consumer')
  $consumerCommand = 'cargo ' + ($consumerArgs -join ' ')
  & cargo @consumerArgs
  $consumerExit = $LASTEXITCODE
}
$sourceBuildFailure = $buildExit -ne 0 -and $firstError -match 'error\[E[0-9]+\]|could not compile|couldn.t read .*missing\.rs'
$status = if ($buildExit -eq 0 -and $consumerExit -eq 0) { 'PASS' } elseif ($sourceBuildFailure) { 'NOT_BUILDABLE' } else { 'FAIL' }
$result = [ordered]@{ base_sha=$baseSha; build_command=$buildCommand; build_exit_code=$buildExit; consumer_command=$consumerCommand; consumer_exit_code=$consumerExit; status=$status; first_stable_error=$firstError }
$resultDir = Split-Path -Parent $ResultPath
New-Item -ItemType Directory -Path $resultDir -Force | Out-Null
$result | ConvertTo-Json | Set-Content -LiteralPath $ResultPath
if ($status -eq 'FAIL') { throw 'base consumer compatibility failed' }
Write-Output "M4_CONTEXT_EVIDENCE_COMPAT_PASS status=$status"
