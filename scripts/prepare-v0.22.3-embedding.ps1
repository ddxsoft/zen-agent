#Requires -Version 7.4
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Destination,
    [string]$LockFile = (Join-Path $PSScriptRoot '../packaging/embeddings/v0.22.3/model-lock.json')
)
$ErrorActionPreference = 'Stop'
$lock = Get-Content -LiteralPath $LockFile -Raw | ConvertFrom-Json
if ($lock.schema_revision -ne 1 -or $lock.revision -notmatch '^[a-f0-9]{40}$') { throw 'invalid model lock' }
$root = [IO.Path]::GetFullPath($Destination)
[IO.Directory]::CreateDirectory($root) | Out-Null
$prefix = $root.TrimEnd([IO.Path]::DirectorySeparatorChar) + [IO.Path]::DirectorySeparatorChar

function Get-SafePath([string]$Relative) {
    if ([IO.Path]::IsPathRooted($Relative) -or $Relative.Contains('\') -or
        ($Relative.Split('/') | Where-Object { $_ -in @('', '.', '..') })) { throw 'invalid artifact path' }
    $path = [IO.Path]::GetFullPath((Join-Path $root $Relative))
    if (-not $path.StartsWith($prefix, [StringComparison]::OrdinalIgnoreCase)) { throw 'artifact escapes destination' }
    $parent = [IO.Path]::GetDirectoryName($path)
    # Reject existing reparse points anywhere inside the destination.
    $cursor = $path
    while ($cursor.Length -ge $root.Length) {
        if (Test-Path -LiteralPath $cursor) {
            if ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint) { throw 'artifact reparse point' }
        }
        $cursor = [IO.Path]::GetDirectoryName($cursor)
    }
    [IO.Directory]::CreateDirectory($parent) | Out-Null
    return $path
}
function Assert-Digest([string]$Path, [string]$Expected) {
    if ($Expected -notmatch '^[a-f0-9]{64}$' -or
        (Get-FileHash -LiteralPath $Path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $Expected) {
        throw "artifact.digest_mismatch: $Path"
    }
}
function Get-LockedDownload($Artifact, [string]$ExpectedPrefix) {
    if (-not $Artifact.url.StartsWith($ExpectedPrefix, [StringComparison]::Ordinal)) { throw 'download URL is outside locked source' }
    $path = Get-SafePath $Artifact.path
    if (-not (Test-Path -LiteralPath $path)) {
        $partial = Get-SafePath ($Artifact.path + '.partial')
        Invoke-WebRequest -Uri $Artifact.url -OutFile $partial -TimeoutSec 120
        Assert-Digest $partial $Artifact.sha256
        Move-Item -LiteralPath $partial -Destination $path
    }
    Assert-Digest $path $Artifact.sha256
    return $path
}
foreach ($artifact in $lock.artifacts) {
    $null = Get-LockedDownload $artifact "https://huggingface.co/$($lock.model_id)/resolve/$($lock.revision)/"
}
foreach ($archive in $lock.runtime_archives) {
    $archivePath = Get-LockedDownload $archive "https://github.com/microsoft/onnxruntime/releases/download/v$($lock.onnxruntime_version)/"
    $missing = @($archive.files | Where-Object { -not (Test-Path -LiteralPath (Get-SafePath $_.path)) })
    if ($missing.Count -gt 0) {
        if ($archive.path.EndsWith('.zip')) {
            $zip = [IO.Compression.ZipFile]::OpenRead($archivePath)
            try {
                foreach ($file in $missing) {
                    $entry = $zip.GetEntry($file.entry)
                    if ($null -eq $entry) { throw "missing archive member: $($file.entry)" }
                    $input = $entry.Open()
                    $output = [IO.File]::Create((Get-SafePath $file.path))
                    try { $input.CopyTo($output) } finally { $input.Dispose(); $output.Dispose() }
                }
            } finally { $zip.Dispose() }
        } elseif ($archive.path.EndsWith('.tgz')) {
            $stream = [IO.File]::OpenRead($archivePath)
            $gzip = [IO.Compression.GZipStream]::new($stream, [IO.Compression.CompressionMode]::Decompress)
            $tar = [System.Formats.Tar.TarReader]::new($gzip)
            try {
                while ($null -ne ($entry = $tar.GetNextEntry())) {
                    foreach ($file in $missing | Where-Object { $_.entry -ceq $entry.Name }) {
                        if ($entry.EntryType -notin @([System.Formats.Tar.TarEntryType]::RegularFile, [System.Formats.Tar.TarEntryType]::V7RegularFile)) { throw 'invalid archive entry type' }
                        $output = [IO.File]::Create((Get-SafePath $file.path))
                        try { $entry.DataStream.CopyTo($output) } finally { $output.Dispose() }
                    }
                }
            } finally { $tar.Dispose(); $gzip.Dispose(); $stream.Dispose() }
        } else { throw 'unsupported runtime archive' }
    }
    foreach ($file in $archive.files) { Assert-Digest (Get-SafePath $file.path) $file.sha256 }
}
Write-Output "Verified locked local artifacts: $root"
