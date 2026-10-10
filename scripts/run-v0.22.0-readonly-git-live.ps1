[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$DockerCliPath,
    [Parameter(Mandatory)][string]$Endpoint,
    [Parameter(Mandatory)][string]$PipeServerPath,
    [Parameter(Mandatory)][string]$AllowedEndpointOwners,
    [Parameter(Mandatory)][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$Image,
    [Parameter(Mandatory)][string]$ImageIdentityManifest,
    [Parameter(Mandatory)][string]$WorkloadBundlePath,
    [Parameter(Mandatory)][string]$FixtureGitPath,
    [Parameter(Mandatory)][string]$EvidenceDirectory
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceRoot = [IO.Path]::GetFullPath($EvidenceDirectory)
if (-not [IO.Path]::IsPathFullyQualified($EvidenceDirectory) -or -not $evidenceRoot.StartsWith($repo + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw 'BLOCKED:evidence_directory_boundary' }
if (Test-Path -LiteralPath $evidenceRoot) { throw 'BLOCKED:evidence_directory_must_be_fresh' }
$evidenceParent = [IO.Path]::GetDirectoryName($evidenceRoot)
while ($evidenceParent) {
    $parentInfo = Get-Item -LiteralPath $evidenceParent
    if ($parentInfo.Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'BLOCKED:evidence_parent_alias' }
    $evidenceParent = [IO.Path]::GetDirectoryName($evidenceParent)
}
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
function Protect-Directory([string]$Path) {
    New-Item -ItemType Directory -Path $Path | Out-Null
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetAccessRuleProtection($true,$false)
    [void]$security.AddAccessRule([Security.AccessControl.FileSystemAccessRule]::new($sid,'FullControl','ContainerInherit, ObjectInherit','None','Allow'))
    [IO.FileSystemAclExtensions]::SetAccessControl([IO.DirectoryInfo]::new($Path),$security)
    $actual = [IO.FileSystemAclExtensions]::GetAccessControl([IO.DirectoryInfo]::new($Path))
    if (-not $actual.AreAccessRulesProtected -or $actual.GetOwner([Security.Principal.SecurityIdentifier]).Value -cne $sid.Value) { throw 'BLOCKED:private_directory_authority' }
}
function Existing-Absolute([string]$Path,[bool]$Directory) {
    if (-not [IO.Path]::IsPathFullyQualified($Path)) { throw "BLOCKED:relative_input:$Path" }
    $item = Get-Item -LiteralPath $Path
    if ($item.PSIsContainer -ne $Directory -or ($item.Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw "BLOCKED:input_type:$Path" }
    return [IO.Path]::GetFullPath($item.FullName)
}
function Sha([string]$Path) { return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() }
function Hash-Text([string]$Value) { return [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($Value))).ToLowerInvariant() }
function Candidate-Record {
    $diff = (& git -C $repo diff --binary HEAD) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_diff' }
    $untracked = @(& git -C $repo ls-files --others --exclude-standard)
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:candidate_untracked' }
    $records = @()
    foreach ($relative in ($untracked | Sort-Object)) {
        $path = [IO.Path]::GetFullPath((Join-Path $repo $relative))
        if (-not $path.StartsWith($repo + [IO.Path]::DirectorySeparatorChar,[StringComparison]::OrdinalIgnoreCase)) { throw 'BLOCKED:candidate_path' }
        $records += "$relative=$(Sha $path)"
    }
    return [ordered]@{ head=(& git -C $repo rev-parse HEAD); dirty_digest=(Hash-Text ($diff + "`n" + ($records -join "`n"))); algorithm='SHA256 UTF8(git diff --binary HEAD LF + sorted untracked paths and file SHA256)' }
}
Protect-Directory $evidenceRoot
$report = [ordered]@{ schema_revision='v0.22.0-readonly-git-development-v1'; status='BLOCKED'; release_ready=$false; phase='preflight' }
$exitCode = 1
$savedEnvironment = @{}
try {
    $cli = Existing-Absolute $DockerCliPath $false
    $serverPath = Existing-Absolute $PipeServerPath $false
    $identityPath = Existing-Absolute $ImageIdentityManifest $false
    $bundle = Existing-Absolute $WorkloadBundlePath $true
    $fixtureGit = Existing-Absolute $FixtureGitPath $false
    if ($Endpoint -notmatch '^npipe:////\./pipe/[A-Za-z0-9._-]+$') { throw 'BLOCKED:local_endpoint' }
    if (-not ('ReadonlyGitPipeIdentity' -as [type])) {
        Add-Type -TypeDefinition @'
using System;
using System.Runtime.InteropServices;
public static class ReadonlyGitPipeIdentity {
 [DllImport("kernel32.dll",SetLastError=true)] public static extern bool GetNamedPipeServerProcessId(IntPtr handle,out uint pid);
 [DllImport("advapi32.dll")] public static extern uint GetSecurityInfo(IntPtr handle,int kind,uint info,out IntPtr owner,out IntPtr group,out IntPtr dacl,out IntPtr sacl,out IntPtr descriptor);
 [DllImport("advapi32.dll")] public static extern uint GetSecurityDescriptorLength(IntPtr descriptor);
 [DllImport("kernel32.dll")] public static extern IntPtr LocalFree(IntPtr pointer);
}
'@
    }
    $pipe = [IO.Pipes.NamedPipeClientStream]::new('.',$Endpoint.Substring($Endpoint.LastIndexOf('/')+1),[IO.Pipes.PipeDirection]::InOut)
    try {
        $pipe.Connect(5000)
        [uint32]$serverPid=0
        if (-not [ReadonlyGitPipeIdentity]::GetNamedPipeServerProcessId($pipe.SafePipeHandle.DangerousGetHandle(),[ref]$serverPid)) { throw 'BLOCKED:pipe_server_pid' }
        $owner=$group=$dacl=$sacl=$descriptor=[IntPtr]::Zero
        if ([ReadonlyGitPipeIdentity]::GetSecurityInfo($pipe.SafePipeHandle.DangerousGetHandle(),6,5,[ref]$owner,[ref]$group,[ref]$dacl,[ref]$sacl,[ref]$descriptor) -ne 0) { throw 'BLOCKED:pipe_owner' }
        try {
            $ownerSid=[Security.Principal.SecurityIdentifier]::new($owner).Value
            $descriptorBytes=[byte[]]::new([ReadonlyGitPipeIdentity]::GetSecurityDescriptorLength($descriptor))
            [Runtime.InteropServices.Marshal]::Copy($descriptor,$descriptorBytes,0,$descriptorBytes.Length)
            $pipeSecurity=[Security.AccessControl.RawSecurityDescriptor]::new($descriptorBytes,0)
            if ($null -eq $pipeSecurity.DiscretionaryAcl) { throw 'BLOCKED:pipe_null_dacl' }
            $allowedSids=@($AllowedEndpointOwners -split '[;,]').Trim()
            $pipeWriters=@()
            foreach ($ace in $pipeSecurity.DiscretionaryAcl) {
                if ($ace -isnot [Security.AccessControl.CommonAce]) { throw 'BLOCKED:pipe_unsupported_ace' }
                if ($ace.AceQualifier -eq [Security.AccessControl.AceQualifier]::AccessAllowed -and ($ace.AccessMask -band 0x500D0156) -ne 0) {
                    if ($allowedSids -notcontains $ace.SecurityIdentifier.Value) { throw 'BLOCKED:pipe_unlisted_writer' }
                    $pipeWriters += $ace.SecurityIdentifier.Value
                }
            }
        } finally { [void][ReadonlyGitPipeIdentity]::LocalFree($descriptor) }
        $actualServer = Get-CimInstance Win32_Process -Filter "ProcessId=$serverPid"
        if ([IO.Path]::GetFullPath($actualServer.ExecutablePath) -ine $serverPath -or @($AllowedEndpointOwners -split '[;,]').Trim() -notcontains $ownerSid) { throw 'BLOCKED:pipe_identity_mismatch' }
        $report.endpoint_identity=@{ endpoint=$Endpoint;owner=$ownerSid;writers=@($pipeWriters | Sort-Object -Unique);server_path=$serverPath;server_sha256=(Sha $serverPath) }
    } finally { $pipe.Dispose() }
    $identity = Get-Content -Raw -LiteralPath $identityPath | ConvertFrom-Json
    if ($identity.image -cne $Image -or $identity.platform -cne 'linux/amd64') { throw 'BLOCKED:image_identity' }
    $manifestPath=Existing-Absolute (Join-Path $bundle 'manifest.json') $false
    $workerPath=Existing-Absolute (Join-Path $bundle 'zen-agent-git-query') $false
    if ((Get-Item -LiteralPath $manifestPath).Length -gt 65536 -or (Get-Item -LiteralPath $identityPath).Length -gt 65536 -or (Get-Item -LiteralPath $workerPath).Length -gt 33554432) { throw 'BLOCKED:artifact_size' }
    $manifest=Get-Content -Raw -LiteralPath $manifestPath | ConvertFrom-Json
    if ($manifest.entry -cne 'zen-agent-git-query' -or $manifest.entry_sha256 -cne ('sha256:'+(Sha $workerPath)) -or $null -ne $manifest.interpreter -or @($manifest.dependencies).Count -ne 0) { throw 'BLOCKED:worker_manifest' }
    $header=[IO.File]::ReadAllBytes($workerPath)
    if ($header.Length -gt 33554432 -or $header.Length -lt 64 -or [Convert]::ToHexString($header[0..6]) -cne '7F454C46020101' -or [BitConverter]::ToUInt16($header,18) -ne 62) { throw 'BLOCKED:worker_static_elf_amd64' }
    $controlRoot=Join-Path $evidenceRoot 'control'; Protect-Directory $controlRoot
    $verifiedCli=Join-Path $controlRoot 'docker.exe'; Copy-Item -LiteralPath $cli -Destination $verifiedCli
    if ((Sha $cli) -cne (Sha $verifiedCli)) { throw 'BLOCKED:cli_copy_identity' }
    $versionText=& $verifiedCli --host $Endpoint version --format '{{json .}}'
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:docker_daemon' }
    $version=$versionText | ConvertFrom-Json
    $fixtureVersion=& $fixtureGit --version
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:fixture_git_version' }
    $liveRoot=Join-Path $evidenceRoot 'live'; Protect-Directory $liveRoot
    $slowBundle=Join-Path $evidenceRoot 'slow-bundle'; Protect-Directory $slowBundle
    $slowSource=Join-Path $repo 'bins/zen-agent-service/tests/support/readonly_git_slow_fixture.rs'
    $sysroot=Join-Path $repo 'target/v0220-m3-linux-sysroot'
    $components=Join-Path $sysroot 'component-files.json'
    if ((Sha $components) -cne 'c4b6559927989ce0f772fadc308a56f2d47dc93fa35bc585be93e3c2fcc12e71') { throw 'BLOCKED:fixed_sysroot_manifest' }
    foreach ($file in (Get-Content -Raw -LiteralPath $components | ConvertFrom-Json)) {
        $component=Join-Path (Join-Path $sysroot 'lib/rustlib/x86_64-unknown-linux-musl') $file.path
        if ((Sha $component) -cne $file.sha256) { throw 'BLOCKED:sysroot_component' }
    }
    # Test-only fixture remains a static Linux ELF. The fixed Windows cross
    # compiler keeps this Windows gate independent of an unrelated WSL startup.
    $compilerIdentity = (& rustc +1.91.1 -Vv) -join "`n"
    if ($LASTEXITCODE -ne 0 -or $compilerIdentity -notmatch 'commit-hash: ed61e7d7e242494fb7057f2657300d9e77bb4fcb' -or $compilerIdentity -notmatch 'host: x86_64-pc-windows-msvc') { throw 'BLOCKED:fixed_cross_compiler' }
    $compilerPath = (& rustup which --toolchain 1.91.1 rustc).Trim()
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:fixed_cross_compiler_path' }
    $linker=Existing-Absolute (Join-Path ([IO.Path]::GetDirectoryName([IO.Path]::GetDirectoryName($compilerPath))) 'lib/rustlib/x86_64-pc-windows-msvc/bin/rust-lld.exe') $false
    & rustc +1.91.1 --edition=2021 --target x86_64-unknown-linux-musl --sysroot $sysroot -C 'target-feature=+crt-static' -C "linker=$linker" -O --crate-name readonly_git_slow_fixture $slowSource -o (Join-Path $slowBundle 'zen-agent-git-query') *> (Join-Path $evidenceRoot 'slow-build.log')
    if ($LASTEXITCODE -ne 0) { throw 'BLOCKED:slow_static_fixture_build' }
    $slowSha=Sha (Join-Path $slowBundle 'zen-agent-git-query')
    [IO.File]::WriteAllText((Join-Path $slowBundle 'manifest.json'),(@{schema_revision='v0.20.0-workload-bundle-v1';platform='linux';entry='zen-agent-git-query';entry_sha256="sha256:$slowSha";interpreter=$null;dependencies=@()} | ConvertTo-Json),[Text.UTF8Encoding]::new($false))
    $variables=@{
        ZEN_AGENT_M2_DOCKER_CLI=$verifiedCli; ZEN_AGENT_M2_CLI_TRUST_ROOT=$controlRoot; ZEN_AGENT_M2_CLI_OWNER=$sid.Value; ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL=$sid.Value;
        ZEN_AGENT_M2_ENDPOINT=$Endpoint; ZEN_AGENT_M2_ENDPOINT_OWNER=$AllowedEndpointOwners; ZEN_AGENT_M2_PIPE_SERVER_PATH=$serverPath; ZEN_AGENT_M2_PIPE_SERVER_SHA256=(Sha $serverPath); ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST=$identityPath;
        ZEN_AGENT_GIT_LIVE_IMAGE=$Image; ZEN_AGENT_GIT_LIVE_BUNDLE=$bundle; ZEN_AGENT_GIT_LIVE_SLOW_BUNDLE=$slowBundle; ZEN_AGENT_GIT_LIVE_ROOT=$liveRoot; ZEN_AGENT_GIT_LIVE_CLI_VERSIONS=(@($version.Client.Version,$version.Server.Version) | Select-Object -Unique) -join ';';
        ZEN_AGENT_TEST_GIT=$fixtureGit; ZEN_AGENT_GIT_LIVE_FIXTURE_SHA256=(Sha $fixtureGit); ZEN_AGENT_GIT_LIVE_OBSERVATION=(Join-Path $evidenceRoot 'observation.json')
    }
    foreach ($name in $variables.Keys) { $savedEnvironment[$name]=[Environment]::GetEnvironmentVariable($name,'Process'); [Environment]::SetEnvironmentVariable($name,$variables[$name],'Process') }
    foreach ($name in @('DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY','DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG','DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS','DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY','http_proxy','https_proxy','all_proxy','no_proxy')) { if (-not $savedEnvironment.ContainsKey($name)) { $savedEnvironment[$name]=[Environment]::GetEnvironmentVariable($name,'Process') }; Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
    $candidate=Candidate-Record
    $report.candidate=$candidate
    $report.image=$Image; $report.engine_version=$version.Server.Version; $report.cli_sha256=Sha $verifiedCli; $report.fixture_git_version=$fixtureVersion; $report.fixture_git_sha256=Sha $fixtureGit
    $report.worker_sha256=Sha $workerPath; $report.manifest_sha256=Sha $manifestPath; $report.image_identity_sha256=Sha $identityPath; $report.slow_worker_sha256=$slowSha; $report.slow_source_sha256=Sha $slowSource
    $report.test_source_sha256=Sha (Join-Path $repo 'bins/zen-agent-service/tests/v0220_readonly_git_product_live.rs'); $report.support_source_sha256=Sha (Join-Path $repo 'bins/zen-agent-service/tests/support/readonly_git_live_support.rs'); $report.runner_sha256=Sha $PSCommandPath
    $report.query_revision='v0.22.0-readonly-git-query-v1'; $report.rust_toolchain='1.91.1'; $report.sysroot_manifest_sha256=Sha $components
    $report.slow_compiler_host='x86_64-pc-windows-msvc'; $report.slow_compiler_identity_sha256=Hash-Text $compilerIdentity
    $report.slow_compiler_sha256=Sha $compilerPath; $report.slow_linker_sha256=Sha $linker
    $report.phase='test_discovery'; $report.status='FAILED'
    Push-Location $repo
    try {
        & cargo +1.91.1 test --config 'profile.test.package.sha2.opt-level=3' -p zen-agent-service --locked --offline -j 1 --test v0220_readonly_git_product_live readonly_git_product_live -- --ignored --exact --list *> (Join-Path $evidenceRoot 'discovery.log')
        if ($LASTEXITCODE -ne 0) { throw 'FAILED:test_discovery_build' }
        $discovery=Get-Content -Raw -LiteralPath (Join-Path $evidenceRoot 'discovery.log')
        if ($discovery -notmatch '(?m)^readonly_git_product_live: test\r?$' -or $discovery -notmatch '1 test, 0 benchmarks') { throw 'FAILED:nonzero_exact_discovery' }
        $report.discovered_tests=1; $report.phase='product_test'
        & cargo +1.91.1 test --config 'profile.test.package.sha2.opt-level=3' -p zen-agent-service --locked --offline -j 1 --test v0220_readonly_git_product_live readonly_git_product_live -- --ignored --exact --nocapture *> (Join-Path $evidenceRoot 'product.log')
        $testExit=$LASTEXITCODE
    } finally { Pop-Location }
    $report.log_sha256=Sha (Join-Path $evidenceRoot 'product.log'); $report.discovery_sha256=Sha (Join-Path $evidenceRoot 'discovery.log')
    if ($testExit -ne 0) { throw "FAILED:product_test:$testExit" }
    $observationPath=Join-Path $evidenceRoot 'observation.json'
    $observation=Get-Content -Raw -LiteralPath $observationPath | ConvertFrom-Json
    if ($observation.status -cne 'DEV_PASS' -or $observation.release_ready -ne $false -or @($observation.required_cases).Count -ne 21) { throw 'FAILED:case_discovery' }
    foreach ($case in $observation.required_cases) { if ($null -eq $observation.cases.PSObject.Properties[$case]) { throw "FAILED:missing_case:$case" } }
    $requiredCases=@('status','log','diff_working','diff_staged','show_path','show_commit_filtered','output_budget','input_budget','snapshot_budget','sensitive_path','source_changed','snapshot_changed','workspace_isolation','denied_no_activation','preaudit_no_activation','breaker_closed_admission','cancel','timeout','missing_runtime_hidden','host_unchanged','cleanup')
    foreach ($case in $requiredCases) { if ($null -eq $observation.cases.PSObject.Properties[$case]) { throw "FAILED:missing_independent_case:$case" } }
    $ownedProcesses=@(Get-CimInstance Win32_Process -Filter "Name='docker.exe'" | Where-Object { $_.ExecutablePath -ieq $verifiedCli })
    $report.owned_host_control_processes=$ownedProcesses.Count
    if ($ownedProcesses.Count -ne 0) { throw 'FAILED:host_control_process_residue' }
    $after=Candidate-Record
    if ($after.head -cne $candidate.head -or $after.dirty_digest -cne $candidate.dirty_digest) { throw 'FAILED:candidate_changed_during_test' }
    if ((Get-Item -LiteralPath (Join-Path $evidenceRoot 'product.log')).Length -gt 1048576) { throw 'FAILED:log_budget' }
    $report.observation_sha256=Sha $observationPath; $report.observation=$observation; $report.status='DEV_PASS'; $report.phase='complete'; $exitCode=0
} catch {
    $report.reason=$_.Exception.Message
    Write-Output "$($report.status): $($report.reason)"
} finally {
    foreach ($name in $savedEnvironment.Keys) {
        if ($null -eq $savedEnvironment[$name]) { Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue }
        else { [Environment]::SetEnvironmentVariable($name,$savedEnvironment[$name],'Process') }
    }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'evidence.json'),($report | ConvertTo-Json -Depth 20),[Text.UTF8Encoding]::new($false))
}
if (Test-Path -LiteralPath (Join-Path $evidenceRoot 'product.log')) { Get-Content -LiteralPath (Join-Path $evidenceRoot 'product.log') -Tail 28 }
Write-Output "$($report.status): release_ready=false; evidence=$evidenceRoot"
exit $exitCode
