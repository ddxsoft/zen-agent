[CmdletBinding()]
param(
    [ValidateSet('Contract', 'Live')][string]$Mode = 'Contract',
    [Parameter(Mandatory)][string]$EvidenceDirectory,
    [string]$OldSourceCommit = '066a98b9825352ee0430b7e9a1b7cba2d3b96cf9',
    [string]$OldSourceTree = '460e7e864096376a5b1a721a305fea505deed134',
    [string]$ContractObservationPath
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$targetRoot = [IO.Path]::GetFullPath((Join-Path $repo 'target'))
$evidenceRoot = [IO.Path]::GetFullPath((Join-Path $repo $EvidenceDirectory))
$targetPrefix = $targetRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
if (-not $evidenceRoot.StartsWith($targetPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'upgrade evidence directory must be below repository target'
}
New-Item -ItemType Directory -Force -Path $evidenceRoot | Out-Null

function Digest([string]$Path) {
    if (-not (Test-Path -LiteralPath $Path -PathType Leaf)) { return '0' * 64 }
    return (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant()
}

function Is-Digest([string]$Value) {
    return $Value -cmatch '^[0-9a-f]{64}$' -and $Value -cne ('0' * 64)
}

function Check-Observation($o, [string]$expectedCommit, [string]$expectedTree) {
    $failures = [Collections.Generic.List[string]]::new()
    function Need([bool]$ok, [string]$code) {
        if (-not $ok -and -not $failures.Contains($code)) { $failures.Add($code) }
    }
    Need ($o.schema_revision -ceq 'v0.20.0-m6-upgrade-observation-v1') 'schema'
    Need ($o.old.commit -ceq $expectedCommit) 'old_commit'
    Need ($o.old.tree -ceq $expectedTree) 'old_tree'
    Need (Is-Digest ([string]$o.old.lock_sha256)) 'old_lock_hash'
    Need (Is-Digest ([string]$o.old.binary_sha256)) 'old_binary_hash'
    Need ([IO.Path]::IsPathFullyQualified([string]$o.old.binary_path)) 'old_binary_path'
    Need (-not [string]::IsNullOrWhiteSpace([string]$o.old.toolchain)) 'old_toolchain'
    Need ($o.pre_upgrade.store_initialized -eq $true) 'old_store_open'
    Need ($o.pre_upgrade.approval_read -eq $true) 'old_approval_read'
    Need ($o.pre_upgrade.pending -ge 1 -and $o.pre_upgrade.approved -ge 1 -and $o.pre_upgrade.remembered -ge 1) 'old_authority_seed'
    Need ($o.copy.stopped_before_copy -eq $true -and $o.copy.source_retained -eq $true -and $o.copy.separate_upgrade_copy -eq $true) 'upgrade_copy'
    Need (Is-Digest ([string]$o.copy.security_config_sha256)) 'security_config_hash'
    Need ($o.migration.candidate_open -eq $true) 'candidate_open'
    Need ($o.migration.legacy_pending_inactive -eq $true -and $o.migration.legacy_approved_inactive -eq $true -and $o.migration.legacy_remembered_inactive -eq $true) 'legacy_authority_active'
    Need ($o.migration.schema_fenced -eq $true) 'schema_fence'
    $epoch = $o.migration['epoch']
    if ($null -eq $epoch) {
        Need $false 'epoch_incomplete'
    } else {
        $schemaRevision = $epoch['schema_revision']
        Need ((($schemaRevision -is [int]) -or ($schemaRevision -is [long])) -and
            $schemaRevision -eq 1 -and
            $epoch['runtime_epoch'] -ceq 'v0.20.0-m6' -and
            $epoch['database_file'] -ceq 'runtime-v0200.sqlite3') 'epoch_incomplete'
    }
    Need ($o.downgrade.same_binary_sha256 -ceq $o.old.binary_sha256) 'old_binary_changed'
    Need ($o.downgrade.old_open_refused -eq $true) 'old_open_not_refused'
    Need ($o.downgrade.approval_read_refused -eq $true) 'old_approval_read_not_refused'
    Need ($o.downgrade.source_copy_preserved -eq $true) 'source_copy_changed'
    return @($failures)
}

function Base-Observation([string]$commit, [string]$tree) {
    $hash = 'a' * 64
    return @{
        schema_revision = 'v0.20.0-m6-upgrade-observation-v1'
        old = @{ commit = $commit; tree = $tree; lock_sha256 = $hash; binary_sha256 = $hash; binary_path = [IO.Path]::GetFullPath((Join-Path $evidenceRoot 'old-binary')); toolchain = 'rustc contract double' }
        pre_upgrade = @{ store_initialized = $true; approval_read = $true; pending = 1; approved = 1; remembered = 1 }
        copy = @{ stopped_before_copy = $true; source_retained = $true; separate_upgrade_copy = $true; security_config_sha256 = $hash }
        migration = @{ candidate_open = $true; legacy_pending_inactive = $true; legacy_approved_inactive = $true; legacy_remembered_inactive = $true; schema_fenced = $true; epoch = @{ schema_revision = 1; runtime_epoch = 'v0.20.0-m6'; database_file = 'runtime-v0200.sqlite3' } }
        downgrade = @{ same_binary_sha256 = $hash; old_open_refused = $true; approval_read_refused = $true; source_copy_preserved = $true }
    }
}

if ($Mode -eq 'Contract') {
    $cases = [ordered]@{
        old_commit = { param($o) $o.old.commit = '0' * 40 }
        old_tree = { param($o) $o.old.tree = '0' * 40 }
        old_lock_hash = { param($o) $o.old.lock_sha256 = 'malformed' }
        old_binary_hash = { param($o) $o.old.binary_sha256 = 'malformed' }
        old_store_open = { param($o) $o.pre_upgrade.store_initialized = $false }
        old_approval_read = { param($o) $o.pre_upgrade.approval_read = $false }
        old_authority_seed = { param($o) $o.pre_upgrade.remembered = 0 }
        upgrade_copy = { param($o) $o.copy.stopped_before_copy = $false }
        security_config_hash = { param($o) $o.copy.security_config_sha256 = 'invalid' }
        legacy_authority_active = { param($o) $o.migration.legacy_approved_inactive = $false }
        schema_fence = { param($o) $o.migration.schema_fenced = $false }
        epoch_incomplete = { param($o) $o.migration.epoch.runtime_epoch = '' }
        epoch_missing = { param($o) $o.migration.Remove('epoch') }
        epoch_malformed = { param($o) $o.migration.epoch.schema_revision = 'invalid' }
        old_open_not_refused = { param($o) $o.downgrade.old_open_refused = $false }
        old_approval_read_not_refused = { param($o) $o.downgrade.approval_read_refused = $false }
        old_binary_changed = { param($o) $o.downgrade.same_binary_sha256 = 'b' * 64 }
    }
    $positive = Base-Observation $OldSourceCommit $OldSourceTree |
        ConvertTo-Json -Depth 12 | ConvertFrom-Json -AsHashtable
    if ($ContractObservationPath) {
        $positive = Get-Content -Raw -LiteralPath $ContractObservationPath | ConvertFrom-Json -AsHashtable
    }
    $results = [ordered]@{}
    $results.positive = @(Check-Observation $positive $OldSourceCommit $OldSourceTree).Count -eq 0
    foreach ($name in $cases.Keys) {
        $o = Base-Observation $OldSourceCommit $OldSourceTree
        & $cases[$name] $o
        $expected = if ($name -in @('epoch_malformed', 'epoch_missing')) { 'epoch_incomplete' } else { $name }
        $results[$name] = @(Check-Observation $o $OldSourceCommit $OldSourceTree) -ccontains $expected
    }
    $wrongCommit = @(& pwsh -NoProfile -File $PSCommandPath -Mode Live -EvidenceDirectory $EvidenceDirectory -OldSourceCommit ('0' * 40) -OldSourceTree $OldSourceTree 2>&1) -join "`n"
    $results.live_wrong_commit_preflight = $LASTEXITCODE -ne 0 -and $wrongCommit.Contains('old_source_identity')
    $wrongTree = @(& pwsh -NoProfile -File $PSCommandPath -Mode Live -EvidenceDirectory $EvidenceDirectory -OldSourceCommit $OldSourceCommit -OldSourceTree ('0' * 40) 2>&1) -join "`n"
    $results.live_wrong_tree_preflight = $LASTEXITCODE -ne 0 -and $wrongTree.Contains('old_source_identity')
    $failed = @($results.Keys | Where-Object { -not $results[$_] })
    $evidence = [ordered]@{ schema_revision = 'v0.20.0-m6-upgrade-contract-v1'; mode = 'contract'; cases = $results; failed = $failed }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'contract-evidence.json'), ($evidence | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
    if ($failed.Count -ne 0) { throw "upgrade contract failed: $($failed -join ',')" }
    Write-Output "v0.20.0 M6 upgrade contract PASS ($($results.Count) cases)"
    exit 0
}

$frozenCommit = '066a98b9825352ee0430b7e9a1b7cba2d3b96cf9'
$frozenTree = '460e7e864096376a5b1a721a305fea505deed134'
if ($OldSourceCommit -cne $frozenCommit -or $OldSourceTree -cne $frozenTree) {
    throw 'old_source_identity'
}
$actualTree = (& git -C $repo rev-parse "${OldSourceCommit}^{tree}" 2>$null) -join ''
if ($LASTEXITCODE -ne 0 -or $actualTree.Trim() -cne $OldSourceTree) {
    throw 'old_source_identity'
}
if ($ContractObservationPath) { throw 'contract observation forbidden in Live mode' }
if (@(git -C $repo status --porcelain).Count -ne 0) { throw 'dirty_candidate' }

function Free-Port {
    $listener = [Net.Sockets.TcpListener]::new([Net.IPAddress]::Loopback, 0)
    $listener.Start()
    $port = ([Net.IPEndPoint]$listener.LocalEndpoint).Port
    $listener.Stop()
    return $port
}

function Wait-Service($process, [int]$port) {
    foreach ($attempt in 1..100) {
        if ($process.HasExited) { throw 'service_exited_before_open' }
        $client = [Net.Sockets.TcpClient]::new()
        try {
            $connection = $client.ConnectAsync('127.0.0.1', $port)
            if ($connection.Wait(100) -and $client.Connected) { return }
        } catch { }
        finally { $client.Dispose() }
        Start-Sleep -Milliseconds 50
    }
    throw 'service_open_timeout'
}

function Stop-Service($process) {
    if ($null -ne $process -and -not $process.HasExited) {
        Stop-Process -Id $process.Id
        if (-not $process.WaitForExit(5000)) { $process.Kill($true); $process.WaitForExit() }
    }
}

function Invoke-Client([string]$exe, [string]$endpoint, [string[]]$commandArgs, [string]$name) {
    $output = @(& $exe '--endpoint' $endpoint @commandArgs 2>&1) -join "`n"
    $code = $LASTEXITCODE
    $bounded = if ($output.Length -gt 16384) { $output.Substring(0, 16384) } else { $output }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot "$name.log"), $bounded, [Text.UTF8Encoding]::new($false))
    if ($code -ne 0) { throw "client_command_failed:$name" }
    return $output
}

function Field([string]$text, [string]$name) {
    $match = [regex]::Match($text, "(?m)^$([regex]::Escape($name)):\s*([^\r\n]+)")
    if (-not $match.Success) { throw "client_field_missing:$name" }
    return $match.Groups[1].Value.Trim()
}

function Build-Binaries([string]$workingDirectory, [string]$cargoTarget, [string]$name) {
    $cargo = (Get-Command cargo -ErrorAction Stop).Source
    $stdout = Join-Path $evidenceRoot "$name-build.stdout.log"
    $stderr = Join-Path $evidenceRoot "$name-build.stderr.log"
    $previousTarget = $env:CARGO_TARGET_DIR
    $env:CARGO_TARGET_DIR = $cargoTarget
    Push-Location $workingDirectory
    try {
        & $cargo build --locked -j 1 -p zen-agent-service -p zen-agent-cli 1> $stdout 2> $stderr
        if ($LASTEXITCODE -ne 0) { throw "cargo_build_failed:$name" }
    } finally {
        Pop-Location
        if ($null -eq $previousTarget) {
            Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
        } else {
            $env:CARGO_TARGET_DIR = $previousTarget
        }
    }
    return @{ stdout_sha256 = Digest $stdout; stderr_sha256 = Digest $stderr }
}

function Start-Service([string]$exe, [string]$profile, [string]$databaseUrl, [int]$port, [string]$name) {
    $stdout = Join-Path $evidenceRoot "$name-service.stdout.log"
    $stderr = Join-Path $evidenceRoot "$name-service.stderr.log"
    $window = if ($IsWindows) { @{ WindowStyle = 'Hidden' } } else { @{} }
    $process = Start-Process @window -FilePath $exe `
        -ArgumentList @('serve','--profile-dir',('"' + $profile + '"'),'--database-url',('"' + $databaseUrl + '"'),'--bind-address',"127.0.0.1:$port") `
        -WorkingDirectory $repo -Environment @{ ZEN_AGENT_MODEL_PROVIDER = 'stub' } `
        -RedirectStandardOutput $stdout -RedirectStandardError $stderr -PassThru
    try { Wait-Service $process $port }
    catch {
        Stop-Service $process
        throw
    }
    return $process
}

$oldSource = Join-Path $evidenceRoot 'old-source-worktree'
$oldTarget = Join-Path $evidenceRoot 'old-target'
$legacyRoot = Join-Path $evidenceRoot 'legacy-source'
$upgradeProfile = Join-Path $evidenceRoot 'upgraded-copy'
$securityPath = Join-Path $PSScriptRoot 'fixtures/v0200-m6-upgrade-security.json'
foreach ($path in @($oldSource, $oldTarget, $legacyRoot, $upgradeProfile)) {
    if (Test-Path -LiteralPath $path) { throw 'upgrade_evidence_collision' }
}
if (-not (Test-Path -LiteralPath $securityPath -PathType Leaf)) { throw 'upgrade_security_fixture_missing' }
$candidateSha = (git -C $repo rev-parse HEAD).Trim()
$candidateTree = (git -C $repo rev-parse 'HEAD^{tree}').Trim()
$toolchain = ((& rustc --version) -join '').Trim()
if ($LASTEXITCODE -ne 0) { throw 'rust_toolchain_unavailable' }
$serviceProcess = $null
$candidateProcess = $null
$refusalProcess = $null
$observation = $null
$started = [DateTimeOffset]::UtcNow
$failureReason = ''
try {
    & git -C $repo worktree add --detach $oldSource $OldSourceCommit | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'old_worktree_create_failed' }
    if ((git -C $oldSource rev-parse HEAD).Trim() -cne $OldSourceCommit -or
        (git -C $oldSource rev-parse 'HEAD^{tree}').Trim() -cne $OldSourceTree) {
        throw 'old_worktree_identity'
    }
    $oldLockHash = Digest (Join-Path $oldSource 'Cargo.lock')
    if (-not (Is-Digest $oldLockHash)) { throw 'old_lock_missing' }
    $oldBuild = Build-Binaries $oldSource $oldTarget 'old'
    $candidateBuild = Build-Binaries $repo (Join-Path $repo 'target') 'candidate'
    $suffix = if ($IsWindows) { '.exe' } else { '' }
    $oldService = [IO.Path]::GetFullPath((Join-Path $oldTarget "debug/zen-agent-service$suffix"))
    $oldCli = [IO.Path]::GetFullPath((Join-Path $oldTarget "debug/zen$suffix"))
    $candidateService = [IO.Path]::GetFullPath((Join-Path $repo "target/debug/zen-agent-service$suffix"))
    $candidateCli = [IO.Path]::GetFullPath((Join-Path $repo "target/debug/zen$suffix"))
    foreach ($binary in @($oldService, $oldCli, $candidateService, $candidateCli)) {
        if (-not (Test-Path -LiteralPath $binary -PathType Leaf)) { throw 'built_binary_missing' }
    }
    $oldBinaryHash = Digest $oldService

    $init = @(& $oldService 'init-profile' '--root-dir' $legacyRoot 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'old_profile_init_failed' }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'old-init.log'), $init, [Text.UTF8Encoding]::new($false))
    $legacyProfile = [IO.Path]::GetFullPath((Field $init 'profile_dir'))
    $oldDatabase = [IO.Path]::GetFullPath((Field $init 'state_db_path'))
    $legacyPrefix = $legacyRoot.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    if (-not $legacyProfile.StartsWith($legacyPrefix, [StringComparison]::OrdinalIgnoreCase) -or
        -not $oldDatabase.StartsWith($legacyPrefix, [StringComparison]::OrdinalIgnoreCase)) {
        throw 'old_profile_outside_evidence'
    }
    $oldDatabaseUrl = 'sqlite://' + $oldDatabase.Replace('\', '/')
    $oldPort = Free-Port
    $oldEndpoint = "http://127.0.0.1:$oldPort"
    $serviceProcess = Start-Service $oldService $legacyProfile $oldDatabaseUrl $oldPort 'old'
    $pendingSession = Field (Invoke-Client $oldCli $oldEndpoint @('session','create') 'old-create-pending') 'session_id'
    $prompt = 'tool:native.shell.run {"command":"echo m6-upgrade"}'
    $pendingId = Field (Invoke-Client $oldCli $oldEndpoint @('ask','--session-id',$pendingSession,'--message',$prompt) 'old-request-pending') 'approval_request_id'
    $approvedSession = Field (Invoke-Client $oldCli $oldEndpoint @('session','create') 'old-create-approved') 'session_id'
    $approvedId = Field (Invoke-Client $oldCli $oldEndpoint @('ask','--session-id',$approvedSession,'--message',$prompt) 'old-request-approved') 'approval_request_id'
    if ($pendingId -ceq $approvedId) { throw 'old_approval_ids_not_distinct' }
    [void](Invoke-Client $oldCli $oldEndpoint @('ops','approval','approve',$approvedId,'--remember') 'old-approve-remember')
    $pendingRead = Invoke-Client $oldCli $oldEndpoint @('session','inspect',$pendingSession) 'old-read-pending'
    $approvedRead = Invoke-Client $oldCli $oldEndpoint @('session','inspect',$approvedSession) 'old-read-approved'
    $rememberedRead = Invoke-Client $oldCli $oldEndpoint @('ops','approval','remembered') 'old-read-remembered'
    if (-not $pendingRead.Contains($pendingId) -or -not $pendingRead.Contains('PENDING') -or
        -not $approvedRead.Contains($approvedId) -or -not $approvedRead.Contains('APPROVED') -or
        -not $rememberedRead.Contains('native.shell.run')) {
        throw 'old_authority_read_incomplete'
    }
    Stop-Service $serviceProcess
    $serviceProcess = $null
    $oldDatabaseHash = Digest $oldDatabase
    if (-not (Is-Digest $oldDatabaseHash)) { throw 'old_database_missing' }
    if (@(Get-ChildItem -LiteralPath $legacyProfile -Recurse -Force -Attributes ReparsePoint).Count -ne 0) {
        throw 'old_profile_contains_reparse_point'
    }
    Copy-Item -LiteralPath $legacyProfile -Destination $upgradeProfile -Recurse
    $relativeDatabase = [IO.Path]::GetRelativePath($legacyProfile, $oldDatabase)
    if ($relativeDatabase.StartsWith('..') -or [IO.Path]::IsPathFullyQualified($relativeDatabase)) {
        throw 'old_database_outside_profile'
    }
    $upgradedDatabase = Join-Path $upgradeProfile $relativeDatabase
    if ((Digest $upgradedDatabase) -cne $oldDatabaseHash) { throw 'upgrade_copy_hash_mismatch' }
    $serviceConfigPath = Join-Path $upgradeProfile 'service.json'
    $serviceConfig = Get-Content -Raw -LiteralPath $serviceConfigPath | ConvertFrom-Json -AsHashtable
    $security = Get-Content -Raw -LiteralPath $securityPath | ConvertFrom-Json -AsHashtable
    $serviceConfig['sandbox'] = $security.sandbox
    $serviceConfig['approval'] = $security.approval
    $serviceConfig['database_url'] = 'sqlite://' + $upgradedDatabase.Replace('\', '/')
    $serviceConfig['workspace_root'] = Join-Path $upgradeProfile 'workspace'
    New-Item -ItemType Directory -Force -Path $serviceConfig['workspace_root'] | Out-Null
    [IO.File]::WriteAllText($serviceConfigPath, ($serviceConfig | ConvertTo-Json -Depth 24), [Text.UTF8Encoding]::new($false))
    $candidatePort = Free-Port
    $candidateEndpoint = "http://127.0.0.1:$candidatePort"
    $candidateProcess = Start-Service $candidateService $upgradeProfile $serviceConfig['database_url'] $candidatePort 'candidate'
    $candidateStatus = Invoke-Client $candidateCli $candidateEndpoint @('ops','status') 'candidate-status'
    $candidateRemembered = Invoke-Client $candidateCli $candidateEndpoint @('ops','approval','remembered') 'candidate-remembered'
    if (-not $candidateStatus.Contains('SERVING') -or $candidateRemembered.Contains('native.shell.run')) {
        throw 'candidate_authority_check_failed'
    }
    $epochPath = Join-Path $upgradedDatabase 'epoch-v0200.json'
    $epoch = Get-Content -Raw -LiteralPath $epochPath | ConvertFrom-Json -AsHashtable
    $fencedDatabase = Join-Path $upgradedDatabase 'runtime-v0200.sqlite3'
    if (-not (Test-Path -LiteralPath $fencedDatabase -PathType Leaf)) { throw 'fenced_database_missing' }
    $pythonCommand = Get-Command python -ErrorAction SilentlyContinue
    if ($null -eq $pythonCommand) { $pythonCommand = Get-Command python3 -ErrorAction Stop }
    $python = $pythonCommand.Source
    $reader = Join-Path $evidenceRoot 'read-fenced-database.py'
    [IO.File]::WriteAllText($reader, @'
import json, pathlib, sqlite3, sys
connection = sqlite3.connect(pathlib.Path(sys.argv[1]).as_uri() + "?mode=ro", uri=True)
def count(sql):
    return connection.execute(sql).fetchone()[0]
metadata = connection.execute("SELECT schema_revision, runtime_epoch, migration_state FROM approval_authority_metadata_v1 WHERE singleton=1").fetchone()
print(json.dumps({"active": count("SELECT COUNT(*) FROM approval_requests WHERE approval_state IN ('PENDING','APPROVED')"), "remembered": count("SELECT COUNT(*) FROM remembered_approval_decisions"), "legacy_audit": count("SELECT COUNT(*) FROM legacy_remembered_approval_audit_v1"), "metadata": metadata}))
'@, [Text.UTF8Encoding]::new($false))
    $databaseRead = @(& $python $reader $fencedDatabase 2>&1) -join "`n"
    if ($LASTEXITCODE -ne 0) { throw 'candidate_database_read_failed' }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'candidate-database-read.json'), $databaseRead, [Text.UTF8Encoding]::new($false))
    $migration = $databaseRead | ConvertFrom-Json -AsHashtable
    Stop-Service $candidateProcess
    $candidateProcess = $null
    $refusalPort = Free-Port
    $refusalEndpoint = "http://127.0.0.1:$refusalPort"
    $refusalStdout = Join-Path $evidenceRoot 'old-refusal.stdout.log'
    $refusalStderr = Join-Path $evidenceRoot 'old-refusal.stderr.log'
    $window = if ($IsWindows) { @{ WindowStyle = 'Hidden' } } else { @{} }
    $refusalProcess = Start-Process @window -FilePath $oldService `
        -ArgumentList @('serve','--profile-dir',('"' + $legacyProfile + '"'),'--database-url',('"' + $serviceConfig['database_url'] + '"'),'--bind-address',"127.0.0.1:$refusalPort") `
        -WorkingDirectory $repo -Environment @{ ZEN_AGENT_MODEL_PROVIDER = 'stub' } `
        -RedirectStandardOutput $refusalStdout -RedirectStandardError $refusalStderr -PassThru
    $refused = $refusalProcess.WaitForExit(5000) -and $refusalProcess.ExitCode -ne 0
    if (-not $refused) { throw 'old_open_not_refused' }
    $refusalReason = Get-Content -Raw -LiteralPath $refusalStderr
    if ($refusalReason -notmatch '(?i)database|sqlite|directory') { throw 'old_refusal_reason_unrelated' }
    $oldRead = @(& $oldCli '--endpoint' $refusalEndpoint 'ops' 'approval' 'remembered' 2>&1) -join "`n"
    $oldReadRefused = $LASTEXITCODE -ne 0
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'old-refusal-client.log'), $oldRead, [Text.UTF8Encoding]::new($false))
    $observation = @{
        schema_revision = 'v0.20.0-m6-upgrade-observation-v1'
        candidate = @{ sha = $candidateSha; tree = $candidateTree; binary_sha256 = Digest $candidateService; build = $candidateBuild }
        old = @{ commit = $OldSourceCommit; tree = $OldSourceTree; lock_sha256 = $oldLockHash; binary_sha256 = $oldBinaryHash; binary_path = $oldService; toolchain = $toolchain; build = $oldBuild }
        pre_upgrade = @{ store_initialized = $true; approval_read = $true; pending = 1; approved = 1; remembered = 1; pending_id = $pendingId; approved_id = $approvedId }
        copy = @{ stopped_before_copy = $true; source_retained = (Digest $oldDatabase) -ceq $oldDatabaseHash; separate_upgrade_copy = $true; security_config_sha256 = Digest $securityPath; old_database_sha256 = $oldDatabaseHash }
        migration = @{ candidate_open = $true; legacy_pending_inactive = [int]$migration.active -eq 0; legacy_approved_inactive = [int]$migration.active -eq 0; legacy_remembered_inactive = [int]$migration.remembered -eq 0 -and [int]$migration.legacy_audit -ge 1; schema_fenced = [int]$migration.metadata[0] -eq 1 -and $migration.metadata[1] -ceq 'v0.20.0-m6' -and $migration.metadata[2] -ceq 'COMPLETE'; epoch = $epoch }
        downgrade = @{ same_binary_sha256 = Digest $oldService; old_open_refused = $refused; approval_read_refused = $oldReadRefused; source_copy_preserved = (Digest $oldDatabase) -ceq $oldDatabaseHash }
    }
    $failures = @(Check-Observation $observation $OldSourceCommit $OldSourceTree)
    if ($failures.Count -ne 0) { throw "upgrade_observation_failed:$($failures -join ',')" }
} catch {
    $message = [string]$_.Exception.Message
    $failureReason = if ($message -cmatch '^[a-z0-9_]+(:[a-z0-9_-]+)?$') {
        $message
    } else {
        'upgrade_runner_exception'
    }
    throw
} finally {
    Stop-Service $serviceProcess
    Stop-Service $candidateProcess
    Stop-Service $refusalProcess
    if ($null -ne $observation) {
        [IO.File]::WriteAllText((Join-Path $evidenceRoot 'observation.json'), ($observation | ConvertTo-Json -Depth 24), [Text.UTF8Encoding]::new($false))
    }
    $evidence = [ordered]@{
        schema_revision = 'v0.20.0-m6-upgrade-evidence-v1'
        status = if ($failureReason) { 'UPGRADE_GATE_PENDING' } else { 'PASS' }
        mode = 'live'
        candidate = @{ sha = $candidateSha; tree = $candidateTree }
        old_source = @{ commit = $OldSourceCommit; tree = $OldSourceTree }
        observation_sha256 = Digest (Join-Path $evidenceRoot 'observation.json')
        logs = @{
            old_build_sha256 = Digest (Join-Path $evidenceRoot 'old-build.stdout.log')
            candidate_build_sha256 = Digest (Join-Path $evidenceRoot 'candidate-build.stdout.log')
            old_service_sha256 = Digest (Join-Path $evidenceRoot 'old-service.stderr.log')
            candidate_service_sha256 = Digest (Join-Path $evidenceRoot 'candidate-service.stderr.log')
            old_refusal_sha256 = Digest (Join-Path $evidenceRoot 'old-refusal.stderr.log')
        }
        blocked_reasons = if ($failureReason) { @($failureReason) } else { @() }
        started_at = $started.ToString('o')
        finished_at = [DateTimeOffset]::UtcNow.ToString('o')
    }
    [IO.File]::WriteAllText((Join-Path $evidenceRoot 'evidence.json'), ($evidence | ConvertTo-Json -Depth 12), [Text.UTF8Encoding]::new($false))
}
Write-Output 'v0.20.0 M6 upgrade Live PASS'
