Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$script:V0192M6RequiredInventoryFields = @(
    'schema_revision', 'workspace_version', 'packages', 'focused_commands', 'state_commands',
    'package_commands', 'static_commands', 'serialized_command', 'artifact_names', 'artifact_commands',
    'qualification_input_paths', 'decision_template_paths', 'm5_source_sha',
    'm5_evidence_commit_sha', 'm5_bound_paths'
)
$script:V0192M6Packages = @(
    'zen-agent-service', 'zen-agent-adapters', 'zen-agent-domain', 'zen-agent-ports',
    'zen-agent-app', 'zen-agent-channel-composition', 'zen-agent-core', 'zen-agent-llm-bridge',
    'zen-agent-proto', 'zen-agent-channeld', 'zen-agent-client', 'zen-agent-cli',
    'zen-agent-presentation', 'zen-agent-tui', 'zen-agent-tui-app', 'zen-agent-acp'
)
$script:V0192M6ArtifactNames = @('zen-agent-service', 'zen', 'zen-agent-channeld', 'zen-agent-acp')
$script:V0192M6LongCommandBudgets = [ordered]@{
    'g3.01' = 1800000
    'g3.05' = 3600000
    'g3.15' = 1800000
    'g3.18' = 1800000
    'g4.01' = 10800000
    'g5.01' = 2700000
}
$script:V0192M6FocusedCommands = @(
    'cargo test -p zen-agent-app --test v0192_m1_recall_characterization_smoke',
    'cargo test -p zen-agent-app --test v0192_m2_knowledge_identity_smoke',
    'cargo test -p zen-agent-app --test v0192_m2_recall_quality_corpus',
    'cargo test -p zen-agent-app --test v0192_m2_recall_scoring_smoke',
    'cargo test -p zen-agent-app --test v0192_m2_recall_rollout_smoke',
    'cargo test -p zen-agent-app --test v0192_m3_calibrated_estimate_smoke',
    'cargo test -p zen-agent-app --test v0192_m3_calibration_characterization_smoke',
    'cargo test -p zen-agent-app --test v0192_m3_calibration_replay',
    'cargo test -p zen-agent-domain --test v0192_m4_context_evidence_contract',
    'cargo test -p zen-agent-domain --test v0192_m4_context_evidence_wire_smoke',
    'cargo test -p zen-agent-app --test v0192_m4_context_evidence_runtime_smoke',
    'cargo test -p zen-agent-app --test v0192_m4_context_evidence_snapshot_smoke',
    'cargo test -p zen-agent-service --test v0192_m4_context_evidence_grpc_smoke',
    'cargo test -p zen-agent-client --test v0192_m4_context_evidence_client_smoke',
    'cargo test -p zen-agent-cli --test v0192_m4_context_evidence_cli_smoke',
    'cargo test -p zen-agent-domain --test v0192_m5_semantic_fold_contract',
    'cargo test -p zen-agent-domain --test v0192_m5_semantic_breaker_contract',
    'cargo test -p zen-agent-core --test v0192_m5_semantic_fold_profile_smoke',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_config_smoke',
    'cargo test -p zen-agent-app --lib session::workflow::semantic_fold::',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_runtime_smoke',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_assembler_smoke',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_evidence_smoke',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke',
    'cargo test -p zen-agent-app --test v0192_m6_runtime_defaults_smoke',
    'cargo test -p zen-agent-app --test v0192_m6_integrated_qualification_smoke'
)
$script:V0192M6CoverageBindings = [ordered]@{
    kill_switch_behavior = 'g2.10'; frozen_old_json_proto_consumption = 'g2.11'
    context_overflow_evidence = 'g1.14'; nonmonotonic_frontier = 'g2.06'
    orphan_checkpoint = 'g2.01'; truth_mutation_zero_count = 'g1.30'
}
$script:V0192M6StateCommands = @(
    'cargo test -p zen-agent-tui-app --test state_invariant_property',
    'cargo test -p zen-agent-app --test v0192_m3_calibration_fault_safety_smoke',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_fault_safety_smoke',
    'cargo test -p zen-agent-acp --test concurrency_smoke',
    'cargo test -p zen-agent-adapters --test sqlite_calibration_store_smoke observation_survives_restart_and_duplicate_is_idempotent',
    'cargo test -p zen-agent-adapters --test sqlite_frontier_migration_smoke',
    'cargo test -p zen-agent-app --test v0191_m5_endurance',
    'cargo test -p zen-agent-app --test v0192_m5_semantic_endurance_smoke',
    'cargo test -p zen-agent-app --test v0191_m5_rollback_smoke',
    'pwsh -NoProfile -File scripts/test-v0.19.2-m5-semantic-fold-rollback.ps1',
    'pwsh -NoProfile -File scripts/test-v0.19.2-m4-context-evidence-compat.ps1'
)

