param(
    [ValidateSet('InventoryContract', 'CandidateFreeze', 'ProviderContinuity', 'OrderedController', 'TemplateContract', 'GeneratorContract', 'All')]
    [string]$Case = 'InventoryContract'
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repoRoot = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$inventoryPath = Join-Path $PSScriptRoot 'fixtures/v0192-m6-qualification-inputs.json'
$commonPath = Join-Path $PSScriptRoot 'v0192-m6-qualification-common.ps1'
$freezePath = Join-Path $PSScriptRoot 'freeze-v0.19.2-m6-candidate.ps1'
$controllerPath = Join-Path $PSScriptRoot 'run-v0.19.2-m6-qualification.ps1'
$validatorPath = Join-Path $PSScriptRoot 'validate-v0.19.2-m6-qualification.ps1'

if (-not (Test-Path -LiteralPath $commonPath -PathType Leaf)) { throw 'v0192-m6.qualification.common_helper_missing' }
. $commonPath

if ($Case -in @('CandidateFreeze', 'ProviderContinuity') -and -not (Test-Path -LiteralPath $freezePath -PathType Leaf)) {
    throw 'v0192-m6.qualification.freeze_helper_missing'
}
if ($Case -eq 'CandidateFreeze') {
    $result = @(& pwsh -NoProfile -File $freezePath -RunId 'm6-negative-freeze' -ExpectedSourceSha ('0' * 40) 2>&1)
    if ($LASTEXITCODE -eq 0 -or @($result | Where-Object { $_ -eq 'BLOCKED' }).Count -ne 1) {
        throw "v0192-m6.qualification.freeze_negative_failed:$($result -join ' ')"
    }
    Write-Output 'v0.19.2 M6 candidate freeze contract status=PASS'
    exit 0
}
if ($Case -eq 'OrderedController' -and -not (Test-Path -LiteralPath $controllerPath -PathType Leaf)) {
    throw 'v0192-m6.qualification.controller_missing'
}
if ($Case -in @('ProviderContinuity', 'All') -and -not (Test-Path -LiteralPath $validatorPath -PathType Leaf)) {
    throw 'v0192-m6.qualification.validator_missing'
}
if ($Case -eq 'ProviderContinuity') {
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'test-v0.19.2-m6-provider-continuity-negative.ps1')
    if ($LASTEXITCODE -ne 0) { throw 'v0192-m6.qualification.provider_continuity_failed' }
    exit 0
}
if ($Case -eq 'TemplateContract') {
    $templateRoot = Join-Path $repoRoot 'docs/plans/v0.19.2/templates'
    foreach ($name in @('v0192-m6-candidate-manifest.template.json','v0192-m6-gate-results.template.json','v0192-m6-evidence-index.template.json','v0192-m6-release-decision.template.json')) {
        $text = Get-Content -Raw -LiteralPath (Join-Path $templateRoot $name)
        $null = $text | ConvertFrom-Json
        if ($text -match '(?i)(api_key|authorization|password|secret)') { throw "v0192-m6.template.secret_shape:$name" }
    }
    $guide = Get-Content -Raw -LiteralPath (Join-Path $repoRoot 'docs/plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m6-qualification-operator-guide.md')
    if ($guide -notmatch '不得自动重跑或补样') { throw 'v0192-m6.template.guide_retry_boundary' }
    Write-Output 'v0.19.2 M6 template contract status=PASS'; exit 0
}
if ($Case -eq 'GeneratorContract') {
    & pwsh -NoProfile -File (Join-Path $PSScriptRoot 'test-v0.19.2-m6-release-decision-negative.ps1')
    if ($LASTEXITCODE -ne 0) { throw 'v0192-m6.qualification.generator_contract_failed' }
    exit 0
}
if ($Case -eq 'All') {
    foreach ($name in @('InventoryContract', 'CandidateFreeze', 'ProviderContinuity', 'OrderedController', 'TemplateContract', 'GeneratorContract')) {
        & pwsh -NoProfile -File $PSCommandPath -Case $name
        if ($LASTEXITCODE -ne 0) { throw "v0192-m6.qualification.all_failed:$name" }
    }
    Write-Output 'v0.19.2 M6 qualification negative cases status=PASS'
    exit 0
}
if ($Case -eq 'OrderedController') {
    $root = Join-Path $repoRoot ('target/v0.19.2-m6/controller-negative-' + [guid]::NewGuid().ToString('N'))
    [IO.Directory]::CreateDirectory($root) | Out-Null
    try {
        $manifestPath = Join-Path $root 'candidate-manifest.v1.json'
        $manifest = [ordered]@{ status='PASS'; candidate_source_sha=('a' * 40); command_inventory=[ordered]@{
            focused=@([ordered]@{id='g1.01';command="Write-Output 'first-out'; [Console]::Error.WriteLine('first-err')"},[ordered]@{id='g1.02';command='exit 7'})
            state=@([ordered]@{id='g2.01';command="throw 'must not execute'"}); package=@([ordered]@{id='g3.01';command="throw 'must not execute'"}); static=@(); serialized=[ordered]@{id='g4.01';command="throw 'must not execute'"}; artifacts=@([ordered]@{id='g5.01';command="throw 'must not execute'"})
        }}
        Write-V0192M6CanonicalJson -InputObject $manifest -LiteralPath $manifestPath
        $result = @(& pwsh -NoProfile -File $controllerPath -CandidateManifestPath $manifestPath -OutputRoot $root 2>&1)
        if ($LASTEXITCODE -eq 0 -or @($result | Where-Object { $_ -eq 'BLOCKED' }).Count -ne 1) { throw 'v0192-m6.qualification.controller_terminal_status' }
        $recordPath = Join-Path $root 'gate-results.v1.json'
        if (-not (Test-Path -LiteralPath $recordPath -PathType Leaf)) { throw "v0192-m6.qualification.controller_result_missing:$($result -join ' ')" }
        $record = Get-Content -Raw -LiteralPath $recordPath | ConvertFrom-Json -AsHashtable
        if (($record.results.gate_id -join ',') -cne 'g0.01,g1.01,g1.02,g2.01,g3.01,g4.01,g5.01') { throw 'v0192-m6.qualification.controller_order' }
        if ($record.results[2].exit_code -ne 7 -or $record.results[2].first_outcome -ne 'BLOCKED' -or $record.results[3].final_outcome -ne 'NOT_RUN') { throw 'v0192-m6.qualification.controller_failure_retention' }
        if ((Get-Content -Raw (Join-Path $root 'g1.01.stdout.log')).Trim() -cne 'first-out' -or (Get-Content -Raw (Join-Path $root 'g1.01.stderr.log')).Trim() -cne 'first-err') { throw 'v0192-m6.qualification.controller_log_split' }
        $timeoutRoot = Join-Path $root 'timeout'
        $timeoutManifest = [ordered]@{ status='PASS'; candidate_source_sha=('b' * 40); command_inventory=[ordered]@{
            focused=@([ordered]@{id='g1.01';command='Start-Sleep -Milliseconds 500';timeout_ms=20}); state=@(); package=@(); static=@(); serialized=$null; artifacts=@()
        }}
        $timeoutManifestPath = Join-Path $root 'timeout-manifest.json'
        Write-V0192M6CanonicalJson -InputObject $timeoutManifest -LiteralPath $timeoutManifestPath
        $null = & pwsh -NoProfile -File $controllerPath -CandidateManifestPath $timeoutManifestPath -OutputRoot $timeoutRoot -AllowExplicitRetry 2>&1
        $timeoutRecord = Get-Content -Raw -LiteralPath (Join-Path $timeoutRoot 'gate-results.v1.json') | ConvertFrom-Json -AsHashtable
        if ($timeoutRecord.status -ne 'BLOCKED' -or $timeoutRecord.allow_explicit_retry -ne $true -or $timeoutRecord.results[1].exit_code -ne 124 -or $timeoutRecord.results[1].failure_class -ne 'timeout' -or $timeoutRecord.results[1].attempt_count -ne 1 -or $timeoutRecord.results[1].first_outcome -ne 'BLOCKED') { throw 'v0192-m6.qualification.controller_timeout_contract' }
        $artifactRoot = Join-Path $root 'artifacts'
        $artifactManifest = [ordered]@{ status='PASS'; candidate_source_sha=('c' * 40); command_inventory=[ordered]@{
            focused=@([ordered]@{id='g1.01';command="Write-Output 'focused'"}); state=@(); package=@(); static=@(); serialized=$null; artifacts=@([ordered]@{id='g5.01';command="Write-Output 'artifact-build'"})
        }}
        $artifactManifestPath = Join-Path $root 'artifact-manifest.json'
        Write-V0192M6CanonicalJson -InputObject $artifactManifest -LiteralPath $artifactManifestPath
        $null = & pwsh -NoProfile -File $controllerPath -CandidateManifestPath $artifactManifestPath -OutputRoot $artifactRoot 2>&1
        if ($LASTEXITCODE -ne 0 -or -not (Test-Path -LiteralPath (Join-Path $artifactRoot 'g5.01.stdout.log') -PathType Leaf) -or (Get-Content -Raw (Join-Path $artifactRoot 'g5.01.stdout.log')).Trim() -cne 'artifact-build') { throw 'v0192-m6.qualification.controller_artifact_command' }
        $threadRoot = Join-Path $root 'test-threads'
        $threadManifest = [ordered]@{ status='PASS'; candidate_source_sha=('d' * 40); command_inventory=[ordered]@{
            focused=@([ordered]@{id='g1.01';command="if (`$env:RUST_TEST_THREADS -ne '1' -or `$env:CARGO_INCREMENTAL -ne '0') { exit 23 }"}); state=@(); package=@(); static=@(); serialized=$null; artifacts=@()
        }}
        $threadManifestPath = Join-Path $root 'test-threads-manifest.json'
        Write-V0192M6CanonicalJson -InputObject $threadManifest -LiteralPath $threadManifestPath
        $null = & pwsh -NoProfile -File $controllerPath -CandidateManifestPath $threadManifestPath -OutputRoot $threadRoot 2>&1
        $threadRecord = Get-Content -Raw -LiteralPath (Join-Path $threadRoot 'gate-results.v1.json') | ConvertFrom-Json -AsHashtable
        if ($LASTEXITCODE -ne 0 -or $threadRecord.status -ne 'PASS') { throw 'v0192-m6.qualification.controller_test_threads' }
        Write-Output 'v0.19.2 M6 ordered controller contract status=PASS'; exit 0
    } finally { if (Test-Path $root) { Remove-Item -LiteralPath $root -Recurse -Force } }
}
if ($Case -ne 'InventoryContract') {
    throw "v0192-m6.qualification.case_not_implemented:$Case"
}
if (-not (Test-Path -LiteralPath $inventoryPath -PathType Leaf)) { throw 'v0192-m6.qualification.inventory_missing' }
$targetRoot = [IO.Path]::GetFullPath((Join-Path $repoRoot ('target/v0.19.2-m6/inventory-negative-' + [guid]::NewGuid().ToString('N'))))
$targetPrefix = [IO.Path]::GetFullPath((Join-Path $repoRoot 'target/v0.19.2-m6')).TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
if (-not $targetRoot.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'v0192-m6.qualification.unsafe_target_root'
}

