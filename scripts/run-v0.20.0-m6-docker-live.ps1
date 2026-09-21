[CmdletBinding()]
param(
    [ValidateSet('Contract','Live')][string]$Mode = 'Live',
    [Parameter(Mandatory)][ValidatePattern('^[^@\s]+@sha256:[0-9a-f]{64}$')][string]$Image,
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [Parameter(Mandatory)][string]$Corpus,
    [string]$ContractObservationPath,
    [string]$ContractTargetPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$productTarget = Join-Path $repo 'bins/zen-agent-service/tests/v0200_m6_product_approval_live.rs'
$evidenceRoot = [IO.Path]::GetFullPath((Join-Path $repo $EvidenceDirectory))
$targetRoot = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
$corpusPath = if ([IO.Path]::IsPathFullyQualified($Corpus)) {
    [IO.Path]::GetFullPath($Corpus)
} else {
    [IO.Path]::GetFullPath((Join-Path $repo $Corpus))
}
$blocked = [Collections.Generic.List[string]]::new()
$started = [DateTimeOffset]::UtcNow
$head = ''
$tree = ''
$observation = $null

function Require([bool]$Condition, [string]$Reason) {
    if (-not $Condition -and -not $blocked.Contains($Reason)) { $blocked.Add($Reason) }
}

function Sha256([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '0' * 64 }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function ValidDigest([string]$Value) {
    return $Value -cmatch '^[0-9a-f]{64}$' -and $Value -cne ('0' * 64)
}

function Get-RequiredEnvironment([string]$Name) {
    $value = [Environment]::GetEnvironmentVariable($Name)
    if ([string]::IsNullOrWhiteSpace($value)) {
        Require $false "missing_environment:$Name"
        return ''
    }
    return $value
}

function Set-ProtectedServiceDirectoryAcl(
    [string]$Path,
    [Security.Principal.SecurityIdentifier]$Sid
) {
    $security = [Security.AccessControl.DirectorySecurity]::new()
    $security.SetAccessRuleProtection($true, $false)
    $rule = [Security.AccessControl.FileSystemAccessRule]::new(
        $Sid,
        [Security.AccessControl.FileSystemRights]::FullControl,
        [Security.AccessControl.InheritanceFlags]'ContainerInherit, ObjectInherit',
        [Security.AccessControl.PropagationFlags]::None,
        [Security.AccessControl.AccessControlType]::Allow
    )
    [void]$security.AddAccessRule($rule)
    $directory = [IO.DirectoryInfo]::new($Path)
    [IO.FileSystemAclExtensions]::SetAccessControl($directory, $security)
}

function Validate-HarnessLog($command) {
    $path = [string]$command.log_path
    if (-not (Test-Path -LiteralPath $path -PathType Leaf)) {
        Require $false 'command_log_missing'
        return
    }
    if ((Get-Item -LiteralPath $path).Length -gt 1MB) {
        Require $false 'command_log_unbounded'
        return
    }
    $log = Get-Content -Raw -LiteralPath $path
    $discovery = [regex]::Matches($log, '(?m)^running ([0-9]+) tests?\s*$')
    $result = [regex]::Matches($log, '(?m)^test result: ok\. ([0-9]+) passed;')
    Require ($discovery.Count -eq 1 -and $result.Count -eq 1) 'harness_result_missing_or_ambiguous'
    if ($discovery.Count -eq 1 -and $result.Count -eq 1) {
        Require ([int]$discovery[0].Groups[1].Value -eq [int]$command.discovered -and [int]$command.discovered -gt 0) 'harness_discovery_mismatch'
        Require ([int]$result[0].Groups[1].Value -eq [int]$command.passed -and [int]$command.passed -gt 0) 'harness_pass_mismatch'
    }
}

function Validate-Inventory($entries, $observation, [string]$corpusHash, [string]$expectedHead) {
    $expected = @(
        @{ id = 'm4.docker_matrix'; target = 'zen-agent-app::sandbox_execution::tests::docker_live::docker_coordinator_live_matrix'; selector = 'sandbox_execution::tests::docker_live::docker_coordinator_live_matrix'; mode = 'live'; result = 'NOT_RUN'; maps_to = @(); gates = @('m4.docker_matrix') },
        @{ id = 'm5.output_broker'; target = 'zen-agent-app::sandbox_execution::tests::output_broker'; selector = 'sandbox_execution::tests::output_broker'; mode = 'focused'; result = 'NOT_RUN'; maps_to = @(); gates = @('m5.output_broker') },
        @{ id = 'm5.legacy_wrapper'; target = 'zen-agent-app::sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate'; selector = 'sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate'; mode = 'shared-case'; result = 'NOT_RUN'; maps_to = @('m4.docker_matrix','m5.output_broker'); gates = @('m5.legacy_wrapper') },
        @{ id = 'm6.product'; target = 'zen-agent-service::v0200_m6_product_approval_live'; selector = 'v0200_m6_product_approval_live'; mode = $Mode.ToLowerInvariant(); result = 'PASS'; maps_to = @(); gates = @('m6.product_count','m6.real_writeback','m6.zero_residue') }
    )
    Require (@($entries).Count -eq $expected.Count) 'inventory_size'
    $seen = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($item in @($entries)) {
        Require ($seen.Add([string]$item.id)) 'inventory_duplicate'
    }
    foreach ($spec in $expected) {
        $matches = @($entries | Where-Object { $_.id -ceq $spec.id })
        Require ($matches.Count -eq 1) "inventory_identity_$($spec.id)"
        if ($matches.Count -ne 1) { continue }
        $entry = $matches[0]
        foreach ($field in @('target','selector','mode','result')) {
            Require ($entry[$field] -ceq $spec[$field]) "inventory_${field}_$($spec.id)"
        }
        Require ((@($entry.maps_to) -join ',') -ceq (@($spec.maps_to) -join ',')) "inventory_mapping_$($spec.id)"
        Require ((@($entry.covered_gates) -join ',') -ceq (@($spec.gates) -join ',')) "inventory_gates_$($spec.id)"
        if ($spec.id -ceq 'm6.product') {
            Require ($entry.candidate_sha -ceq $expectedHead) 'inventory_candidate_identity'
            Require ($entry.input_sha256 -ceq $corpusHash) 'inventory_input_identity'
            Require ($entry.config_sha256 -ceq $observation.config_sha256) 'inventory_config_identity'
            Require ($entry.artifact_sha256 -ceq $observation.writeback.artifact_sha256) 'inventory_artifact_identity'
            Require ($entry.command_log_sha256 -ceq $observation.command.log_sha256) 'inventory_command_log_identity'
            Require ([int]$entry.discovered -eq [int]$observation.command.discovered -and [int]$entry.discovered -gt 0) 'inventory_discovery'
            Require ([int]$entry.passed -eq [int]$observation.command.passed -and [int]$entry.passed -gt 0) 'inventory_pass'
        }
    }
}

function Validate-Observation($o, $corpus, [string]$corpusHash, [string]$expectedHead) {
    Require ($null -ne $o) 'observation_missing'
    if ($null -eq $o) { return }
    Require ($o.schema_revision -ceq 'v0.20.0-m6-product-observation-v1') 'observation_schema'
    Require ($o.candidate_sha -ceq $expectedHead) 'candidate_identity'
    Require ($o.image -ceq $Image) 'image_identity'
    Require ($o.corpus_sha256 -ceq $corpusHash) 'corpus_identity'
    Require (ValidDigest ([string]$o.config_sha256)) 'config_identity'
    Require ($o.config_sha256 -ceq (Sha256 ([string]$o.config_path))) 'config_file_hash'
    Require ($o.mode -ceq $Mode.ToLowerInvariant()) 'execution_mode'
    Require ([int]$o.command.exit_code -eq 0) 'command_exit'
    Require ([int]$o.command.discovered -gt 0) 'nonzero_discovery'
    Require ([int]$o.command.passed -gt 0) 'nonzero_pass'
    Require ($o.command.log_sha256 -ceq (Sha256 ([string]$o.command.log_path))) 'command_log_hash'
    Validate-HarnessLog $o.command
    Require ([int]$o.positive_control.discovered -gt 0 -and [int]$o.positive_control.passed -gt 0) 'positive_control'
    foreach ($route in @('grpc','client','operator','store','coordinator','docker','production_broker')) {
        Require ($o.route[$route] -eq $true) "route_$route"
    }
    Require (@($o.steps).Count -eq 4) 'step_inventory'
    $requestIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $auditIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    $stepIds = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
    foreach ($expected in @($corpus.steps)) {
        $matching = @($o.steps | Where-Object { $_.id -ceq $expected.id })
        Require ($matching.Count -eq 1) "step_identity_$($expected.id)"
        if ($matching.Count -ne 1) { continue }
        $step = $matching[0]
        [void]$stepIds.Add([string]$step.id)
        Require ($step.family -ceq $expected.family) "step_family_$($expected.id)"
        $requests = @($step.request_ids)
        $audits = @($step.audit_ids)
        Require ($requests.Count -eq $audits.Count) "step_pairing_$($expected.id)"
        Require ($requests.Count -eq [int]$expected.expected_new_approvals) "approval_count_$($expected.id)"
        for ($i = 0; $i -lt [Math]::Min($requests.Count, $audits.Count); $i++) {
            $requestId = [string]$requests[$i]
            $auditId = [string]$audits[$i]
            Require (-not [string]::IsNullOrWhiteSpace($requestId)) 'request_id_missing'
            Require (-not [string]::IsNullOrWhiteSpace($auditId)) 'audit_id_missing'
            Require ($requestIds.Add($requestId)) 'duplicate_request_id'
            Require ($auditIds.Add($auditId)) 'duplicate_audit_id'
        }
    }
    Require ($stepIds.Count -eq 4) 'duplicate_or_extra_step'
    Require (-not [string]::IsNullOrWhiteSpace([string]$o.writeback.candidate_id)) 'writeback_candidate_missing'
    Require (ValidDigest ([string]$o.writeback.artifact_sha256)) 'writeback_artifact_missing'
    $artifactPath = [string]$o.writeback.artifact_path
    $artifactInsideEvidence = $false
    if ([IO.Path]::IsPathFullyQualified($artifactPath)) {
        $artifactFullPath = [IO.Path]::GetFullPath($artifactPath)
        $evidencePrefix = $evidenceRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
        $artifactInsideEvidence = $artifactFullPath.StartsWith($evidencePrefix, [StringComparison]::OrdinalIgnoreCase)
    }
    Require $artifactInsideEvidence 'writeback_artifact_outside_evidence'
    Require ($o.writeback.artifact_sha256 -ceq (Sha256 ([string]$o.writeback.artifact_path))) 'writeback_artifact_hash'
    Require (ValidDigest ([string]$o.writeback.before_sha256)) 'writeback_preimage_missing'
    Require (ValidDigest ([string]$o.writeback.after_sha256)) 'writeback_result_missing'
    Require ($o.writeback.before_sha256 -cne $o.writeback.after_sha256) 'writeback_no_delta'
    Require ($o.writeback.broker_applied -eq $true) 'production_writeback_missing'
    Require ([int]$o.residue.containers -eq 0 -and [int]$o.residue.filesystem_entries -eq 0) 'nonzero_residue'
    Validate-Inventory $o.inventory $o $corpusHash $expectedHead
}

try {
    if ($Mode -eq 'Live' -and -not [string]::IsNullOrWhiteSpace($ContractTargetPath)) {
        throw 'contract target override is forbidden in Live mode'
    }
    if ($Mode -eq 'Contract' -and -not [string]::IsNullOrWhiteSpace($ContractTargetPath)) {
        $productTarget = [IO.Path]::GetFullPath($ContractTargetPath)
    }
    Require (Test-Path -LiteralPath $productTarget -PathType Leaf) 'product_target_missing'
    if ($Mode -eq 'Live' -and -not (Test-Path -LiteralPath $productTarget -PathType Leaf)) {
        throw 'product target missing'
    }
    $targetPrefix = $targetRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $evidenceRoot.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'evidence directory must be below repository target'
    }
    if (-not (Test-Path -LiteralPath $corpusPath -PathType Leaf)) { throw 'approval count corpus missing' }
    $corpusData = Get-Content -Raw -LiteralPath $corpusPath | ConvertFrom-Json -AsHashtable
    Require ($corpusData.schema_revision -ceq 'v0.20.0-m6-approval-count-v1') 'corpus_schema'
    Require ($corpusData.workspace_id -ceq 'workspace-m6-count' -and $corpusData.session_id -ceq 'session-m6-count') 'corpus_scope'
    Require ((@($corpusData.steps | ForEach-Object { $_.id }) -join ',') -ceq 'P1,W1,P2,W2') 'corpus_steps'
    $corpusHash = Sha256 $corpusPath
    $head = (git -C $repo rev-parse HEAD).Trim()
    $tree = (git -C $repo rev-parse 'HEAD^{tree}').Trim()
    New-Item -ItemType Directory -Force -Path $evidenceRoot | Out-Null

    if ($Mode -eq 'Contract') {
        if ([string]::IsNullOrWhiteSpace($ContractObservationPath)) { throw 'contract observation missing' }
        $observationPath = if ([IO.Path]::IsPathFullyQualified($ContractObservationPath)) {
            [IO.Path]::GetFullPath($ContractObservationPath)
        } else {
            [IO.Path]::GetFullPath((Join-Path $repo $ContractObservationPath))
        }
        $observation = Get-Content -Raw -LiteralPath $observationPath | ConvertFrom-Json -AsHashtable
    } else {
        if (-not [string]::IsNullOrWhiteSpace($ContractObservationPath)) { throw 'contract observation is forbidden in Live mode' }
        Require (@(git -C $repo status --porcelain).Count -eq 0) 'dirty_candidate'
        $observationPath = Join-Path $evidenceRoot 'product-observation.json'
        $stdoutPath = Join-Path $evidenceRoot 'stdout.log'
        $stderrPath = Join-Path $evidenceRoot 'stderr.log'
        $liveRoot = Join-Path $evidenceRoot 'live-root'
        $probePath = Join-Path $evidenceRoot 'constrained-tool'
        $dockerCli = Get-RequiredEnvironment 'ZEN_AGENT_M2_DOCKER_CLI'
        $cliTrustRoot = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_TRUST_ROOT'
        $cliOwners = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_OWNER'
        $cliWriters = Get-RequiredEnvironment 'ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL'
        $endpoint = Get-RequiredEnvironment 'ZEN_AGENT_M2_ENDPOINT'
        $endpointOwners = Get-RequiredEnvironment 'ZEN_AGENT_M2_ENDPOINT_OWNER'
        $pipeServer = Get-RequiredEnvironment 'ZEN_AGENT_M2_PIPE_SERVER_PATH'
        $pipeServerHash = Get-RequiredEnvironment 'ZEN_AGENT_M2_PIPE_SERVER_SHA256'
        $identityManifest = Get-RequiredEnvironment 'ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST'
        if ($blocked.Count -eq 0) {
            New-Item -ItemType Directory -Force -Path $liveRoot | Out-Null
            $sid = [Security.Principal.WindowsIdentity]::GetCurrent().User
            Set-ProtectedServiceDirectoryAcl -Path $evidenceRoot -Sid $sid
            Set-ProtectedServiceDirectoryAcl -Path $liveRoot -Sid $sid
            $dockerIdentityText = & $dockerCli '--host' $endpoint 'version' '--format' '{{json .}}' 2>&1
            if ($LASTEXITCODE -ne 0) { Require $false 'docker_daemon_unavailable' }
            else {
                $dockerIdentity = ($dockerIdentityText -join "`n") | ConvertFrom-Json
                $cliVersions = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
                if (-not [string]::IsNullOrWhiteSpace([string]$dockerIdentity.Client.Version)) {
                    [void]$cliVersions.Add([string]$dockerIdentity.Client.Version)
                }
                if (-not [string]::IsNullOrWhiteSpace([string]$dockerIdentity.Server.Version)) {
                    [void]$cliVersions.Add([string]$dockerIdentity.Server.Version)
                }
                $env:ZEN_AGENT_M6_CLI_VERSIONS = (@($cliVersions) -join ';')
            }
            $rustc = Get-Command rustc -ErrorAction Stop
            & $rustc.Source '+1.91.1' '--edition' '2021' '--target' 'x86_64-unknown-linux-musl' '-C' 'linker=rust-lld' '-C' 'target-feature=+crt-static' '-C' 'opt-level=2' '-C' 'strip=symbols' (Join-Path $repo 'packaging/sandbox/v0.20.0/live-probe.rs') '-o' $probePath
            if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath $probePath -PathType Leaf)) { Require $false 'live_probe_build_failed' }
            $env:ZEN_AGENT_M6_WORKLOAD = [IO.Path]::GetFullPath($probePath)
            $env:ZEN_AGENT_M6_LIVE_ROOT = $liveRoot
            $env:ZEN_AGENT_M6_PRODUCT_EVIDENCE_PATH = $observationPath
            $env:ZEN_AGENT_M6_IMAGE = $Image
            $env:ZEN_AGENT_M6_CORPUS = $corpusPath
            $env:ZEN_AGENT_M2_DOCKER_CLI = $dockerCli
            $env:ZEN_AGENT_M2_CLI_TRUST_ROOT = $cliTrustRoot
            $env:ZEN_AGENT_M2_CLI_OWNER = $cliOwners
            $env:ZEN_AGENT_M2_CLI_WRITE_PRINCIPAL = $cliWriters
            $env:ZEN_AGENT_M2_ENDPOINT = $endpoint
            $env:ZEN_AGENT_M2_ENDPOINT_OWNER = $endpointOwners
            $env:ZEN_AGENT_M2_PIPE_SERVER_PATH = $pipeServer
            $env:ZEN_AGENT_M2_PIPE_SERVER_SHA256 = $pipeServerHash
            $env:ZEN_AGENT_M2_IMAGE_IDENTITY_MANIFEST = [IO.Path]::GetFullPath($identityManifest)
            foreach ($name in @(
                'DOCKER_HOST','DOCKER_CONTEXT','DOCKER_CONFIG','DOCKER_CERT_PATH','DOCKER_TLS_VERIFY',
                'DOCKER_API_VERSION','DOCKER_CLI_PLUGIN_EXTRA_DIRS','DOCKER_AUTH_CONFIG',
                'DOCKER_CONTENT_TRUST','DOCKER_CONTENT_TRUST_SERVER','DOCKER_CUSTOM_HEADERS',
                'DOCKER_DEFAULT_PLATFORM','HTTP_PROXY','HTTPS_PROXY','ALL_PROXY','NO_PROXY',
                'http_proxy','https_proxy','all_proxy','no_proxy'
            )) {
                Remove-Item -LiteralPath "Env:$name" -ErrorAction SilentlyContinue
            }
            Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
            $env:CARGO_TARGET_DIR = Join-Path $repo 'target'
            $env:CARGO_BUILD_JOBS = '1'
        }
        $cargo = (Get-Command cargo -ErrorAction Stop).Source
        $arguments = @('test','-j','1','-p','zen-agent-service','--test','v0200_m6_product_approval_live','--','--ignored','--exact','--nocapture')
        $process = Start-Process -FilePath $cargo -ArgumentList $arguments -WorkingDirectory $repo -WindowStyle Hidden -Wait -PassThru -RedirectStandardOutput $stdoutPath -RedirectStandardError $stderrPath
        Require ($process.ExitCode -eq 0) 'product_test_exit'
        Require (Test-Path -LiteralPath $observationPath -PathType Leaf) 'product_observation_missing'
        if (Test-Path -LiteralPath $observationPath -PathType Leaf) {
            $observation = Get-Content -Raw -LiteralPath $observationPath | ConvertFrom-Json -AsHashtable
            $observation.command.exit_code = $process.ExitCode
            $observation.command.log_path = $stdoutPath
            $observation.command.log_sha256 = Sha256 $stdoutPath
            foreach ($entry in @($observation.inventory)) {
                if ($entry.id -ceq 'm6.product') {
                    $entry.command_log_sha256 = $observation.command.log_sha256
                }
            }
        }
    }
    Validate-Observation $observation $corpusData $corpusHash $head
} catch {
    Require $false ("runner_error:$($_.InvocationInfo.ScriptLineNumber):" + ($_.Exception.Message -replace '[\r\n\x00-\x1f]', '_'))
}

$status = if ($blocked.Count -eq 0) { 'PASS' } else { 'M6_DOCKER_GATE_PENDING' }
$evidence = [ordered]@{
    schema_revision = 'v0.20.0-m6-runner-evidence-v1'
    status = $status
    mode = $Mode.ToLowerInvariant()
    candidate = [ordered]@{ sha = $head; tree = $tree }
    image = $Image
    corpus_sha256 = Sha256 $corpusPath
    observation_sha256 = if ($null -ne $observation -and (Test-Path -LiteralPath $observationPath -PathType Leaf)) { Sha256 $observationPath } else { '0' * 64 }
    inventory = if ($null -ne $observation) { @($observation.inventory) } else { @() }
    blocked_reasons = @($blocked)
    started_at = $started.ToString('o')
    finished_at = [DateTimeOffset]::UtcNow.ToString('o')
}
if (Test-Path -LiteralPath $evidenceRoot -PathType Container) {
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'evidence.json'), ($evidence | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
}
Write-Output "v0.20.0 M6 Docker runner status=$status"
if ($blocked.Count -ne 0) { Write-Output "blocked_reasons=$($blocked -join ',')" }
if ($status -ne 'PASS') { exit 2 }
