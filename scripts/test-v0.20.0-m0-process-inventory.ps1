[CmdletBinding()]
param(
    [string]$InventoryPath = ''
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
if ([string]::IsNullOrWhiteSpace($InventoryPath)) {
    $InventoryPath = Join-Path $PSScriptRoot 'fixtures/v0200-m0-process-inventory.json'
} elseif (-not [IO.Path]::IsPathRooted($InventoryPath)) {
    $InventoryPath = Join-Path $repo $InventoryPath
}
$InventoryPath = [IO.Path]::GetFullPath($InventoryPath)

function Assert-M0Inventory([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m0.inventory.$Reason" }
}

Assert-M0Inventory (Test-Path -LiteralPath $InventoryPath -PathType Leaf) 'fixture_missing'
$fixture = Get-Content -Raw -LiteralPath $InventoryPath | ConvertFrom-Json
Assert-M0Inventory ($fixture.schema_revision -eq 'v0.20.0-m0-process-inventory-v1') 'schema_revision'

$required = @(
    'native_shell',
    'local_skill_executable',
    'local_plugin_executable',
    'mcp_stdio_session',
    'managed_runtime_version_probe',
    'readonly_git_query',
    'windows_test_junction_helper'
)
$ids = @($fixture.entries | ForEach-Object { [string]$_.id })
Assert-M0Inventory ($ids.Count -eq (@($ids | Select-Object -Unique).Count)) 'duplicate_id'
Assert-M0Inventory ((@($ids | Sort-Object) -join "`n") -eq (@($required | Sort-Object) -join "`n")) 'required_ids'

$owned = [Collections.Generic.HashSet[string]]::new([StringComparer]::Ordinal)
foreach ($entry in @($fixture.entries)) {
    $relativePath = ([string]$entry.path).Replace('/', [IO.Path]::DirectorySeparatorChar)
    $path = [IO.Path]::GetFullPath((Join-Path $repo $relativePath))
    $repoPrefix = $repo.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar
    Assert-M0Inventory ($path.StartsWith($repoPrefix, [StringComparison]::OrdinalIgnoreCase)) "path_escape:$($entry.id)"
    Assert-M0Inventory (Test-Path -LiteralPath $path -PathType Leaf) "path_missing:$($entry.id)"
    Assert-M0Inventory (@($entry.anchors).Count -gt 0) "anchors_empty:$($entry.id)"
    $text = Get-Content -Raw -LiteralPath $path
    foreach ($anchor in @($entry.anchors)) {
        $anchorText = [string]$anchor
        Assert-M0Inventory ($text.Contains($anchorText)) "anchor_missing:$($entry.id):$anchorText"
        $key = ([string]$entry.path).Replace('\', '/') + "`n" + $anchorText
        Assert-M0Inventory ($owned.Add($key)) "duplicate_anchor_owner:$($entry.id)"
    }
    if ([bool]$entry.production) {
        Assert-M0Inventory ([string]$entry.execution_mode -in @('OneShot', 'ProcessSession')) "execution_mode:$($entry.id)"
        Assert-M0Inventory (-not [string]::IsNullOrWhiteSpace([string]$entry.target_operation_kind)) "operation_kind:$($entry.id)"
        Assert-M0Inventory ([string]$entry.migration_milestone -match '^M[15]$') "migration_milestone:$($entry.id)"
    }
}

$sourceFiles = @(
    git -C $repo ls-files -- 'crates/**/src/**/*.rs' 'crates/**/src/*.rs' 'bins/**/src/**/*.rs' 'bins/**/src/*.rs' '**/build.rs'
)
Assert-M0Inventory ($sourceFiles.Count -gt 0) 'zero_source_discovery'

$constructorPattern = '(?<!clap::)(?:std::process::|tokio::process::)?Command::new\([^\r\n]*'
$discovered = [Collections.Generic.List[string]]::new()
foreach ($relative in $sourceFiles) {
    $normalized = ([string]$relative).Replace('\', '/')
    $path = Join-Path $repo (([string]$relative).Replace('/', [IO.Path]::DirectorySeparatorChar))
    $text = Get-Content -Raw -LiteralPath $path
    foreach ($match in [regex]::Matches($text, $constructorPattern)) {
        $anchor = $match.Value.Trim()
        $key = $normalized + "`n" + $anchor
        $discovered.Add($key)
        Assert-M0Inventory ($owned.Contains($key)) "unowned_spawn:${normalized}:$anchor"
    }
    foreach ($token in @('CommandBuilder', 'portable_pty', 'CreateProcess', 'ShellExecute')) {
        if ($text.Contains($token) -and -not (@($fixture.entries | Where-Object { $_.path -eq $normalized -and @($_.anchors | Where-Object { ([string]$_).Contains($token) }).Count -gt 0 }).Count -gt 0)) {
            Assert-M0Inventory $false "unowned_process_api:${normalized}:$token"
        }
    }
}

Assert-M0Inventory ($discovered.Count -eq $owned.Count) "discovery_count:$($discovered.Count):$($owned.Count)"

$automationFiles = @(git -C $repo ls-files -- 'scripts/*.ps1' 'scripts/*.sh')
Assert-M0Inventory ($automationFiles.Count -gt 0) 'zero_automation_discovery'

$production = @($fixture.entries | Where-Object { [bool]$_.production }).Count
$excluded = @($fixture.entries | Where-Object { -not [bool]$_.production }).Count
Write-Output "v0.20.0 M0 process inventory status=PASS production_families=$production excluded_helpers=$excluded automation_files=$($automationFiles.Count)"
