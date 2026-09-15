[CmdletBinding()]
param(
    [string[]]$Package = @()
)

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'

$workspaceRoot = Split-Path -Parent $PSScriptRoot
Push-Location -LiteralPath $workspaceRoot

try {
    $metadataJson = & cargo metadata --no-deps --format-version 1
    if ($LASTEXITCODE -ne 0) {
        throw "cargo metadata failed with exit code $LASTEXITCODE"
    }
    $metadata = ($metadataJson -join [Environment]::NewLine) | ConvertFrom-Json

    $workspaceMemberIds = @($metadata.workspace_members)
    $workspacePackages = @(
        $metadata.packages |
            Where-Object { $workspaceMemberIds -contains $_.id } |
            Sort-Object -Property name
    )

    if ($workspacePackages.Count -eq 0) {
        throw 'cargo metadata returned no workspace packages'
    }

    # pwsh -File passes comma-separated names as one string, whereas callers
    # inside PowerShell can pass an array. Support both with identical scope.
    $requestedPackages = @(
        $Package | ForEach-Object { $_.Split(',') } |
            ForEach-Object { $_.Trim() } | Sort-Object -Unique
    )
    foreach ($name in $requestedPackages) {
        if ($name -notin $workspacePackages.name) {
            throw "unknown workspace package: $name"
        }
    }
    if ($requestedPackages.Count -gt 0) {
        $workspacePackages = @($workspacePackages | Where-Object { $_.name -in $requestedPackages })
    }

    $checkedRoots = 0
    foreach ($workspacePackage in $workspacePackages) {
        if ($workspacePackage.edition -notin @('2015', '2018', '2021', '2024')) {
            throw "unsupported Rust edition for $($workspacePackage.name): $($workspacePackage.edition)"
        }
        $roots = @($workspacePackage.targets | ForEach-Object { $_.src_path } | Sort-Object -Unique)
        if ($roots.Count -eq 0 -or @($roots | Where-Object { [string]::IsNullOrWhiteSpace($_) }).Count -gt 0) {
            throw "cargo metadata returned no Rust target roots for $($workspacePackage.name)"
        }
        Write-Host "Checking Rust formatting for $($workspacePackage.name) ($($roots.Count) target roots)..."
        # Bound the native command line on Windows; rustfmt still traverses
        # modules from every Cargo target root, just as Cargo fmt does.
        for ($offset = 0; $offset -lt $roots.Count; $offset += 8) {
            $end = [Math]::Min($offset + 7, $roots.Count - 1)
            $batch = @($roots[$offset..$end])
            & rustfmt --edition $workspacePackage.edition --check @batch
            if ($LASTEXITCODE -ne 0) {
                throw "rustfmt failed for $($workspacePackage.name) with exit code $LASTEXITCODE"
            }
        }
        $checkedRoots += $roots.Count
    }

    Write-Host "Workspace formatting passed for $($workspacePackages.Count) packages, $checkedRoots target roots (batch limit 8)."
}
finally {
    Pop-Location
}
