[CmdletBinding()]
param(
    [Parameter(Mandatory = $true)]
    [string]$ProfileDir,

    [Parameter(Mandatory = $true)]
    [string]$OutputPath
)

$ErrorActionPreference = 'Stop'

function Get-LowerSha256 {
    param([Parameter(Mandatory = $true)][byte[]]$Bytes)

    $sha = [System.Security.Cryptography.SHA256]::Create()
    try {
        return [Convert]::ToHexString($sha.ComputeHash($Bytes)).ToLowerInvariant()
    }
    finally {
        $sha.Dispose()
    }
}

function Add-PromotionKey {
    param(
        [System.Collections.Generic.List[object]]$Keys,
        [Parameter(Mandatory = $true)][string]$Provider,
        [Parameter(Mandatory = $true)][string]$Model
    )

    $providerId = $Provider.Trim()
    $modelId = $Model.Trim()
    if ([string]::IsNullOrWhiteSpace($providerId)) {
        throw 'calibration promotion provider_id must be nonblank'
    }
    if ([string]::IsNullOrWhiteSpace($modelId)) {
        throw 'calibration promotion model_id must be nonblank'
    }
    if ($providerId -eq 'stub') {
        throw 'stub providers cannot be calibration promotion keys'
    }
    $Keys.Add([ordered]@{
        provider_id = $providerId
        model_id = $modelId
        estimator_revision = 1
    })
}

$resolvedProfile = (Resolve-Path -LiteralPath $ProfileDir).Path
$servicePath = Join-Path $resolvedProfile 'service.json'
if (-not (Test-Path -LiteralPath $servicePath -PathType Leaf)) {
    throw "service.json not found under profile directory: $resolvedProfile"
}

$serviceBytes = [System.IO.File]::ReadAllBytes($servicePath)
$service = [System.Text.Encoding]::UTF8.GetString($serviceBytes) | ConvertFrom-Json -Depth 100
if ($null -eq $service.chat_model) {
    throw 'service.json must contain chat_model'
}
if ($service.chat_model.PSObject.Properties.Name -contains 'api_key' -and
    -not [string]::IsNullOrWhiteSpace([string]$service.chat_model.api_key)) {
    throw 'inline credential values are forbidden in service.json'
}

$keys = [System.Collections.Generic.List[object]]::new()
Add-PromotionKey -Keys $keys -Provider ([string]$service.chat_model.provider) -Model ([string]$service.chat_model.model)

$fallback = $service.chat_model.reliability.fallback
if ($null -ne $fallback -and $fallback.enabled -eq $true) {
    foreach ($route in @($fallback.routes)) {
        if ($route.PSObject.Properties.Name -contains 'api_key' -and
            -not [string]::IsNullOrWhiteSpace([string]$route.api_key)) {
            throw 'inline credential values are forbidden in fallback routes'
        }
        Add-PromotionKey -Keys $keys -Provider ([string]$route.provider) -Model ([string]$route.model)
    }
}

$sorted = @($keys | Sort-Object provider_id, model_id, estimator_revision)
if ($sorted.Count -eq 0) {
    throw 'calibration promotion key set must not be empty'
}
$seen = [System.Collections.Generic.HashSet[string]]::new([System.StringComparer]::Ordinal)
foreach ($key in $sorted) {
    if ($key.estimator_revision -ne 1) {
        throw "unsupported estimator revision: $($key.estimator_revision)"
    }
    $identity = "$($key.provider_id)`n$($key.model_id)`n$($key.estimator_revision)"
    if (-not $seen.Add($identity)) {
        throw "duplicate calibration promotion key: $($key.provider_id)/$($key.model_id)"
    }
}

$manifest = [ordered]@{
    schema_revision = 1
    source_profile_sha256 = Get-LowerSha256 -Bytes $serviceBytes
    keys = $sorted
}
$json = $manifest | ConvertTo-Json -Depth 10
$outputParent = Split-Path -Parent $OutputPath
if (-not [string]::IsNullOrWhiteSpace($outputParent)) {
    [System.IO.Directory]::CreateDirectory((Join-Path (Get-Location) $outputParent)) | Out-Null
}
[System.IO.File]::WriteAllText(
    (Join-Path (Get-Location) $OutputPath),
    "$json`n",
    [System.Text.UTF8Encoding]::new($false)
)