function Assert-V0192M6([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "v0192-m6.qualification.contract:$Reason" }
}

function Get-V0192M6Sha256 {
    [OutputType([string])]
    param([Parameter(Mandatory)][string]$LiteralPath)

    if (-not (Test-Path -LiteralPath $LiteralPath -PathType Leaf)) {
        throw "v0192-m6.qualification.digest.file_missing:$LiteralPath"
    }
    return (Get-FileHash -LiteralPath $LiteralPath -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Assert-V0192M6CanonicalTextFile {
    param([Parameter(Mandatory)][string]$LiteralPath)

    if (-not (Test-Path -LiteralPath $LiteralPath -PathType Leaf)) {
        throw "v0192-m6.qualification.encoding.file_missing:$LiteralPath"
    }
    [byte[]]$bytes = [IO.File]::ReadAllBytes((Convert-Path -LiteralPath $LiteralPath))
    if ($bytes.Length -ge 3 -and $bytes[0] -eq 0xef -and $bytes[1] -eq 0xbb -and $bytes[2] -eq 0xbf) {
        throw "v0192-m6.qualification.encoding.utf8_bom:$LiteralPath"
    }
    for ($index = 0; $index -lt $bytes.Length; $index++) {
        if ($bytes[$index] -eq 0x0d) { throw "v0192-m6.qualification.encoding.crlf:$LiteralPath" }
    }
}

function Assert-V0192M6QualificationInputTextFile {
    param([Parameter(Mandatory)][string]$LiteralPath)

    # Candidate inputs are hashed byte-for-byte.  Unlike committed JSON evidence,
    # source inputs may legitimately retain their repository line endings.
    if (-not (Test-Path -LiteralPath $LiteralPath -PathType Leaf)) {
        throw "v0192-m6.qualification.input.file_missing:$LiteralPath"
    }
}

function Get-V0192M6M5BoundRevision {
    [OutputType([string])]
    param(
        [Parameter(Mandatory)][string]$Path,
        [Parameter(Mandatory)][Collections.IDictionary]$Inventory
    )

    if ($Path -in @(
        'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-summary.json',
        'docs/plans/v0.19.2/evidence/v0192-m5-semantic-fold-canary-events.jsonl'
    )) {
        return [string]$Inventory.m5_evidence_commit_sha
    }
    return [string]$Inventory.m5_source_sha
}

function ConvertTo-V0192M6CanonicalValue {
    param([Parameter(Mandatory)][AllowNull()]$Value)

    if ($null -eq $Value) { return $null }
    if ($Value -is [string]) { return [string]$Value }
    if ($Value -is [bool] -or $Value -is [ValueType]) { return $Value }
    if ($Value -is [Collections.IDictionary]) {
        $canonical = [ordered]@{}
        foreach ($key in @($Value.Keys | ForEach-Object { [string]$_ } | Sort-Object -CaseSensitive)) {
            $canonical[$key] = ConvertTo-V0192M6CanonicalValue -Value $Value[$key]
        }
        return $canonical
    }
    if ($Value -is [pscustomobject]) {
        $map = [ordered]@{}
        foreach ($property in $Value.PSObject.Properties) { $map[$property.Name] = $property.Value }
        return ConvertTo-V0192M6CanonicalValue -Value $map
    }
    if ($Value -is [Collections.IEnumerable]) {
        $items = [Collections.Generic.List[object]]::new()
        foreach ($item in $Value) {
            $items.Add((ConvertTo-V0192M6CanonicalValue -Value $item))
        }
        return , $items.ToArray()
    }
    return $Value
}

function Write-V0192M6CanonicalJson {
    param(
        [Parameter(Mandatory)]$InputObject,
        [Parameter(Mandatory)][string]$LiteralPath
    )

    $directory = Split-Path -Parent $LiteralPath
    if ([string]::IsNullOrWhiteSpace($directory) -or -not (Test-Path -LiteralPath $directory -PathType Container)) {
        throw "v0192-m6.qualification.canonical_json.parent_missing:$LiteralPath"
    }
    $json = (ConvertTo-V0192M6CanonicalValue -Value $InputObject | ConvertTo-Json -Depth 100 -Compress)
    $json = $json.Replace("`r`n", "`n").Replace("`r", "`n").TrimEnd("`n") + "`n"
    [IO.File]::WriteAllText($LiteralPath, $json, [Text.UTF8Encoding]::new($false))
    Assert-V0192M6CanonicalTextFile -LiteralPath $LiteralPath
}

function New-V0192M6GateResult {
    [OutputType([hashtable])]
    param(
        [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9]*(\.[0-9]{2})?$')][string]$GateId,
        [Parameter(Mandatory)][ValidatePattern('^[^\r\n]+$')][string]$Command,
        [Parameter(Mandatory)][datetimeoffset]$StartedAt,
        [Parameter(Mandatory)][datetimeoffset]$EndedAt,
        [Parameter(Mandatory)][int]$ExitCode,
        [Parameter(Mandatory)][ValidateSet('PASS', 'BLOCKED', 'NOT_RUN')][string]$FirstOutcome,
        [Parameter(Mandatory)][ValidateRange(1, [int]::MaxValue)][int]$AttemptCount,
        [Parameter(Mandatory)][ValidateSet('PASS', 'BLOCKED', 'NOT_RUN')][string]$FinalOutcome,
        [Parameter(Mandatory)][ValidatePattern('^[a-z][a-z0-9._-]{0,63}$')][string]$FailureClass,
        [Parameter(Mandatory)][ValidatePattern('^[0-9a-f]{64}$')][string]$ArtifactDigest
    )

    Assert-V0192M6 ($EndedAt.ToUniversalTime() -ge $StartedAt.ToUniversalTime()) 'gate_timestamp_order'
    Assert-V0192M6 (-not ($FirstOutcome -eq 'NOT_RUN' -and $AttemptCount -ne 1)) 'not_run_attempt_count'
    Assert-V0192M6 (-not ($FirstOutcome -eq 'PASS' -and $FailureClass -ne 'none')) 'pass_failure_class'
    return [ordered]@{
        gate_id = $GateId; command = $Command
        started_at = $StartedAt.ToUniversalTime().ToString('o')
        finished_at = $EndedAt.ToUniversalTime().ToString('o')
        exit_code = $ExitCode; first_outcome = $FirstOutcome; attempt_count = $AttemptCount
        final_outcome = $FinalOutcome; failure_class = $FailureClass; artifact_digest = $ArtifactDigest
    }
}

function Test-V0192M6QualificationInventory {
    param([Parameter(Mandatory)][Collections.IDictionary]$Inventory)

    foreach ($field in $script:V0192M6RequiredInventoryFields) {
        Assert-V0192M6 $Inventory.Contains($field) "field_missing:$field"
    }
    Assert-V0192M6 ($Inventory.schema_revision -eq 'v0.19.2-m6-qualification-inputs-v1') 'schema_revision'
    Assert-V0192M6 ($Inventory.workspace_version -eq '0.19.2') 'workspace_version'
    Assert-V0192M6 ((@($Inventory.packages) -join "`n") -eq ($script:V0192M6Packages -join "`n")) 'packages'
    Assert-V0192M6 ((@($Inventory.artifact_names) -join "`n") -eq ($script:V0192M6ArtifactNames -join "`n")) 'artifacts'
    Assert-V0192M6 ((@($Inventory.excluded_test_helpers) -join "`n") -eq 'mcp_stdio_fixture' + "`n" + 'zen-agent-tui-terminal-restore-probe') 'excluded_helpers'
    foreach ($shaName in @('m5_source_sha', 'm5_evidence_commit_sha')) {
        Assert-V0192M6 ([string]$Inventory[$shaName] -match '^[0-9a-f]{40}$') "sha_malformed:$shaName"
    }
    $allCommandEntries = @($Inventory.focused_commands) + @($Inventory.state_commands) + @($Inventory.package_commands) + @($Inventory.static_commands) + @($Inventory.serialized_command) + @($Inventory.artifact_commands)
    $ids = @($allCommandEntries | ForEach-Object { [string]$_['id'] })
    Assert-V0192M6 ($ids.Count -eq (@($ids | Select-Object -Unique).Count) ) 'duplicate_gate'
    Assert-V0192M6 (($ids -join "`n") -eq (($ids | Sort-Object -CaseSensitive) -join "`n")) 'unordered_gate'
    foreach ($entry in $allCommandEntries) {
        Assert-V0192M6 ($entry.Contains('id') -and $entry.Contains('command') -and [string]$entry.command -match '^[^\r\n]+$') 'command_shape'
        if ([string]$entry.command -match '^cargo (test|build|clippy) ') {
            Assert-V0192M6 (
                [string]$entry.command -match '^cargo (test|build|clippy) -j 1 ' -or
                [string]$entry.command -eq 'cargo test --workspace -j 1'
            ) 'cargo_single_job'
        }
    }
    foreach ($id in $script:V0192M6LongCommandBudgets.Keys) {
        $found = @($allCommandEntries | Where-Object { [string]$_['id'] -eq $id })
        Assert-V0192M6 (
            $found.Count -eq 1 -and $found[0].Contains('timeout_ms') -and
            [int]$found[0].timeout_ms -ge [int]$script:V0192M6LongCommandBudgets[$id]
        ) "long_command_budget:$id"
    }
    $focusedCommands = @($Inventory.focused_commands | ForEach-Object { [string]$_['command'] })
    foreach ($command in $script:V0192M6FocusedCommands) {
        Assert-V0192M6 ($command.Replace('cargo test ', 'cargo test -j 1 ') -in $focusedCommands) "focused_command_missing:$command"
    }
    $stateCommands = @($Inventory.state_commands | ForEach-Object { [string]$_['command'] })
    Assert-V0192M6 (($stateCommands -join "`n") -eq (($script:V0192M6StateCommands | ForEach-Object { $_.Replace('cargo test ', 'cargo test -j 1 ') }) -join "`n")) 'state_commands'
    Assert-V0192M6 (@($Inventory.package_commands).Count -eq $script:V0192M6Packages.Count) 'package_command_count'
    foreach ($package in $script:V0192M6Packages) {
        Assert-V0192M6 (("cargo test -j 1 -p $package") -in @($Inventory.package_commands | ForEach-Object { [string]$_['command'] })) "package_command_missing:$package"
    }
    Assert-V0192M6 ((@($Inventory.static_commands | ForEach-Object { [string]$_['command'] }) -join "`n") -eq ('cargo fmt --all -- --check' + "`n" + 'cargo clippy -j 1 --workspace --all-targets --no-deps -- -D warnings')) 'static_commands'
    Assert-V0192M6 ($Inventory.serialized_command.command -eq 'cargo test --workspace -j 1') 'serialized_command'
    Assert-V0192M6 ((@($Inventory.artifact_commands | ForEach-Object { [string]$_['command'] }) -join "`n") -eq 'cargo build -j 1 --release --bins') 'artifact_commands'
    Assert-V0192M6 $Inventory.Contains('coverage_bindings') 'coverage_bindings_missing'
    foreach ($binding in $script:V0192M6CoverageBindings.Keys) {
        Assert-V0192M6 ($Inventory.coverage_bindings[$binding] -eq $script:V0192M6CoverageBindings[$binding]) "coverage_binding:$binding"
        Assert-V0192M6 ($Inventory.coverage_bindings[$binding] -in $ids) "coverage_gate_missing:$binding"
    }
    foreach ($path in @($Inventory.qualification_input_paths) + @($Inventory.decision_template_paths) + @($Inventory.m5_bound_paths)) {
        Assert-V0192M6 ([string]$path -match '^(Cargo\.(toml|lock)|docs/(superpowers/specs|plans/v0\.19\.2)/|crates/zen-agent-[a-z-]+/|scripts/)') "path_outside_allowlist:$path"
        Assert-V0192M6 (-not ([string]$path).Contains('..')) "path_traversal:$path"
    }
    return $true
}
