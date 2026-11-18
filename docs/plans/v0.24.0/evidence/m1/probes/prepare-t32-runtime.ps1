#Requires -Version 7.4
$ErrorActionPreference = 'Stop'
$repository = (Get-Location).Path
$pinned = Get-Content -LiteralPath 'packaging/embeddings/v0.22.3/model-lock.json' -Raw | ConvertFrom-Json
if ($pinned.onnxruntime_version -ne '1.22.0') { throw 'Unexpected runtime version' }
$modelRoot = [IO.Path]::GetFullPath((Join-Path $repository 'target/v024-m1/model'))
$allowed = [IO.Path]::GetFullPath((Join-Path $repository 'target/v024-m1')) + [IO.Path]::DirectorySeparatorChar
if (-not $modelRoot.StartsWith($allowed, [StringComparison]::OrdinalIgnoreCase)) { throw 'Invalid model target' }
function Safe-Path([string]$relative) {
    if ([IO.Path]::IsPathRooted($relative) -or $relative.Contains('\') -or
        ($relative.Split('/') | Where-Object { $_ -in @('', '.', '..') })) { throw 'Invalid runtime path' }
    $path = [IO.Path]::GetFullPath((Join-Path $modelRoot $relative))
    if (-not $path.StartsWith($modelRoot + [IO.Path]::DirectorySeparatorChar, [StringComparison]::OrdinalIgnoreCase)) { throw 'Runtime escaped target' }
    $cursor = $path
    while ($cursor.Length -ge $modelRoot.Length) {
        if ((Test-Path -LiteralPath $cursor) -and
            ((Get-Item -LiteralPath $cursor -Force).Attributes -band [IO.FileAttributes]::ReparsePoint)) { throw 'Runtime reparse point' }
        $cursor = [IO.Path]::GetDirectoryName($cursor)
    }
    [IO.Directory]::CreateDirectory([IO.Path]::GetDirectoryName($path)) | Out-Null
    return $path
}
$package = Safe-Path 'downloads/microsoft.ml.onnxruntime.1.22.0.nupkg'
if (-not (Test-Path -LiteralPath $package)) {
    Invoke-WebRequest -Uri 'https://api.nuget.org/v3-flatcontainer/microsoft.ml.onnxruntime/1.22.0/microsoft.ml.onnxruntime.1.22.0.nupkg' -OutFile ($package + '.partial') -TimeoutSec 300
    Move-Item -LiteralPath ($package + '.partial') -Destination $package
}
Write-Output ('Official Microsoft NuGet 1.22.0 archive SHA256: ' + (Get-FileHash -LiteralPath $package).Hash)
$runtime = @($pinned.runtime_archives | Where-Object platform -eq 'windows-x86_64')
if ($runtime.Count -ne 1) { throw 'Invalid runtime manifest' }
$zip = [IO.Compression.ZipFile]::OpenRead($package)
try {
    foreach ($file in $runtime[0].files) {
        $target = Safe-Path $file.path
        if (Test-Path -LiteralPath $target) {
            if ((Get-FileHash -LiteralPath $target).Hash.ToLowerInvariant() -cne $file.sha256) { throw 'Existing runtime digest mismatch' }
            continue
        }
        $name = [IO.Path]::GetFileName($file.path)
        $entries = if ($name.EndsWith('.dll')) {
            @($zip.Entries | Where-Object FullName -eq ('runtimes/win-x64/native/' + $name))
        } else {
            @($zip.Entries | Where-Object { $_.Name -eq $name -or ($name -eq 'LICENSE' -and $_.Name -eq 'LICENSE.txt') })
        }
        $found = $false
        foreach ($entry in $entries) {
            $stream = $entry.Open(); $bytes = [IO.MemoryStream]::new()
            try { $stream.CopyTo($bytes) } finally { $stream.Dispose() }
            $digest = [Convert]::ToHexString([Security.Cryptography.SHA256]::HashData($bytes.ToArray())).ToLowerInvariant()
            if ($digest -ceq $file.sha256) {
                [IO.File]::WriteAllBytes($target, $bytes.ToArray()); $found = $true
            }
            $bytes.Dispose()
            if ($found) { break }
        }
        if (-not $found) { throw ('Official package lacks the EXACT original locked bytes: ' + $name) }
        Write-Output ('Verified original locked runtime file: ' + $file.path)
    }
} finally { $zip.Dispose() }
foreach ($file in $pinned.artifacts) {
    if ((Get-FileHash -LiteralPath (Safe-Path $file.path)).Hash.ToLowerInvariant() -cne $file.sha256) { throw 'Model digest mismatch' }
}
Write-Output ('Verified original locked Windows model and runtime files: ' + $modelRoot)
