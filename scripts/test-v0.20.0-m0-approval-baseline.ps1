[CmdletBinding()]
param(
    [switch]$SkipCargoTests
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$fixturePath = Join-Path $PSScriptRoot 'fixtures/v0200-m0-approval-baseline.json'

function Assert-M0Approval([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m0.approval_baseline.$Reason" }
}

Assert-M0Approval (Test-Path -LiteralPath $fixturePath -PathType Leaf) 'fixture_missing'
$fixture = Get-Content -Raw -LiteralPath $fixturePath | ConvertFrom-Json
Assert-M0Approval ($fixture.schema_revision -eq 'v0.20.0-m0-approval-baseline-v1') 'schema_revision'
Assert-M0Approval ($fixture.ordinary_request_expiry -eq 'none') 'ordinary_expiry'
Assert-M0Approval ($fixture.acp_request_ttl_seconds -eq 60) 'acp_ttl'
Assert-M0Approval ($fixture.remember_request_field -eq 'remember_for_profile') 'remember_field'
Assert-M0Approval ($fixture.remembered_profile_id -eq 'local') 'profile_id'
Assert-M0Approval ($fixture.remembered_scope_shape -eq 'approval_pattern') 'scope_shape'
Assert-M0Approval ($fixture.policy_owner -eq 'StaticPersonalPolicyEvaluator::for_p4_m4') 'policy_owner'
Assert-M0Approval ($fixture.workspace_write_decision -eq 'REQUIRE_APPROVAL') 'workspace_write_decision'
Assert-M0Approval ($fixture.native_shell_decision -eq 'REQUIRE_APPROVAL') 'native_shell_decision'
Assert-M0Approval ($fixture.workspace_shell_boundary -eq 'capability_label_only') 'sandbox_boundary'
Assert-M0Approval ($fixture.post_upgrade_target -eq 'legacy_inactive') 'migration_target'
Assert-M0Approval ($fixture.policy_corpus_required_approval_decisions -eq 4) 'policy_corpus_count'

$repoPrefix = $repo.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
foreach ($binding in @($fixture.source_bindings)) {
    $path = [IO.Path]::GetFullPath((Join-Path $repo (([string]$binding.path).Replace('/', [IO.Path]::DirectorySeparatorChar))))
    Assert-M0Approval ($path.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) "path_escape:$($binding.path)"
    Assert-M0Approval (Test-Path -LiteralPath $path -PathType Leaf) "path_missing:$($binding.path)"
    $text = Get-Content -Raw -LiteralPath $path
    Assert-M0Approval ($text.Contains([string]$binding.anchor)) "anchor_missing:$($binding.path)"
}

if (-not $SkipCargoTests) {
    $tests = @(
        @('-j','1','-p','zen-agent-adapters','--test','v0200_m0_execution_boundary_characterization'),
        @('-j','1','-p','zen-agent-adapters','--test','static_personal_policy_smoke'),
        @('-j','1','-p','zen-agent-adapters','--test','sqlite_tool_approval_runtime_smoke'),
        @('-j','1','-p','zen-agent-service','--test','grpc_smoke','approval_expiry'),
        @('-j','1','-p','zen-agent-service','--test','grpc_smoke','approval_safety_and_remembered_approvals')
    )
    foreach ($argsList in $tests) {
        $output = @(& cargo test @argsList 2>&1)
        Assert-M0Approval ($LASTEXITCODE -eq 0) "cargo_failed:$($argsList -join '_')"
        $joined = $output -join "`n"
        Assert-M0Approval ($joined -match 'running [1-9][0-9]* test') "zero_test_discovery:$($argsList -join '_')"
    }
}

Write-Output 'v0.20.0 M0 approval baseline status=PASS required_approval_decisions=4 acp_ttl_seconds=60 ordinary_expiry=none'
