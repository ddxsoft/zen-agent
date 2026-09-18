[CmdletBinding()]
param([ValidateSet('All','Positive','Negative')][string]$Case = 'All')

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$runner = Join-Path $PSScriptRoot 'run-v0.20.0-m6-docker-live.ps1'
$corpus = Join-Path $PSScriptRoot 'fixtures/v0200-m6-approval-count.json'
$contractTarget = Join-Path $repo 'bins/zen-agent-service/tests/v0200_m6_fixture_host.rs'
$root = Join-Path $repo 'target/v0200-m6-t7/runner-contract'
if (-not (Test-Path -LiteralPath $runner -PathType Leaf)) { throw 'm6.runner_contract.runner_missing' }
if (-not (Test-Path -LiteralPath $corpus -PathType Leaf)) { throw 'm6.runner_contract.corpus_missing' }
New-Item -ItemType Directory -Force -Path $root | Out-Null

$image = 'agentos/runner@sha256:' + ('a' * 64)
$head = (git -C $repo rev-parse HEAD).Trim()
$corpusHash = (Get-FileHash -LiteralPath $corpus -Algorithm SHA256).Hash.ToLowerInvariant()
$log = Join-Path $root 'command.log'
[IO.File]::WriteAllText($log, "running 1 test`ntest v0200_m6_product_approval_live ... ok`ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out`n", [Text.UTF8Encoding]::new($false))
$logHash = (Get-FileHash -LiteralPath $log -Algorithm SHA256).Hash.ToLowerInvariant()
$config = Join-Path $root 'service.json'
[IO.File]::WriteAllText($config, '{"sandbox":"contract-double"}', [Text.UTF8Encoding]::new($false))
$configHash = (Get-FileHash -LiteralPath $config -Algorithm SHA256).Hash.ToLowerInvariant()
$artifact = Join-Path $root 'writeback-artifact.txt'
[IO.File]::WriteAllText($artifact, 'approved broker writeback', [Text.UTF8Encoding]::new($false))
$artifactHash = (Get-FileHash -LiteralPath $artifact -Algorithm SHA256).Hash.ToLowerInvariant()
$base = [ordered]@{
    schema_revision = 'v0.20.0-m6-product-observation-v1'
    candidate_sha = $head
    image = $image
    corpus_sha256 = $corpusHash
    config_path = $config
    config_sha256 = $configHash
    mode = 'contract'
    command = [ordered]@{ exit_code = 0; discovered = 1; passed = 1; log_path = $log; log_sha256 = $logHash }
    positive_control = [ordered]@{ discovered = 1; passed = 1 }
    route = [ordered]@{ grpc = $true; client = $true; operator = $true; store = $true; coordinator = $true; docker = $true; production_broker = $true }
    steps = @(
        [ordered]@{ id = 'P1'; family = 'constrained_snapshot_test'; request_ids = @('request-p'); audit_ids = @('audit-p') },
        [ordered]@{ id = 'W1'; family = 'brokered_workspace_write'; request_ids = @('request-w'); audit_ids = @('audit-w') },
        [ordered]@{ id = 'P2'; family = 'constrained_snapshot_test'; request_ids = @(); audit_ids = @() },
        [ordered]@{ id = 'W2'; family = 'brokered_workspace_write'; request_ids = @(); audit_ids = @() }
    )
    writeback = [ordered]@{ candidate_id = 'candidate-w1'; artifact_path = $artifact; artifact_sha256 = $artifactHash; before_sha256 = 'e' * 64; after_sha256 = 'f' * 64; broker_applied = $true }
    residue = [ordered]@{ containers = 0; filesystem_entries = 0 }
    inventory = @(
        [ordered]@{ id = 'm4.docker_matrix'; target = 'zen-agent-app::sandbox_execution::tests::docker_live::docker_coordinator_live_matrix'; selector = 'sandbox_execution::tests::docker_live::docker_coordinator_live_matrix'; mode = 'live'; result = 'NOT_RUN'; maps_to = @(); covered_gates = @('m4.docker_matrix') },
        [ordered]@{ id = 'm5.output_broker'; target = 'zen-agent-app::sandbox_execution::tests::output_broker'; selector = 'sandbox_execution::tests::output_broker'; mode = 'focused'; result = 'NOT_RUN'; maps_to = @(); covered_gates = @('m5.output_broker') },
        [ordered]@{ id = 'm5.legacy_wrapper'; target = 'zen-agent-app::sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate'; selector = 'sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate'; mode = 'shared-case'; result = 'NOT_RUN'; maps_to = @('m4.docker_matrix','m5.output_broker'); covered_gates = @('m5.legacy_wrapper') },
        [ordered]@{ id = 'm6.product'; target = 'zen-agent-service::v0200_m6_product_approval_live'; selector = 'v0200_m6_product_approval_live'; mode = 'contract'; result = 'PASS'; maps_to = @(); covered_gates = @('m6.product_count','m6.real_writeback','m6.zero_residue'); candidate_sha = $head; input_sha256 = $corpusHash; config_sha256 = $configHash; artifact_sha256 = $artifactHash; command_log_sha256 = $logHash; discovered = 1; passed = 1 }
    )
}

