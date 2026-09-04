Set-StrictMode -Version Latest

function Write-V0192M5BlockedDiagnostic {
  param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$SourceSha,
    [Parameter(Mandatory)][string]$FailureReason,
    [Parameter(Mandatory)][uint32]$RequiredTerminalAttempts,
    [Parameter(Mandatory)][uint32]$CompletedTerminalAttempts,
    [Parameter(Mandatory)][uint32]$FailedOrdinal
  )

  if ($SourceSha -cnotmatch '^[0-9a-f]{40}$') { throw 'blocked_diagnostic.source_sha' }
  if ($FailureReason -cnotmatch '^[a-z0-9_]{1,128}$') { throw 'blocked_diagnostic.failure_reason' }
  if ($RequiredTerminalAttempts -ne 32) { throw 'blocked_diagnostic.required_count' }
  if ($CompletedTerminalAttempts -ge $RequiredTerminalAttempts) { throw 'blocked_diagnostic.completed_count' }
  if ($FailedOrdinal -ne ($CompletedTerminalAttempts + 1)) { throw 'blocked_diagnostic.failed_ordinal' }

  $parent = Split-Path -Parent ([IO.Path]::GetFullPath($Path))
  [IO.Directory]::CreateDirectory($parent) | Out-Null
  $value = [ordered]@{
    schema_revision = 1
    status = 'BLOCKED'
    canary_source_sha = $SourceSha
    failure_reason = $FailureReason
    required_terminal_attempts = $RequiredTerminalAttempts
    completed_terminal_attempts = $CompletedTerminalAttempts
    failed_ordinal = $FailedOrdinal
    partial_events_persisted = $false
  }
  $json = ($value | ConvertTo-Json -Depth 4).Replace("`r`n", "`n").Replace("`r", "`n")
  [IO.File]::WriteAllText($Path, ($json + "`n"), [Text.UTF8Encoding]::new($false))
}
