[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$EngineLockFile,
    [string]$WorkloadBundlePath = 'target/v0222-worker-image/workload',
    [string]$DockerCliPath = (Get-Command docker -ErrorAction Stop).Source,
    [string]$Endpoint = 'npipe:////./pipe/docker_engine',
    [string]$EvidenceDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if (-not $IsWindows) { throw 'BLOCKED:this_runner_requires_Windows_Docker_Desktop_control_identity' }
if (-not $EvidenceDirectory) { $EvidenceDirectory = Join-Path $repo ('target/v0222-document-live-' + (Get-Date -Format 'yyyyMMdd-HHmmss')) }
$evidenceRoot = [IO.Path]::GetFullPath($EvidenceDirectory)
if (-not $evidenceRoot.StartsWith($repo + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase) -or (Test-Path -LiteralPath $evidenceRoot)) { throw 'BLOCKED:fresh_workspace_evidence_directory_required' }
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
function Protect-Directory([string]$Path) {
    New-Item -ItemType Directory -Path $Path | Out-Null
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetAccessRuleProtection($true,$false)
    [void]$security.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,'FullControl','ContainerInherit, ObjectInherit','None','Allow'))
    [IO.FileSystemAclExtensions]::SetAccessControl([IO.DirectoryInfo]::new($Path),$security)
}
function Sha([string]$Path) { (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function Existing([string]$Path,[bool]$Directory) {
    $item=Get-Item -LiteralPath $Path
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'BLOCKED:asset_type' }
    $current=$item
    while ($current) {
        if ($current.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'BLOCKED:asset_path_alias' }
        $current=if ($current -is [IO.DirectoryInfo]) {$current.Parent} else {$current.Directory}
    }
    $item.FullName
}
function Candidate {
    $state=@(& git -C $repo status --porcelain)
    if ($LASTEXITCODE -ne 0 -or $state.Count -ne 0) { throw 'BLOCKED:clean_committed_candidate_required' }
    $head=(& git -C $repo rev-parse HEAD).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_identity' }
    $head
}
$saved=@{}
$report=[ordered]@{schema_version='zen-document-live-gate-v1';status='BLOCKED';release_ready=$false;visual_review='NOT_RUN';phase='preflight'}
$exitCode=1
Protect-Directory $evidenceRoot
try {
    $candidate=Candidate
    $lockPath=Existing $EngineLockFile $false
    $bundle=Existing $WorkloadBundlePath $true
    $lock=Get-Content -Raw -LiteralPath $lockPath | ConvertFrom-Json
    if ($lock.schema_version -cne 'zen-document-engine-lock-v1' -or $lock.layout_id -cne 'report-a4-v1' -or $lock.engine.image_digest -notmatch '^sha256:[0-9a-f]{64}$' -or $lock.engine.typst_version -cne '0.15.1' -or $lock.engine.poppler_version -cne '26.07.0' -or $lock.build.cargo_lock_sha256 -cne (Sha (Join-Path $repo 'Cargo.lock'))) { throw 'BLOCKED:engine_lock_identity' }
    $worker=Existing (Join-Path $bundle 'zen-agent-document-worker') $false
    $manifestPath=Existing (Join-Path $bundle 'manifest.json') $false
    $manifest=Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    if ((Sha $worker) -cne $lock.engine.worker_sha256 -or $manifest.entry -cne 'zen-agent-document-worker' -or $manifest.entry_sha256 -cne ('sha256:'+$lock.engine.worker_sha256) -or $null -ne $manifest.interpreter -or @($manifest.dependencies).Count -ne 0 -or (Sha (Join-Path $repo 'packaging/document/v0.22.2/report.typ')) -cne $lock.engine.template_sha256) { throw 'BLOCKED:workload_identity' }
    $controlRoot=Join-Path $evidenceRoot 'control'; Protect-Directory $controlRoot
    $sourceCli=Existing $DockerCliPath $false
    $cli=Join-Path $controlRoot 'docker.exe'; Copy-Item -LiteralPath $sourceCli -Destination $cli
    if ((Sha $cli) -cne (Sha $sourceCli)) { throw 'BLOCKED:cli_copy_identity' }
    if ($Endpoint -notmatch '^npipe:////\./pipe/[A-Za-z0-9._-]+$') { throw 'BLOCKED:local_endpoint' }
    Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class DocumentPipeIdentity {
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool GetNamedPipeServerProcessId(IntPtr handle,out uint pid);
 [DllImport("advapi32.dll")] public static extern uint GetSecurityInfo(IntPtr handle,int kind,uint info,out IntPtr owner,out IntPtr group,out IntPtr dacl,out IntPtr sacl,out IntPtr descriptor);
 [DllImport("kernel32.dll")] public static extern IntPtr LocalFree(IntPtr pointer);
}
'@
    $pipe=[IO.Pipes.NamedPipeClientStream]::new('.',$Endpoint.Substring($Endpoint.LastIndexOf('/')+1),[IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(5000)
        [uint32]$serverPid=0
        if (-not [DocumentPipeIdentity]::GetNamedPipeServerProcessId($pipe.SafePipeHandle.DangerousGetHandle(),[ref]$serverPid)) { throw 'BLOCKED:pipe_server_identity' }
        $owner=$group=$dacl=$sacl=$descriptor=[IntPtr]::Zero
        if ([DocumentPipeIdentity]::GetSecurityInfo($pipe.SafePipeHandle.DangerousGetHandle(),6,1,[ref]$owner,[ref]$group,[ref]$dacl,[ref]$sacl,[ref]$descriptor) -ne 0) { throw 'BLOCKED:pipe_owner' }
        try { $ownerSid=[Security.Principal.SecurityIdentifier]::new($owner).Value } finally {[void][DocumentPipeIdentity]::LocalFree($descriptor)}
        $allowedOwners=@($sid.Value,'S-1-5-18','S-1-5-32-544')
        if ($ownerSid -notin $allowedOwners) { throw 'BLOCKED:pipe_untrusted_owner' }
        $serverPath=Existing (Get-CimInstance Win32_Process -Filter "ProcessId=$serverPid").ExecutablePath $false
    } finally {$pipe.Dispose()}
    # The production adapter independently verifies the full pipe DACL and server
    # identity against this closed owner set before any canary or execution.
    $version=& $cli --host $Endpoint version --format '{{json .}}'
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:docker_version' }; $version=$version | ConvertFrom-Json
    $image=& $cli --host $Endpoint image inspect --format '{{json .}}' $lock.engine.image_digest
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:local_image_missing' }; $image=$image | ConvertFrom-Json
    if ($image.Id -cne $lock.engine.image_digest -or $image.Os -cne 'linux' -or $image.Architecture -cne 'amd64') { throw 'BLOCKED:image_platform' }
    # The executor supplies PATH= and admits no inherited image variables.
    if (@($image.Config.Env | Where-Object { $_ -cnotmatch '^PATH=' }).Count -ne 0) { throw 'FAILED:image_inherited_environment' }
    $identity=[ordered]@{schema_revision='v0.20.0-image-identity-v1';image=$image.Id;platform='linux/amd64';index_digest=$null;manifest_digest=$image.Id;config_digest=$image.Id}
    $identityPath=Join-Path $controlRoot 'image-identity.json'
    [IO.File]::WriteAllText($identityPath,($identity | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
    $docker=[ordered]@{enabled=$true;image=$image.Id;pull_policy='never';daemon='local_only';workspace_mount='policy';read_only_rootfs=$true;network='none';memory_mb=512;cpu_millis=1000;pids_limit=64;tmpfs_mb=32;writable_layer_mb=1;scratch_mb=32;output_mb=16;timeout_seconds=30;max_input_bytes=65536;max_output_bytes=65536;cap_drop_all=$true;no_new_privileges=$true;run_as_non_root=$true;container_identity=@{uid=65532;gid=65532};inode_limits=@{tmpfs=256;scratch=256;output=32};snapshot_max_entries=64;control=@{cli_path=$cli;cli_trust_root=$controlRoot;allowed_cli_owners=@($sid.Value);allowed_cli_write_principals=@($sid.Value);allowed_cli_versions=@($version.Client.Version,$version.Server.Version | Sort-Object -Unique);cli_sha256=(Sha $cli);endpoint=$Endpoint;allowed_endpoint_owners=$allowedOwners;windows_pipe_servers=@(@{executable_path=$serverPath;sha256=(Sha $serverPath)});control_timeout_seconds=15};image_identity=@{platform='linux/amd64';index_digest=$null;manifest_digest=$image.Id;config_digest=$image.Id;metadata_path=$identityPath;metadata_sha256=(Sha $identityPath)}}
    $dockerPath=Join-Path $controlRoot 'docker-profile.json';[IO.File]::WriteAllText($dockerPath,($docker | ConvertTo-Json -Depth 12),[Text.UTF8Encoding]::new($false))
    $variables=@{ZEN_AGENT_DOCUMENT_ENGINE_LOCK=$lockPath;ZEN_AGENT_DOCUMENT_WORKLOAD=$bundle;ZEN_AGENT_DOCUMENT_DOCKER_PROFILE=$dockerPath;ZEN_AGENT_DOCUMENT_EVIDENCE=$evidenceRoot}
    foreach ($name in $variables.Keys) {$saved[$name]=[Environment]::GetEnvironmentVariable($name,'Process');[Environment]::SetEnvironmentVariable($name,$variables[$name],'Process')}
    foreach ($name in @('DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY','DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG','DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS','DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY','http_proxy','https_proxy','all_proxy','no_proxy')) {$saved[$name]=[Environment]::GetEnvironmentVariable($name,'Process');Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue}
    $report.candidate=$candidate;$report.engine=$lock.engine;$report.lock_sha256=Sha $lockPath;$report.worker_sha256=Sha $worker;$report.runner_sha256=Sha $PSCommandPath;$report.cli_sha256=Sha $cli;$report.server_sha256=Sha $serverPath
    $report.phase='test_discovery';$report.status='FAILED'
    Push-Location $repo
    try {
        & cargo test --config 'profile.test.package.sha2.opt-level=3' --locked --offline -j 1 -p zen-agent-service --test v0222_document_live v0222_document_live_end_to_end -- --ignored --exact --list *> (Join-Path $evidenceRoot 'discovery.log')
        if ($LASTEXITCODE -ne 0) {throw 'FAILED:test_discovery_build'}
        $discovery=Get-Content -Raw -LiteralPath (Join-Path $evidenceRoot 'discovery.log')
        if ($discovery -notmatch '(?m)^v0222_document_live_end_to_end: test\r?$' -or $discovery -notmatch '1 test, 0 benchmarks') {throw 'FAILED:nonzero_exact_discovery'}
        $report.discovered_tests=1;$report.phase='live_test'
        & cargo test --config 'profile.test.package.sha2.opt-level=3' --locked --offline -j 1 -p zen-agent-service --test v0222_document_live v0222_document_live_end_to_end -- --ignored --exact --nocapture *> (Join-Path $evidenceRoot 'live.log')
        if ($LASTEXITCODE -ne 0) {throw 'FAILED:live_test'}
    } finally {Pop-Location}
    if ((Candidate) -cne $candidate) {throw 'FAILED:candidate_changed'}
    $report.observation=Get-Content -Raw -LiteralPath (Join-Path $evidenceRoot 'observation.json') | ConvertFrom-Json
    $report.status=$report.observation.status;$report.phase='bytes_complete';$exitCode=0
} catch {$report.reason=$_.Exception.Message;Write-Output "$($report.status): $($report.reason)"}
finally {
    foreach ($name in $saved.Keys) {if ($null -eq $saved[$name]) {Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue} else {[Environment]::SetEnvironmentVariable($name,$saved[$name],'Process')}}
    foreach ($name in @('discovery.log','live.log','observation.json')) {$path=Join-Path $evidenceRoot $name;if (Test-Path -LiteralPath $path) {$report[$name+'_sha256']=Sha $path}}
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'evidence.json'),($report | ConvertTo-Json -Depth 20),[Text.UTF8Encoding]::new($false))
}
if (Test-Path -LiteralPath (Join-Path $evidenceRoot 'live.log')) {Get-Content -LiteralPath (Join-Path $evidenceRoot 'live.log') -Tail 35}
Write-Output "$($report.status): release_ready=false; evidence=$evidenceRoot"
exit $exitCode