function Invoke-Case([string]$Name, [scriptblock]$Mutate, [bool]$ExpectPass, [string]$TargetPath = $contractTarget, [string]$ExpectedReason = '') {
    $observation = $base | ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
    $caseRoot = Join-Path $root $Name
    New-Item -ItemType Directory -Force -Path $caseRoot | Out-Null
    $caseArtifact = Join-Path $caseRoot 'writeback-artifact.txt'
    [IO.File]::WriteAllText($caseArtifact, 'approved broker writeback', [Text.UTF8Encoding]::new($false))
    $observation.writeback.artifact_path = $caseArtifact
    if ($null -ne $Mutate) { & $Mutate $observation }
    $inputPath = Join-Path $root "$Name.json"
    [IO.File]::WriteAllText($inputPath, ($observation | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
    $output = & pwsh -NoProfile -File $runner -Mode Contract -Image $image -EvidenceDirectory "target/v0200-m6-t7/runner-contract/$Name" -Corpus $corpus -ContractObservationPath $inputPath -ContractTargetPath $TargetPath 2>&1
    $exitCode = $LASTEXITCODE
    if ($ExpectPass -and $exitCode -ne 0) { throw "m6.runner_contract.$Name.expected_pass`: $output" }
    if (-not $ExpectPass -and $exitCode -eq 0) { throw "m6.runner_contract.$Name.expected_denial" }
    if ($ExpectedReason) {
        $evidencePath = Join-Path $caseRoot 'evidence.json'
        if (-not (Test-Path -LiteralPath $evidencePath -PathType Leaf)) { throw "m6.runner_contract.$Name.evidence_missing" }
        $evidence = Get-Content -Raw -LiteralPath $evidencePath | ConvertFrom-Json -AsHashtable
        if ($ExpectedReason -cnotin @($evidence.blocked_reasons)) { throw "m6.runner_contract.$Name.reason_missing`: $(@($evidence.blocked_reasons) -join ',')" }
    }
}

if ($Case -in @('All','Positive')) { Invoke-Case 'positive' $null $true }
if ($Case -in @('All','Negative')) {
    Invoke-Case 'missing-target' $null $false (Join-Path $root 'missing-product-live.rs') 'product_target_missing'
    Invoke-Case 'candidate' { param($o) $o.candidate_sha = '0' * 40 } $false
    Invoke-Case 'image' { param($o) $o.image = 'agentos/other@sha256:' + ('a' * 64) } $false
    Invoke-Case 'corpus' { param($o) $o.corpus_sha256 = '0' * 64 } $false
    Invoke-Case 'positive-control' { param($o) $o.positive_control.passed = 0 } $false
    Invoke-Case 'discovery' { param($o) $o.command.discovered = 0 } $false
    Invoke-Case 'count' { param($o) $o.steps[2].request_ids = @('request-extra'); $o.steps[2].audit_ids = @('audit-extra') } $false
    Invoke-Case 'residue' { param($o) $o.residue.containers = 1 } $false
    Invoke-Case 'exit' { param($o) $o.command.exit_code = 1 } $false
    Invoke-Case 'writeback' { param($o) $o.writeback.broker_applied = $false } $false
    Invoke-Case 'writeback-artifact-spoof' { param($o) $o.writeback.artifact_sha256 = 'd' * 64; $o.inventory[3].artifact_sha256 = $o.writeback.artifact_sha256 } $false
    Invoke-Case 'writeback-artifact-substitution' { param($o) $o.writeback.artifact_path = $config; $o.writeback.artifact_sha256 = $configHash; $o.inventory[3].artifact_sha256 = $configHash } $false
    Invoke-Case 'route' { param($o) $o.route.grpc = $false } $false
    Invoke-Case 'duplicate-inventory' { param($o) $o.steps[3].id = 'P2' } $false
    Invoke-Case 'log-hash' { param($o) $o.command.log_sha256 = '0' * 64 } $false
    Invoke-Case 'inventory-duplicate' { param($o) $o.inventory[1].id = 'm4.docker_matrix' } $false
    Invoke-Case 'inventory-incomplete-map' { param($o) $o.inventory[2].maps_to = @('m4.docker_matrix') } $false
    Invoke-Case 'inventory-wrapper-pass' { param($o) $o.inventory[2].result = 'PASS' } $false
    Invoke-Case 'inventory-wrong-mode' { param($o) $o.inventory[3].mode = 'focused' } $false
    Invoke-Case 'inventory-no-writeback' { param($o) $o.inventory[3].covered_gates = @('m6.product_count','m6.zero_residue') } $false
    Invoke-Case 'inventory-candidate' { param($o) $o.inventory[3].candidate_sha = '0' * 40 } $false
    Invoke-Case 'inventory-input' { param($o) $o.inventory[3].input_sha256 = '0' * 64 } $false
    Invoke-Case 'inventory-config' { param($o) $o.inventory[3].config_sha256 = '0' * 64 } $false
    Invoke-Case 'inventory-artifact' { param($o) $o.inventory[3].artifact_sha256 = '0' * 64 } $false
    Invoke-Case 'inventory-log' { param($o) $o.inventory[3].command_log_sha256 = '0' * 64 } $false
    Invoke-Case 'inventory-discovery' { param($o) $o.inventory[3].discovered = 0 } $false
    Invoke-Case 'harness-discovery' {
        param($o)
        $badLog = Join-Path $root 'harness-discovery.log'
        [IO.File]::WriteAllText($badLog, "running 0 tests`ntest result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 1 filtered out`n", [Text.UTF8Encoding]::new($false))
        $o.command.log_path = $badLog
        $o.command.log_sha256 = (Get-FileHash -LiteralPath $badLog -Algorithm SHA256).Hash.ToLowerInvariant()
        $o.inventory[3].command_log_sha256 = $o.command.log_sha256
    } $false
}
Write-Output 'v0.20.0 M6 runner contract: PASS'
