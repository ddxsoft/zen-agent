#Requires -Version 7.4
param([switch]$UseExactBytesFallback)
$ErrorActionPreference = 'Stop'
$repository = (Get-Location).Path
$manifest = Join-Path $repository 'packaging/embeddings/v0.22.3/model-lock.json'
$pinned = Get-Content -LiteralPath $manifest -Raw | ConvertFrom-Json
$pinned.runtime_archives = @($pinned.runtime_archives | Where-Object platform -eq 'windows-x86_64')
if ($pinned.runtime_archives.Count -ne 1) { throw 'Expected exactly one locked Windows runtime' }
$modelRoot = [IO.Path]::GetFullPath((Join-Path $repository 'target/v024-m1/model'))
$allowedPrefix = [IO.Path]::GetFullPath((Join-Path $repository 'target/v024-m1')) + [IO.Path]::DirectorySeparatorChar
if (-not $modelRoot.StartsWith($allowedPrefix, [StringComparison]::OrdinalIgnoreCase)) {
    throw 'Model destination escaped the M1 target'
}
[IO.Directory]::CreateDirectory($modelRoot) | Out-Null
if ($UseExactBytesFallback) {
    # Optional exact-byte fallback, prepared while investigating a 404 (later
    # traced to the runtime archive). This immutable official revision
    # publishes the identical model digest; every byte still must match the
    # ORIGINAL manifest. Do not change model identity, calibration or hashes.
    $retrievalRevision = '5697a65b0a002a92fe8c4fc9d495303ffff9c7d2'
    foreach ($artifact in $pinned.artifacts | Where-Object path -ne 'MODEL_CARD.md') {
        if ($artifact.path -notin @('model.onnx','tokenizer.json','config.json','tokenizer_config.json')) {
            throw 'Unexpected fallback artifact'
        }
        $path = Join-Path $modelRoot $artifact.path
        if (-not (Test-Path -LiteralPath $path)) {
            $partial = $path + '.partial'
            Invoke-WebRequest -Uri "https://huggingface.co/intfloat/multilingual-e5-small/resolve/$retrievalRevision/onnx/$($artifact.path)?download=true" -OutFile $partial -TimeoutSec 600
            if ((Get-FileHash -LiteralPath $partial -Algorithm SHA256).Hash.ToLowerInvariant() -cne $artifact.sha256) {
                throw ('Fallback does not match original locked digest: ' + $artifact.path)
            }
            Move-Item -LiteralPath $partial -Destination $path
        }
        if ((Get-FileHash -LiteralPath $path -Algorithm SHA256).Hash.ToLowerInvariant() -cne $artifact.sha256) {
            throw ('Existing artifact does not match original locked digest: ' + $artifact.path)
        }
    }
}
$windowsLock = Join-Path $repository 'target/v024-m1/model-lock-windows.json'
$pinned | ConvertTo-Json -Depth 20 | Set-Content -LiteralPath $windowsLock -Encoding utf8
# Reuse the repository provisioner: fixed URLs, SHA256 checks, reparse/path
# validation and only the locked archive members. The source lock is unchanged.
& (Join-Path $repository 'scripts/prepare-v0.22.3-embedding.ps1') -Destination $modelRoot -LockFile $windowsLock
