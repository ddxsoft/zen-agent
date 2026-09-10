[CmdletBinding()]
param()

Set-StrictMode -Version Latest
$ErrorActionPreference = 'Stop'
$repo = [IO.Path]::GetFullPath((Join-Path $PSScriptRoot '..'))
$validator = Join-Path $PSScriptRoot 'validate-v0.20.0-m0-evidence.ps1'
$contract = Get-Content -Raw -LiteralPath (Join-Path $PSScriptRoot 'fixtures/v0200-m0-platform-feasibility-contract.json') | ConvertFrom-Json
$candidateSha = 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa'
$tempRoot = Join-Path ([IO.Path]::GetTempPath()) ("zen-m0-validator-{0}" -f [guid]::NewGuid().ToString('N'))

function Assert-Validator([bool]$Condition, [string]$Reason) {
    if (-not $Condition) { throw "m0.evidence_validator_test.$Reason" }
}

function New-BlockedEvidence([string]$Platform, [string]$HostOs, [string]$Path) {
    $required = @($contract.runners | Where-Object { $_.platform -eq $Platform })[0].required_scenarios
    $scenarios = @($required | ForEach-Object {
        [ordered]@{
            id = [string]$_
            outcome = 'BLOCKED'
            exit_code = 1
            started_at = '2026-09-11T00:00:00Z'
            finished_at = '2026-09-11T00:00:01Z'
            raw_output_sha256 = ('0' * 64)
        }
    })
    $doc = [ordered]@{
        schema_revision = 'v0.20.0-m0-feasibility-v1'
        platform = $Platform
        status = 'BLOCKED'
        candidate_sha = $candidateSha
        dirty_paths = @()
        runner = [ordered]@{
            os = $HostOs
            os_build_or_kernel = 'test'
            architecture = 'test'
            identity = 'unprotected-local-runner'
            toolchain = 'test'
        }
        mechanism = [ordered]@{
            filesystem = 'test'
            network = 'test'
            process = 'test'
            resources = 'test'
        }
        scenarios = $scenarios
        cleanup = [ordered]@{ status = 'PASS'; remaining_artifacts = @() }
        blocked_reason = 'validator_negative_test'
    }
    [IO.File]::WriteAllText($Path, ($doc | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
}

function Invoke-Validator([hashtable]$Paths) {
    $previous = $ErrorActionPreference
    try {
        $ErrorActionPreference = 'Continue'
        $output = & (Join-Path $PSHOME 'pwsh.exe') -NoProfile -File $validator `
            -CandidateSha $candidateSha `
            -DockerWindowsPath $Paths.docker_windows `
            -DockerLinuxPath $Paths.docker_linux `
            -WindowsNativePath $Paths.windows_native `
            -LinuxNativePath $Paths.linux_native 2>&1
        return [pscustomobject]@{ ExitCode = $LASTEXITCODE; Output = ($output -join "`n") }
    } finally {
        $ErrorActionPreference = $previous
    }
}

New-Item -ItemType Directory -Path $tempRoot | Out-Null
try {
    $paths = @{
        docker_windows = Join-Path $tempRoot 'docker-windows.json'
        docker_linux = Join-Path $tempRoot 'docker-linux.json'
        windows_native = Join-Path $tempRoot 'windows-native.json'
        linux_native = Join-Path $tempRoot 'linux-native.json'
    }
    New-BlockedEvidence 'docker' 'Windows' $paths.docker_windows
    New-BlockedEvidence 'docker' 'Linux' $paths.docker_linux
    New-BlockedEvidence 'windows_native' 'Windows' $paths.windows_native
    New-BlockedEvidence 'linux_native' 'Linux' $paths.linux_native

    $blocked = Invoke-Validator $paths
    Assert-Validator ($blocked.ExitCode -eq 2 -and $blocked.Output.Contains('status=BLOCKED')) 'blocked_join_not_preserved'

    $badSha = Get-Content -Raw -LiteralPath $paths.windows_native | ConvertFrom-Json
    $badSha.candidate_sha = 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb'
    [IO.File]::WriteAllText($paths.windows_native, ($badSha | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
    $shaResult = Invoke-Validator $paths
    Assert-Validator ($shaResult.ExitCode -eq 1 -and $shaResult.Output.Contains('candidate_sha:windows_native')) 'sha_mutation_accepted'
    New-BlockedEvidence 'windows_native' 'Windows' $paths.windows_native

    $badSchema = Get-Content -Raw -LiteralPath $paths.linux_native | ConvertFrom-Json
    $badSchema | Add-Member -NotePropertyName unexpected -NotePropertyValue $true
    [IO.File]::WriteAllText($paths.linux_native, ($badSchema | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
    $schemaResult = Invoke-Validator $paths
    Assert-Validator ($schemaResult.ExitCode -eq 1 -and $schemaResult.Output.Contains('unknown_or_missing_fields:linux_native')) 'unknown_field_accepted'
    New-BlockedEvidence 'linux_native' 'Linux' $paths.linux_native

    $unbounded = Get-Content -Raw -LiteralPath $paths.linux_native | ConvertFrom-Json
    $unbounded.blocked_reason = 'x' * 513
    [IO.File]::WriteAllText($paths.linux_native, ($unbounded | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
    $boundedResult = Invoke-Validator $paths
    Assert-Validator ($boundedResult.ExitCode -eq 1 -and $boundedResult.Output.Contains('blocked_reason_length:linux_native')) 'unbounded_reason_accepted'
    New-BlockedEvidence 'linux_native' 'Linux' $paths.linux_native

    $falsePass = Get-Content -Raw -LiteralPath $paths.docker_windows | ConvertFrom-Json
    $falsePass.status = 'PASS'
    $falsePass.blocked_reason = ''
    foreach ($scenario in $falsePass.scenarios) { $scenario.outcome = 'PASS'; $scenario.exit_code = 0 }
    $falsePass.runner.identity = 'claimed-protected-runner'
    [IO.File]::WriteAllText($paths.docker_windows, ($falsePass | ConvertTo-Json -Depth 8), [Text.UTF8Encoding]::new($false))
    $provenanceResult = Invoke-Validator $paths
    Assert-Validator ($provenanceResult.ExitCode -eq 1 -and $provenanceResult.Output.Contains('provenance_missing:docker')) 'unproven_pass_accepted'

    Write-Output 'v0.20.0 M0 evidence validator tests status=PASS cases=5'
} finally {
    if (Test-Path -LiteralPath $tempRoot) {
        Remove-Item -LiteralPath $tempRoot -Recurse -Force
    }
}
