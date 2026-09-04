Set-StrictMode -Version Latest

function Write-V0192M5BlockedDiagnostic {
  param(
    [Parameter(Mandatory)][string]$Path,
    [Parameter(Mandatory)][string]$SourceSha,
    [Parameter(Mandatory)][string]$FailureReason,
    [Parameter(Mandatory)][uint32]$RequiredValidTerminalAttempts,
    [Parameter(Mandatory)][uint32]$MaximumDispatchedAttempts,
    [Parameter(Mandatory)][uint32]$DispatchedAttemptCount,
    [Parameter(Mandatory)][uint32]$ValidTerminalAttemptCount,
    [Parameter(Mandatory)][uint32]$RecoverableFailureCount,
    [Parameter(Mandatory)][hashtable]$RecoverableFailureReasonCounts
  )

  if ($SourceSha -cnotmatch '^[0-9a-f]{40}$') { throw 'blocked_diagnostic.source_sha' }
  if ($FailureReason -cnotmatch '^[a-z0-9_]{1,128}$') { throw 'blocked_diagnostic.failure_reason' }
  if ($RequiredValidTerminalAttempts -ne 32) { throw 'blocked_diagnostic.required_valid_count' }
  if ($MaximumDispatchedAttempts -ne 48) { throw 'blocked_diagnostic.maximum_dispatched_count' }
  $isBudgetExhaustion = $FailureReason -ceq 'retry_budget_exhausted' -and
    $RecoverableFailureCount -eq 17
  if ($ValidTerminalAttemptCount -gt $RequiredValidTerminalAttempts -or
      ($RecoverableFailureCount -gt 16 -and -not $isBudgetExhaustion) -or
      $DispatchedAttemptCount -gt $MaximumDispatchedAttempts -or
      $DispatchedAttemptCount -ne ($ValidTerminalAttemptCount + $RecoverableFailureCount)) {
    throw 'blocked_diagnostic.counts'
  }

  $reasonKeys = @('provider_call_transient', 'invalid_usage_timeout', 'invalid_usage_unknown')
  $actualKeys = @($RecoverableFailureReasonCounts.Keys | Sort-Object)
  if (($actualKeys -join '|') -cne (($reasonKeys | Sort-Object) -join '|')) {
    throw 'blocked_diagnostic.reason_counts'
  }
  [uint32]$reasonTotal = 0
  foreach ($reasonKey in $reasonKeys) {
    $value = $RecoverableFailureReasonCounts[$reasonKey]
    if ($null -eq $value -or [string]$value -notmatch '^(0|[1-9][0-9]*)$') {
      throw 'blocked_diagnostic.reason_counts'
    }
    try { [uint32]$count = [Convert]::ToUInt32([string]$value, [Globalization.CultureInfo]::InvariantCulture) }
    catch { throw 'blocked_diagnostic.reason_counts' }
    if ($count -gt ([uint32]::MaxValue - $reasonTotal)) { throw 'blocked_diagnostic.reason_counts' }
    $reasonTotal += $count
  }
  if ($reasonTotal -ne $RecoverableFailureCount) { throw 'blocked_diagnostic.reason_counts' }

  $parent = Split-Path -Parent ([IO.Path]::GetFullPath($Path))
  [IO.Directory]::CreateDirectory($parent) | Out-Null
  $value = [ordered]@{
    schema_revision = 2
    status = 'BLOCKED'
    canary_source_sha = $SourceSha
    failure_reason = $FailureReason
    required_valid_terminal_attempts = $RequiredValidTerminalAttempts
    maximum_dispatched_attempts = $MaximumDispatchedAttempts
    dispatched_attempt_count = $DispatchedAttemptCount
    valid_terminal_attempt_count = $ValidTerminalAttemptCount
    recoverable_failure_count = $RecoverableFailureCount
    recoverable_failure_reason_counts = [ordered]@{
      provider_call_transient = [uint32]$RecoverableFailureReasonCounts.provider_call_transient
      invalid_usage_timeout = [uint32]$RecoverableFailureReasonCounts.invalid_usage_timeout
      invalid_usage_unknown = [uint32]$RecoverableFailureReasonCounts.invalid_usage_unknown
    }
    partial_events_persisted = $false
  }
  $json = ($value | ConvertTo-Json -Depth 4).Replace("`r`n", "`n").Replace("`r", "`n")
  [IO.File]::WriteAllText($Path, ($json + "`n"), [Text.UTF8Encoding]::new($false))
}
