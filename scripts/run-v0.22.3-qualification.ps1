[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$ModelDir,
    [Parameter(Mandatory)][string]$OutputDir,
    [string]$CompatibleManifest,
    [string]$AnswerReview,
    [switch]$Recheck
)
$ErrorActionPreference = 'Stop'
$PSNativeCommandUseErrorActionPreference = $false
$repository = Split-Path -Parent $PSScriptRoot
$output = if ([IO.Path]::IsPathRooted($OutputDir)) { [IO.Path]::GetFullPath($OutputDir) } else { [IO.Path]::GetFullPath((Join-Path $repository $OutputDir)) }
if (-not $Recheck -and (Test-Path -LiteralPath $output) -and @(Get-ChildItem -LiteralPath $output -Force).Count -gt 0) { throw 'qualification.output_not_empty: choose a fresh OutputDir to exclude stale evidence' }
$resolvedModel = (Resolve-Path -LiteralPath $ModelDir).Path
$resolvedCompatible = if ($CompatibleManifest) { (Resolve-Path -LiteralPath $CompatibleManifest).Path } else { $null }
$resolvedReview = if ($AnswerReview) { (Resolve-Path -LiteralPath $AnswerReview).Path } else { $null }
$variables = @('ZEN_V0223_EVAL_OUTPUT','ZEN_V0223_HISTORY_EVAL_OUTPUT','ZEN_V0223_MODEL_DIR','ZEN_V0223_PERF_WARMUP','ZEN_V0223_PERF_SAMPLES','ZEN_V0223_QUALIFICATION_OUTPUT','ZEN_V0223_COMPATIBLE_MANIFEST','ZEN_V0223_ANSWER_REVIEW','ZEN_V0223_QUERY_DEV_OUTPUT')
$previous = @{}
foreach ($name in $variables) { $previous[$name] = [Environment]::GetEnvironmentVariable($name,'Process') }
$script:steps = [Collections.Generic.List[object]]::new()
. (Join-Path $PSScriptRoot 'v0223-test-log.ps1')
function Write-JsonFile([string]$Name, $Value) {
    [IO.File]::WriteAllText((Join-Path $output $Name), ($Value | ConvertTo-Json -Depth 100), [Text.UTF8Encoding]::new($false))
}
function Source-Binding {
    $paths = @(git -c core.quotepath=false ls-files --cached --others --exclude-standard) | Where-Object {
        $_ -match '^(crates|bins)/.*\.(rs|toml|proto|json)$|^Cargo\.(toml|lock)$|^rust-toolchain.toml$|^\.cargo/|^packaging/embeddings/v0.22.3/.*json$|^scripts/(.*v0?223.*ps1|.*v0.22.3.*ps1|fixtures/v0223-fault-test-map.json)$'
    } | Sort-Object -Unique -CaseSensitive
    $files = @($paths | ForEach-Object { [ordered]@{path=$_;sha256=(Get-FileHash -Algorithm SHA256 -LiteralPath $_).Hash.ToLowerInvariant()} })
    $canonical = ($files | ForEach-Object { $_.path + "`t" + $_.sha256 + "`n" }) -join ''
    $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData([Text.Encoding]::UTF8.GetBytes($canonical))).ToLowerInvariant()
    [ordered]@{head=(git rev-parse HEAD);dirty=(@(git status --porcelain).Count -gt 0);sha256=$digest;files=$files}
}
function Invoke-EvalStep([string]$Name, [string[]]$CargoArgs) {
    $lines = [Collections.Generic.List[string]]::new()
    $started = [DateTimeOffset]::UtcNow
    & cargo @CargoArgs 2>&1 | ForEach-Object { $line = "$_"; $lines.Add($line); Write-Host $line }
    $code = $LASTEXITCODE
    [IO.File]::WriteAllLines((Join-Path $output ($Name + '.log')), $lines, [Text.UTF8Encoding]::new($false))
    $parsed = Read-V0223TestLog $lines.ToArray()
    $tests = @($parsed.tests)
    $script:steps.Add([ordered]@{name=$Name;command=(@('cargo')+$CargoArgs)-join ' ';started_at=$started.ToString('o');elapsed_ms=([DateTimeOffset]::UtcNow-$started).TotalMilliseconds;exit_code=$code;parse_complete=$parsed.complete;discovered=$tests.Count;passed=@($tests | Where-Object status -eq 'ok').Count;failed=@($tests | Where-Object status -eq 'FAILED').Count;ignored=@($tests | Where-Object status -eq 'ignored').Count;partial_skips=@($lines | Where-Object { $_ -match '^SKIP ' });tests=$tests})
    Write-JsonFile 'execution.json' ([ordered]@{mode='All';steps=$script:steps.ToArray()})
}
function Eval-Target([string]$Name, [string]$Filter) {
    Invoke-EvalStep $Name @('test','--locked','--offline','-j1','-p','zen-agent-app','--features','local-embeddings','--test','v0223_retrieval_eval',$Filter,'--','--nocapture','--test-threads=1')
}
function Test-Targets([string]$Package, [string[]]$Targets) {
    $arguments = @('test','--locked','--offline','-j1','-p',$Package,'--features','local-embeddings')
    foreach ($target in $Targets) { $arguments += @('--test',$target) }
    $arguments + @('--','--nocapture','--test-threads=1')
}
if ($Recheck) {
    Push-Location $repository
    try {
        $recorded = Get-Content -LiteralPath (Join-Path $output 'source-binding.json') -Raw | ConvertFrom-Json
        if ((Source-Binding).sha256 -ne $recorded.sha256) { throw 'qualification.recheck_sources_changed: run a fresh qualification' }
        $componentHashes = Get-Content -LiteralPath (Join-Path $output 'component-sha256.json') -Raw | ConvertFrom-Json
        foreach ($entry in $componentHashes) {
            if ((Get-FileHash -LiteralPath (Join-Path $output $entry.path) -Algorithm SHA256).Hash.ToLowerInvariant() -ne $entry.sha256) { throw "qualification.recheck_input_changed: $($entry.path)" }
        }
        $recordedExecution = Get-Content -LiteralPath (Join-Path $output 'execution.json') -Raw | ConvertFrom-Json
        foreach ($step in $recordedExecution.steps | Where-Object name -ne 'qualification') { $script:steps.Add($step) }
        Write-JsonFile 'execution.json' ([ordered]@{mode='All';steps=$script:steps.ToArray()})
        $env:ZEN_V0223_QUALIFICATION_OUTPUT = $output
        $env:ZEN_V0223_ANSWER_REVIEW = $resolvedReview
        Eval-Target 'qualification' 'qualification_report::write_combined_qualification'
        if ($script:steps[-1].exit_code -ne 0 -or -not $script:steps[-1].parse_complete) { throw 'qualification.recheck_failed_or_unverified' }
        Write-Output (Join-Path $output 'summary.json')
    } finally {
        foreach ($name in $variables) { [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process') }
        Pop-Location
    }
    return
}
Push-Location $repository
try {
    New-Item -ItemType Directory -Force $output | Out-Null
    $binding = Source-Binding
    Write-JsonFile 'source-binding.json' $binding
    $lock = Get-Content -LiteralPath 'packaging/embeddings/v0.22.3/model-lock.json' -Raw | ConvertFrom-Json
    $runtimePlatform = if ($IsWindows) { 'windows-x86_64' } else { 'linux-x86_64' }
    $artifacts = @($lock.artifacts) + @(($lock.runtime_archives | Where-Object platform -eq $runtimePlatform).files)
    Write-JsonFile 'model-artifacts.json' @($artifacts | ForEach-Object {
        $path = Join-Path $resolvedModel $_.path
        [ordered]@{path=$_.path;bytes=(Get-Item -LiteralPath $path).Length;sha256=(Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant();locked_sha256=$_.sha256}
    })
    $env:ZEN_V0223_MODEL_DIR = $resolvedModel
    $env:ZEN_V0223_PERF_WARMUP = '20'
    $env:ZEN_V0223_PERF_SAMPLES = '100'
    $env:ZEN_V0223_QUALIFICATION_OUTPUT = $output
    $env:ZEN_V0223_COMPATIBLE_MANIFEST = $resolvedCompatible
    $env:ZEN_V0223_ANSWER_REVIEW = $resolvedReview
    $env:ZEN_V0223_QUERY_DEV_OUTPUT = Join-Path $output 'dev-query-results.json'
    $env:ZEN_V0223_EVAL_OUTPUT = Join-Path $output 'lexical'
    Eval-Target 'lexical' 'capture_real_lexical_baseline'
    $env:ZEN_V0223_EVAL_OUTPUT = Join-Path $output 'semantic'
    Eval-Target 'semantic' 'semantic_live::'
    $env:ZEN_V0223_HISTORY_EVAL_OUTPUT = Join-Path $output 'history'
    Eval-Target 'history-holdout' 'history_eval::'
    Eval-Target 'history-performance' 'history_performance::'
    Eval-Target 'acceptance-counterexamples' 'acceptance::'
    Eval-Target 'frozen-inputs' 'frozen_'
    Invoke-EvalStep 'domain' @('test','--locked','--offline','-j1','-p','zen-agent-domain','--test','retrieval_text_smoke','--test','retrieval_query_smoke','--','--nocapture','--test-threads=1')
    Invoke-EvalStep 'adapter-unit' @('test','--locked','--offline','-j1','-p','zen-agent-adapters','--features','local-embeddings','--lib','embedding::','--','--nocapture','--test-threads=1')
    Invoke-EvalStep 'app-unit' @('test','--locked','--offline','-j1','-p','zen-agent-app','--features','local-embeddings','--lib','history::references::','--','--nocapture','--test-threads=1')
    Invoke-EvalStep 'adapter-faults' (Test-Targets 'zen-agent-adapters' @('sqlite_memory_runtime_smoke','filesystem_knowledge_smoke','v0223_query_quality','v0223_lexical_adapters','v0223_embedding_runtime','v0223_semantic_store','v0223_history_store','v0223_knowledge_feedback_store','v0223_feedback_tools'))
    Invoke-EvalStep 'app-faults' (Test-Targets 'zen-agent-app' @('v0223_semantic_memory','v0223_history_access','v0223_history_tools','v0223_knowledge_use_tracking','v0223_knowledge_feedback'))
    Invoke-EvalStep 'service-product' (Test-Targets 'zen-agent-service' @('v0223_history_product','v0223_knowledge_feedback_product','v0223_memory_product','v0223_retrieval_product'))
    $catalogue = Get-Content -LiteralPath 'crates/zen-agent-app/tests/fixtures/v0223_retrieval/faults.json' -Raw | ConvertFrom-Json
    $map = @(Get-Content -LiteralPath 'scripts/fixtures/v0223-fault-test-map.json' -Raw | ConvertFrom-Json)
    if ($map.Count -ne 40 -or @($map.case_id | Sort-Object -Unique).Count -ne 40 -or (Compare-Object @($catalogue.cases.case_id | Sort-Object) @($map.case_id | Sort-Object))) { throw 'qualification.fault_map_does_not_match_frozen_catalogue' }
    $cases = @($map | ForEach-Object {
        $entry = $_
        $step = @($script:steps | Where-Object name -eq $entry.step)
        $test = @($step.tests | Where-Object name -eq $entry.test)
        $status = if ($test.Count -ne 1 -or $test[0].status -eq 'ignored') { 'unverified' } elseif ($test[0].status -eq 'ok') { 'pass' } else { 'fail' }
        [ordered]@{case_id=$entry.case_id;status=$status;step=$entry.step;test=$entry.test;mechanism=$entry.mechanism;step_exit_code=$step.exit_code}
    })
    Write-JsonFile 'faults.json' ([ordered]@{cases=$cases;note='40 frozen scenarios mapped to named assertions; multiple scenarios may share a test. Disk-full is SQLite ABORT fault injection, not a physically full volume.'})
    if ((Source-Binding).sha256 -ne $binding.sha256) { throw 'qualification.sources_changed_during_run' }
    if ($resolvedCompatible) { Copy-Item -LiteralPath $resolvedCompatible -Destination (Join-Path $output 'compatible-binary-provenance.json') }
    Write-JsonFile 'component-sha256.json' @(Get-ChildItem -LiteralPath $output -File -Recurse | Where-Object { $_.Name -notin @('execution.json','component-sha256.json') } | ForEach-Object {
        [ordered]@{path=[IO.Path]::GetRelativePath($output,$_.FullName).Replace('\','/');sha256=(Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant()}
    })
    Eval-Target 'qualification' 'qualification_report::write_combined_qualification'
    if (-not (Test-Path -LiteralPath (Join-Path $output 'summary.json'))) { throw 'qualification.summary_missing: inspect execution.json and component logs' }
    if (@($script:steps | Where-Object { $_.exit_code -ne 0 -or -not $_.parse_complete -or $_.discovered -eq 0 -or $_.ignored -ne 0 }).Count -gt 0) { throw "qualification.failed_or_unverified: inspect $output" }
    Write-Output (Join-Path $output 'summary.json')
} finally {
    foreach ($name in $variables) { [Environment]::SetEnvironmentVariable($name,$previous[$name],'Process') }
    Pop-Location
}
