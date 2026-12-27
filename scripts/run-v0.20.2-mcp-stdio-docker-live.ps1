[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$DockerCliPath,
    [Parameter(Mandatory)][string]$Endpoint,
    [Parameter(Mandatory)][string]$PipeServerPath,
    [Parameter(Mandatory)][string]$AllowedEndpointOwners,
    [Parameter(Mandatory)][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$Image,
    [Parameter(Mandatory)][string]$ImageIdentityManifest,
    [Parameter(Mandatory)][string]$FixtureBinary,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [switch]$WriteTest
)
Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$evidenceRoot = [IO.Path]::GetFullPath($EvidenceDirectory)
if (-not $evidenceRoot.StartsWith($repo + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'evidence directory must be within this workspace'
}
if (Test-Path -LiteralPath $evidenceRoot) { throw 'use a fresh isolated evidence directory' }
$sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
function Protect-Directory([string]$Path) {
    New-Item -ItemType Directory -Path $Path | Out-Null
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetAccessRuleProtection($true, $false)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
        $sid, 'FullControl', 'ContainerInherit, ObjectInherit', 'None', 'Allow'
    )
    [void]$security.AddAccessRule($rule)
    [IO.FileSystemAclExtensions]::SetAccessControl([IO.DirectoryInfo]::new($Path), $security)
    $actual = [IO.FileSystemAclExtensions]::GetAccessControl([IO.DirectoryInfo]::new($Path))
    if (-not $actual.AreAccessRulesProtected -or $actual.GetOwner([Security.Principal.SecurityIdentifier]).Value -cne $sid.Value) {
        throw 'service directory authority mismatch'
    }
}
Protect-Directory $evidenceRoot
$controlRoot = Join-Path $evidenceRoot 'control'
Protect-Directory $controlRoot
$verifiedCli = Join-Path $controlRoot 'docker.exe'
Copy-Item -LiteralPath $DockerCliPath -Destination $verifiedCli
if ((Get-FileHash -LiteralPath $DockerCliPath).Hash -cne (Get-FileHash -LiteralPath $verifiedCli).Hash) {
    throw 'Docker CLI copy identity mismatch'
}
$liveRoot = Join-Path $evidenceRoot 'workspace'
Protect-Directory $liveRoot
$identity = Get-Content -Raw -LiteralPath $ImageIdentityManifest | ConvertFrom-Json
if ($identity.image -cne $Image) { throw 'image identity mismatch' }
$versionText = & $verifiedCli --host $Endpoint version --format '{{json .}}'
if ($LASTEXITCODE -ne 0) { throw 'Docker daemon unavailable' }
$version = $versionText | ConvertFrom-Json
$env:ZEN_AGENT_M2_DOCKER_CLI = $verifiedCli
$env:ZEN_AGENT_M2_CLI_TRUST_ROOT = $controlRoot
$env:ZEN_AGENT_M2_CLI_OWNER = $sid.Value
$env:ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL = $sid.Value
$env:ZEN_AGENT_M2_ENDPOINT = $Endpoint
$env:ZEN_AGENT_M2_ENDPOINT_OWNER = $AllowedEndpointOwners
$env:ZEN_AGENT_M2_PIPE_SERVER_PATH = [IO.Path]::GetFullPath($PipeServerPath)
$env:ZEN_AGENT_M2_PIPE_SERVER_SHA256 = (Get-FileHash -LiteralPath $PipeServerPath).Hash.ToLowerInvariant()
$env:ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST = [IO.Path]::GetFullPath($ImageIdentityManifest)
$env:ZEN_AGENT_M6_IMAGE = $Image
$env:ZEN_AGENT_M6_WORKLOAD = [IO.Path]::GetFullPath($FixtureBinary)
$env:ZEN_AGENT_M6_LIVE_ROOT = $liveRoot
$env:ZEN_AGENT_M6_CLI_VERSIONS = (@($version.Client.Version, $version.Server.Version) | Select-Object -Unique) -join ';'
foreach ($name in @('DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY','DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG','DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS','DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY','http_proxy','https_proxy','all_proxy','no_proxy')) {
    Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
}
$testName = if ($WriteTest) { 'mcp_stdio_docker_write_product_live' } else { 'mcp_stdio_docker_product_live' }
Push-Location $repo
try {
    # Production control calls repeatedly hash the CLI and pipe-server binaries.
    # Optimize the hash implementation in this debug test; retain every identity check.
    & cargo test --config 'profile.test.package.sha2.opt-level=3' -p zen-agent-service --test v0200_m6_product_approval_live $testName -- --ignored --exact --nocapture *> (Join-Path $evidenceRoot 'product.log')
    $testExitCode = $LASTEXITCODE
    if ($testExitCode -eq 0 -and -not (Select-String -LiteralPath (Join-Path $evidenceRoot 'product.log') -SimpleMatch 'test result: ok. 1 passed' -Quiet)) {
        $testExitCode = 1
    }
} finally { Pop-Location }
$report = [ordered]@{
    schema_revision = 'mcp-stdio-docker-development-v1'
    test_name = $testName
    status = if ($testExitCode -eq 0) { 'DEV_PASS' } else { 'FAILED' }
    release_ready = $false
    image = $Image
    engine_version = $version.Server.Version
    candidate_head = (& git -C $repo rev-parse HEAD)
    tracked_changes_present = -not [string]::IsNullOrWhiteSpace((& git -C $repo status --porcelain --untracked-files=normal) -join "`n")
    fixture_source_sha256 = (Get-FileHash -LiteralPath (Join-Path $repo 'packaging/sandbox/v0.20.2/mcp-live-fixture.rs')).Hash.ToLowerInvariant()
    product_test_source_sha256 = (Get-FileHash -LiteralPath (Join-Path $repo 'bins/zen-agent-service/tests/v0200_m6_product_approval_live.rs')).Hash.ToLowerInvariant()
    fixture_sha256 = (Get-FileHash -LiteralPath $FixtureBinary).Hash.ToLowerInvariant()
    identity_sha256 = (Get-FileHash -LiteralPath $ImageIdentityManifest).Hash.ToLowerInvariant()
    log_sha256 = (Get-FileHash -LiteralPath (Join-Path $evidenceRoot 'product.log')).Hash.ToLowerInvariant()
    route = 'grpc_session_scoped_approval_coordinator_docker_mcp'
}
[IO.File]::WriteAllText((Join-Path $evidenceRoot 'evidence.json'), ($report | ConvertTo-Json), [Text.UTF8Encoding]::new($false))
Get-Content -LiteralPath (Join-Path $evidenceRoot 'product.log') -Tail 35
exit $testExitCode
