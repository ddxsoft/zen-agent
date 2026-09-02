Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
Set-Location $repoRoot
$oldManifest = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-old-consumer/Cargo.toml'
$eventFixture = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-context-event.json'
$protoFixture = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics.pb.base64'
$conflictFixture = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-new-diagnostics-conflict.json'
$safetyFixture = Join-Path $repoRoot 'scripts/fixtures/v0192-m4-context-evidence-safety-corpus.json'

& cargo run --quiet --manifest-path $oldManifest -- json $eventFixture
if ($LASTEXITCODE -ne 0) { throw 'frozen JSON consumer failed' }
& cargo run --quiet --manifest-path $oldManifest -- proto $protoFixture
if ($LASTEXITCODE -ne 0) { throw 'frozen proto consumer failed' }

$eventText = Get-Content -Raw $eventFixture
$protoText = Get-Content -Raw $protoFixture
$conflict = Get-Content -Raw $conflictFixture | ConvertFrom-Json
$safety = Get-Content -Raw $safetyFixture | ConvertFrom-Json
foreach ($case in $safety) {
  if ($case.expected_redacted -eq $true) {
    if ($eventText.Contains([string]$case.input) -or $protoText.Contains([string]$case.input) -or (Get-Content -Raw $conflictFixture).Contains([string]$case.input)) {
      throw "public artifact leaked safety marker: $($case.class)"
    }
  }
}
if ($eventText.Length -gt 8192 -or $conflictFixture.Length -gt 2048) { throw 'fixture exceeds encoded root/detail limit' }
if ($conflict.authority_source -ne 'v2_section' -or $conflict.conflict_count -ne 1) { throw 'conflict authority mismatch' }
if ($conflict.conflicts.Count -ne 1 -or $conflict.conflicts[0].reason -ne 'evidence_contract_conflict') { throw 'conflict reason mismatch' }

$baseSha = '3bae6576ba52bd174de0a511fe400bc78ba1a63b'
if ((git rev-parse 3bae6576) -ne $baseSha) { throw 'frozen base SHA does not resolve to expected commit' }
$targetRoot = (Resolve-Path (Join-Path $repoRoot 'target')).Path
$baseParent = Join-Path $repoRoot 'target/v0192-m4-base-consumer'
$baseDir = Join-Path $baseParent 'base'
if (Test-Path -LiteralPath $baseDir) {
  $resolvedBase = (Resolve-Path $baseDir).Path
  if (-not $resolvedBase.StartsWith($baseParent, [System.StringComparison]::OrdinalIgnoreCase)) { throw 'base directory escapes target' }
  Remove-Item -LiteralPath $baseDir -Recurse -Force
}
New-Item -ItemType Directory -Path $baseDir -Force | Out-Null
$archivePath = Join-Path $baseParent 'base.tar'
$baseManifest = Join-Path $baseDir 'Cargo.toml'
git archive --format=tar --output=$archivePath $baseSha
if ($LASTEXITCODE -ne 0) { throw 'git archive failed' }
tar -xf $archivePath -C $baseDir
$buildCommand = "cargo build --manifest-path $baseManifest -p zen-agent-client -p zen-agent-cli"
$buildOutput = & cargo build --manifest-path $baseManifest -p zen-agent-client -p zen-agent-cli 2>&1
$buildExit = $LASTEXITCODE
$firstError = if ($buildExit -ne 0) { ($buildOutput | Where-Object { $_ -match 'error|failed|cannot' } | Select-Object -First 1) } else { '' }
$consumerCommand = "cargo test --manifest-path $baseManifest -p zen-agent-proto --test v0192_m4_base_consumer"
$consumerExit = $null
if ($buildExit -eq 0) {
  $testPath = Join-Path $baseDir 'crates/zen-agent-proto/tests/v0192_m4_base_consumer.rs'
  @"
use prost::Message;
use std::fs;
#[derive(Clone, PartialEq, Message)]
struct Reply {
  #[prost(string, tag="9")] pressure: String,
  #[prost(uint32, tag="10")] used: u32,
  #[prost(uint32, tag="11")] max: u32,
  #[prost(uint32, tag="134")] before: u32,
  #[prost(uint32, tag="135")] after: u32,
  #[prost(string, tag="136")] mode: String,
  #[prost(string, tag="137")] degraded: String,
}
#[test]
fn decodes_current_fixture_with_old_generated_contract() {
  let path = std::env::var("ZEN_M4_NEW_PROTO_FIXTURE").unwrap();
  let encoded = fs::read_to_string(path).unwrap();
  fn decode(input: &str) -> Vec<u8> {
    let mut out=Vec::new(); let mut buf=0u32; let mut bits=0u8;
    for b in input.bytes().filter(|b| !b.is_ascii_whitespace()) { if b==b'=' {break}; let v=match b { b'A'..=b'Z'=>b-b'A',b'a'..=b'z'=>b-b'a'+26,b'0'..=b'9'=>b-b'0'+52,b'+'=>62,b'/'=>63,_=>0 } as u32; buf=(buf<<6)|v; bits+=6; if bits>=8 {bits-=8; out.push((buf>>bits) as u8); buf&=(1<<bits)-1;} } out
  }
  let bytes = decode(encoded.trim());
  let reply = Reply::decode(bytes.as_slice()).unwrap();
  assert_eq!(reply.pressure, "ok"); assert_eq!(reply.used, 810); assert_eq!(reply.max, 6278);
  assert_eq!(reply.before, 810); assert_eq!(reply.after, 810); assert_eq!(reply.mode, "no_apply"); assert!(reply.degraded.is_empty());
}
"@ | Set-Content -LiteralPath $testPath
  $env:ZEN_M4_NEW_PROTO_FIXTURE = $protoFixture
  & cargo test --manifest-path $baseManifest -p zen-agent-proto --test v0192_m4_base_consumer
  $consumerExit = $LASTEXITCODE
} else {
  $consumerExit = -1
}
$result = [ordered]@{
  base_sha = $baseSha
  build_command = $buildCommand
  build_exit_code = $buildExit
  consumer_command = $consumerCommand
  consumer_exit_code = $consumerExit
  status = if ($buildExit -eq 0 -and $consumerExit -eq 0) { 'PASS' } elseif ($buildExit -ne 0) { 'NOT_BUILDABLE' } else { 'FAIL' }
  first_stable_error = if ($firstError) { [string]$firstError } else { '' }
}
$evidenceDir = Join-Path $repoRoot 'docs/plans/v0.19.2/evidence'
New-Item -ItemType Directory -Path $evidenceDir -Force | Out-Null
$result | ConvertTo-Json | Set-Content -LiteralPath (Join-Path $evidenceDir 'v0192-m4-base-consumer-result.json')
if ($result.status -eq 'FAIL') { throw 'base consumer compatibility failed' }
Write-Output "M4_CONTEXT_EVIDENCE_COMPAT_PASS status=$($result.status)"