function Copy-Inventory([Collections.IDictionary]$Inventory) {
    return (($Inventory | ConvertTo-Json -Depth 100) | ConvertFrom-Json -AsHashtable)
}
function Expect-Rejection([string]$Label, [scriptblock]$Action) {
    try { & $Action } catch { return }
    throw "v0192-m6.qualification.negative.unexpected_pass:$Label"
}

[IO.Directory]::CreateDirectory($targetRoot) | Out-Null
try {
    Assert-V0192M6CanonicalTextFile -LiteralPath $inventoryPath
    Assert-V0192M6QualificationInputTextFile -LiteralPath (Join-Path $repoRoot 'Cargo.toml')
    $inventory = Get-Content -Raw -LiteralPath $inventoryPath | ConvertFrom-Json -AsHashtable
    $null = Test-V0192M6QualificationInventory -Inventory $inventory
    foreach ($path in $inventory.decision_template_paths) {
        if (-not (Test-Path -LiteralPath (Join-Path $repoRoot $path) -PathType Leaf)) {
            throw "v0192-m6.qualification.template_missing:$path"
        }
    }
    if ((Get-V0192M6M5BoundRevision -Path 'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json' -Inventory $inventory) -cne $inventory.m5_evidence_commit_sha) {
        throw 'v0192-m6.qualification.evidence_revision_binding'
    }
    if ((Get-V0192M6M5BoundRevision -Path 'crates/zen-agent-domain/src/semantic_fold.rs' -Inventory $inventory) -cne $inventory.m5_source_sha) {
        throw 'v0192-m6.qualification.source_revision_binding'
    }

    Expect-Rejection 'missing-package' {
        $candidate = Copy-Inventory $inventory
        $candidate.packages = @($candidate.packages | Select-Object -Skip 1)
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'duplicate-gate' {
        $candidate = Copy-Inventory $inventory
        $candidate.focused_commands[1].id = $candidate.focused_commands[0].id
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'removed-semantic-preflight-target' {
        $candidate = Copy-Inventory $inventory
        ($candidate.focused_commands | Where-Object { $_.id -eq 'g1.23' }).command = 'cargo test -j 1 -p zen-agent-app --test v0192_m5_semantic_preflight_smoke'
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'unordered-gate' {
        $candidate = Copy-Inventory $inventory
        $candidate.focused_commands[0].id = 'g1.99'
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'unrecognized-artifact' {
        $candidate = Copy-Inventory $inventory
        $candidate.artifact_names[3] = 'mcp_stdio_fixture'
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'path-outside-allowlist' {
        $candidate = Copy-Inventory $inventory
        $candidate.qualification_input_paths[0] = 'target/untrusted.json'
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'malformed-sha' {
        $candidate = Copy-Inventory $inventory
        $candidate.m5_source_sha = 'a' * 39
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'unmapped-coverage' {
        $candidate = Copy-Inventory $inventory
        $candidate.coverage_bindings.orphan_checkpoint = 'g9.99'
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'parallel-cargo-command' {
        $candidate = Copy-Inventory $inventory
        $candidate.focused_commands[0].command = $candidate.focused_commands[0].command.Replace('cargo test -j 1', 'cargo test')
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }
    Expect-Rejection 'missing-long-command-budget' {
        $candidate = Copy-Inventory $inventory
        $candidate.package_commands | Where-Object { $_.id -eq 'g3.05' } | ForEach-Object { $_.Remove('timeout_ms') }
        $null = Test-V0192M6QualificationInventory -Inventory $candidate
    }

    $crlfPath = Join-Path $targetRoot 'crlf.json'
    [IO.File]::WriteAllText($crlfPath, "{`r`n}`r`n", [Text.UTF8Encoding]::new($false))
    Expect-Rejection 'crlf-evidence' { Assert-V0192M6CanonicalTextFile -LiteralPath $crlfPath }
    $bomPath = Join-Path $targetRoot 'bom.json'
    [IO.File]::WriteAllText($bomPath, "{}`n", [Text.UTF8Encoding]::new($true))
    Expect-Rejection 'utf8-bom' { Assert-V0192M6CanonicalTextFile -LiteralPath $bomPath }

    $canonicalPath = Join-Path $targetRoot 'canonical.json'
    Write-V0192M6CanonicalJson -InputObject ([ordered]@{ z = 1; a = [ordered]@{ b = $true; a = $false } }) -LiteralPath $canonicalPath
    Assert-V0192M6CanonicalTextFile -LiteralPath $canonicalPath
    $canonicalText = Get-Content -Raw -LiteralPath $canonicalPath
    if ($canonicalText -cne '{"a":{"a":false,"b":true},"z":1}' + "`n") {
        throw 'v0192-m6.qualification.canonical_json_order'
    }
    $stringArrayPath = Join-Path $targetRoot 'string-array.json'
    Write-V0192M6CanonicalJson -InputObject ([ordered]@{
        artifact_names = @('zen-agent-service', 'zen')
        rustc_version = 'rustc 1.91.1 (ed61e7d7e 2025-11-07)'
    }) -LiteralPath $stringArrayPath
    $stringArrayText = Get-Content -Raw -LiteralPath $stringArrayPath
    if ($stringArrayText -cne '{"artifact_names":["zen-agent-service","zen"],"rustc_version":"rustc 1.91.1 (ed61e7d7e 2025-11-07)"}' + "`n") {
        throw "v0192-m6.qualification.canonical_json_string_array:$stringArrayText"
    }
    Expect-Rejection 'malformed-artifact-digest' {
        New-V0192M6GateResult -GateId 'g1.01' -Command 'cargo test -p zen-agent-app' `
            -StartedAt ([datetimeoffset]::UtcNow) -EndedAt ([datetimeoffset]::UtcNow) -ExitCode 0 `
            -FirstOutcome PASS -AttemptCount 1 -FinalOutcome PASS -FailureClass none -ArtifactDigest ('a' * 40)
    }
    $result = New-V0192M6GateResult -GateId 'g1.01' -Command 'cargo test -p zen-agent-app' `
        -StartedAt ([datetimeoffset]'2026-09-04T00:00:00Z') -EndedAt ([datetimeoffset]'2026-09-04T00:00:01Z') -ExitCode 0 `
        -FirstOutcome PASS -AttemptCount 1 -FinalOutcome PASS -FailureClass none -ArtifactDigest ('a' * 64)
    if ($result.gate_id -ne 'g1.01' -or $result.artifact_digest -ne ('a' * 64)) {
        throw 'v0192-m6.qualification.gate_result_shape'
    }
    Write-Output 'v0.19.2 M6 qualification inventory contract status=PASS'
} finally {
    if (Test-Path -LiteralPath $targetRoot) {
        if (-not $targetRoot.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
            throw 'v0192-m6.qualification.cleanup_outside_target'
        }
        Remove-Item -LiteralPath $targetRoot -Recurse -Force -ErrorAction SilentlyContinue
    }
}
