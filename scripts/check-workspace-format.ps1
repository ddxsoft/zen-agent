[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$workspaceRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $workspaceRoot

try {
    $metadata = cargo metadata --no-deps --format-version 1 | ConvertFrom-Json
    if ($LASTEXITCODE -ne 0) {
        throw "cargo metadata failed with exit code $LASTEXITCODE"
    }

    $workspaceMemberIds = @($metadata.workspace_members)
    $workspacePackages = @(
        $metadata.packages |
            Where-Object { $workspaceMemberIds -contains $_.id } |
            Sort-Object -Property name
    )

    if ($workspacePackages.Count -eq 0) {
        throw 'cargo metadata returned no workspace packages'
    }

    foreach ($package in $workspacePackages) {
        Write-Host "Checking Rust formatting for $($package.name)..."
        cargo fmt --package $package.name --check
        if ($LASTEXITCODE -ne 0) {
            throw "cargo fmt failed for $($package.name) with exit code $LASTEXITCODE"
        }
    }

    Write-Host "Workspace formatting passed for $($workspacePackages.Count) packages."
}
finally {
    Pop-Location
}
