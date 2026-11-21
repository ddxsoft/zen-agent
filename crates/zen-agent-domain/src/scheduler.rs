use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

macro_rules! scheduler_code_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $code),+ }
            }

            pub fn parse(value: &str) -> anyhow::Result<Self> {
                match value {
                    $($code => Ok(Self::$variant)),+,
                    other => anyhow::bail!("unknown {} code: {other}", stringify!($name)),
                }
            }
        }
    };
}

scheduler_code_enum! {
    pub enum SchedulerWorkKind {
        BackgroundJob => "BACKGROUND_JOB",
        RecurringTrigger => "RECURRING_TRIGGER",
        ScheduledAutomation => "SCHEDULED_AUTOMATION",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SchedulerWorkRef {
    pub kind: SchedulerWorkKind,
    pub work_id: String,
}

impl SchedulerWorkRef {
    pub fn new(kind: SchedulerWorkKind, work_id: impl Into<String>) -> anyhow::Result<Self> {
        let work_id = work_id.into().trim().to_owned();
        anyhow::ensure!(!work_id.is_empty(), "scheduler work id is required");
        anyhow::ensure!(
            work_id.chars().count() <= 512,
            "scheduler work id exceeds 512 characters"
        );
        Ok(Self { kind, work_id })
    }
}

scheduler_code_enum! {
    pub enum SchedulerOperatorAction {
        Retry => "RETRY",
        Cancel => "CANCEL",
        RecoverStalePreview => "RECOVER_STALE_PREVIEW",
        RecoverStaleApply => "RECOVER_STALE_APPLY",
    }
}

scheduler_code_enum! {
    pub enum SchedulerOperationResultCode {
        Applied => "APPLIED",
        NotFound => "NOT_FOUND",
        InvalidState => "INVALID_STATE",
        StaleExpectation => "STALE_EXPECTATION",
        PreviewExpired => "PREVIEW_EXPIRED",
        UnsupportedKind => "UNSUPPORTED_KIND",
    }
}

scheduler_code_enum! {
    pub enum SchedulerMutationOutcome {
        Applied => "APPLIED",
        StaleFence => "STALE_FENCE",
        NotFound => "NOT_FOUND",
        InvalidState => "INVALID_STATE",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SchedulerClaim {
    pub work_kind: SchedulerWorkKind,
    pub work_id: String,
    pub holder_id: String,
    pub attempt_no: u32,
    pub lease_expires_at: OffsetDateTime,
    pub fencing_token: u64,
}

scheduler_code_enum! {
    pub enum SchedulerClaimOutcome {
        Claimed => "CLAIMED",
        AlreadyClaimed => "ALREADY_CLAIMED",
        NotDue => "NOT_DUE",
        Terminal => "TERMINAL",
        RecoveryRequired => "RECOVERY_REQUIRED",
    }
}

scheduler_code_enum! {
    pub enum SchedulerExecutionState {
        Ready => "READY",
        Claimed => "CLAIMED",
        Executing => "EXECUTING",
        Succeeded => "SUCCEEDED",
        RetryScheduled => "RETRY_SCHEDULED",
        DeadLettered => "DEAD_LETTERED",
        RecoveryRequired => "RECOVERY_REQUIRED",
        Canceled => "CANCELED",
    }
}

impl SchedulerExecutionState {
    pub fn can_transition_to(self, next: Self) -> bool {
        use SchedulerExecutionState::*;
        matches!(
            (self, next),
            (Ready, Claimed | Canceled)
                | (Claimed, Executing | RetryScheduled | RecoveryRequired)
                | (
                    Executing,
                    Succeeded | RetryScheduled | DeadLettered | RecoveryRequired
                )
                | (RetryScheduled, Claimed | Canceled)
        )
    }
}

scheduler_code_enum! {
    pub enum SchedulerFailureClass {
        RetryableDependency => "RETRYABLE_DEPENDENCY",
        PermanentInput => "PERMANENT_INPUT",
        PolicyBlocked => "POLICY_BLOCKED",
        LeaseLost => "LEASE_LOST",
        OutcomeUnknown => "OUTCOME_UNKNOWN",
    }
}

scheduler_code_enum! {
    pub enum SchedulerRetryDisposition {
        NoRetry => "NO_RETRY",
        RetryScheduled => "RETRY_SCHEDULED",
        DeadLettered => "DEAD_LETTERED",
        RecoveryRequired => "RECOVERY_REQUIRED",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BackgroundJobExecutionRecord {
    pub background_job_id: crate::BackgroundJobId,
    pub execution_state: SchedulerExecutionState,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub next_attempt_at: Option<OffsetDateTime>,
    pub claimed_by: Option<String>,
    pub lease_expires_at: Option<OffsetDateTime>,
    pub last_heartbeat_at: Option<OffsetDateTime>,
    pub fencing_token: u64,
    pub execution_timeout_at: Option<OffsetDateTime>,
    pub last_error_code: Option<String>,
    pub failure_class: Option<SchedulerFailureClass>,
    pub dead_lettered_at: Option<OffsetDateTime>,
    pub recovery_note: Option<String>,
}

scheduler_code_enum! {
    pub enum SchedulerRecoveryReasonCode {
        LeaseExpiredBeforeEffect => "scheduler.recovery.lease_expired_before_effect",
        IdempotentResultAvailable => "scheduler.recovery.idempotent_result_available",
        IdempotentOutcomeUnknown => "scheduler.recovery.idempotent_outcome_unknown",
        NonIdempotentOutcomeUnknown => "scheduler.recovery.non_idempotent_outcome_unknown",
        LegacyRunningWithoutLease => "scheduler.recovery.legacy_running_without_lease",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SchedulerEffectIdempotency {
    UnknownOrNonIdempotent,
    IdempotentOutcomeUnknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExpiredLeaseRecoveryInput {
    pub execution_state: SchedulerExecutionState,
    pub attempt_count: u32,
    pub max_attempts: u32,
    pub effect_idempotency: SchedulerEffectIdempotency,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExpiredLeaseRecoveryDecision {
    RetryScheduled { reason: SchedulerRecoveryReasonCode },
    DeadLettered { reason: SchedulerRecoveryReasonCode },
    RecoveryRequired { reason: SchedulerRecoveryReasonCode },
    NotRecoverable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MaintenanceExpiredRecoveryDecision {
    RequeuePending,
    FailInvalidPayload,
    RecoveryRequired,
}

pub fn classify_scheduler_fence_miss(
    existing_claimed_by: Option<&str>,
    existing_fencing_token: u64,
    claim_holder_id: &str,
    claim_fencing_token: u64,
) -> SchedulerMutationOutcome {
    if existing_claimed_by != Some(claim_holder_id) || existing_fencing_token != claim_fencing_token
    {
        SchedulerMutationOutcome::StaleFence
    } else {
        SchedulerMutationOutcome::InvalidState
    }
}

pub fn evaluate_expired_lease_recovery(
    input: ExpiredLeaseRecoveryInput,
) -> ExpiredLeaseRecoveryDecision {
    match input.execution_state {
        SchedulerExecutionState::Claimed if input.attempt_count < input.max_attempts => {
            ExpiredLeaseRecoveryDecision::RetryScheduled {
                reason: SchedulerRecoveryReasonCode::LeaseExpiredBeforeEffect,
            }
        }
        SchedulerExecutionState::Claimed => ExpiredLeaseRecoveryDecision::DeadLettered {
            reason: SchedulerRecoveryReasonCode::LeaseExpiredBeforeEffect,
        },
        SchedulerExecutionState::Executing => {
            let reason = match input.effect_idempotency {
                SchedulerEffectIdempotency::UnknownOrNonIdempotent => {
                    SchedulerRecoveryReasonCode::NonIdempotentOutcomeUnknown
                }
                SchedulerEffectIdempotency::IdempotentOutcomeUnknown => {
                    SchedulerRecoveryReasonCode::IdempotentOutcomeUnknown
                }
            };
            ExpiredLeaseRecoveryDecision::RecoveryRequired { reason }
        }
        _ => ExpiredLeaseRecoveryDecision::NotRecoverable,
    }
}

pub fn evaluate_expired_maintenance_recovery(
    is_known_idempotent_job: bool,
    payload_valid: bool,
) -> MaintenanceExpiredRecoveryDecision {
    if !is_known_idempotent_job {
        MaintenanceExpiredRecoveryDecision::RecoveryRequired
    } else if payload_valid {
        MaintenanceExpiredRecoveryDecision::RequeuePending
    } else {
        MaintenanceExpiredRecoveryDecision::FailInvalidPayload
    }
}

pub fn validate_scheduler_claim_bounds(
    holder_id: &str,
    limit: usize,
    max_attempts: u32,
    lease_ttl: time::Duration,
    execution_timeout: time::Duration,
) -> anyhow::Result<()> {
    anyhow::ensure!(!holder_id.trim().is_empty(), "holder_id is required");
    anyhow::ensure!(
        (1..=100).contains(&limit),
        "claim limit must be between 1 and 100"
    );
    anyhow::ensure!(max_attempts > 0, "max_attempts must be positive");
    anyhow::ensure!(lease_ttl.is_positive(), "lease_ttl must be positive");
    anyhow::ensure!(
        execution_timeout.is_positive(),
        "execution_timeout must be positive"
    );
    Ok(())
}
pub fn validate_schedule_timezone(value: &str) -> anyhow::Result<()> {
    normalize_schedule_timezone(value).map(|_| ())
}

pub fn normalize_schedule_timezone(value: &str) -> anyhow::Result<String> {
    let value = value.trim();
    if value == "UTC" {
        return Ok("UTC".to_owned());
    }
    if let Ok(timezone) = value.parse::<chrono_tz::Tz>() {
        return Ok(timezone.to_string());
    }
    if parse_fixed_offset(value).is_some() {
        return Ok(value.to_owned());
    }
    anyhow::bail!("schedule timezone is unsupported: {value}")
}

fn parse_fixed_offset(value: &str) -> Option<(i8, u8, u8)> {
    let bytes = value.as_bytes();
    if bytes.len() != 6 || !matches!(bytes[0], b'+' | b'-') || bytes[3] != b':' {
        return None;
    }
    let hour = value[1..3].parse::<u8>().ok()?;
    let minute = value[4..6].parse::<u8>().ok()?;
    if hour > 23 || minute > 59 {
        return None;
    }
    Some((if bytes[0] == b'-' { -1 } else { 1 }, hour, minute))
}
pub fn validate_five_field_cron(expression: &str) -> anyhow::Result<()> {
    let fields = expression.split_whitespace().collect::<Vec<_>>();
    anyhow::ensure!(fields.len() == 5, "cron expression must have five fields");
    anyhow::ensure!(!expression.starts_with('@'), "cron aliases are unsupported");
    anyhow::ensure!(
        !expression
            .chars()
            .any(|value| matches!(value, '?' | '#' | '+')),
        "cron extensions are unsupported"
    );
    anyhow::ensure!(
        !fields[2]
            .chars()
            .any(|value| matches!(value, 'L' | 'l' | 'W' | 'w')),
        "cron day-of-month extensions are unsupported"
    );
    anyhow::ensure!(
        !fields[4].chars().any(|value| matches!(value, 'L' | 'l')),
        "cron day-of-week extensions are unsupported"
    );
    croner::parser::CronParser::builder()
        .seconds(croner::parser::Seconds::Disallowed)
        .year(croner::parser::Year::Disallowed)
        .build()
        .parse(expression)
        .map(|_| ())
        .map_err(|error| anyhow::anyhow!("invalid five-field cron: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claimed_crash_before_begin_execution_schedules_bounded_retry_or_dead_letters() {
        assert_eq!(
            evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
                execution_state: SchedulerExecutionState::Claimed,
                attempt_count: 1,
                max_attempts: 3,
                effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
            }),
            ExpiredLeaseRecoveryDecision::RetryScheduled {
                reason: SchedulerRecoveryReasonCode::LeaseExpiredBeforeEffect,
            }
        );
        assert_eq!(
            evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
                execution_state: SchedulerExecutionState::Claimed,
                attempt_count: 3,
                max_attempts: 3,
                effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
            }),
            ExpiredLeaseRecoveryDecision::DeadLettered {
                reason: SchedulerRecoveryReasonCode::LeaseExpiredBeforeEffect,
            }
        );
    }

    #[test]
    fn executing_crash_with_unknown_side_effect_enters_recovery_required_and_never_auto_reruns() {
        assert_eq!(
            evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
                execution_state: SchedulerExecutionState::Executing,
                attempt_count: 1,
                max_attempts: 3,
                effect_idempotency: SchedulerEffectIdempotency::UnknownOrNonIdempotent,
            }),
            ExpiredLeaseRecoveryDecision::RecoveryRequired {
                reason: SchedulerRecoveryReasonCode::NonIdempotentOutcomeUnknown,
            }
        );
        assert_eq!(
            evaluate_expired_lease_recovery(ExpiredLeaseRecoveryInput {
                execution_state: SchedulerExecutionState::Executing,
                attempt_count: 1,
                max_attempts: 3,
                effect_idempotency: SchedulerEffectIdempotency::IdempotentOutcomeUnknown,
            }),
            ExpiredLeaseRecoveryDecision::RecoveryRequired {
                reason: SchedulerRecoveryReasonCode::IdempotentOutcomeUnknown,
            }
        );
    }

    #[test]
    fn stale_worker_fence_mismatch_is_classified_as_stale_fence() {
        assert_eq!(
            classify_scheduler_fence_miss(Some("worker-b"), 2, "worker-a", 1),
            SchedulerMutationOutcome::StaleFence
        );
        assert_eq!(
            classify_scheduler_fence_miss(None, 1, "worker-a", 1),
            SchedulerMutationOutcome::StaleFence
        );
        assert_eq!(
            classify_scheduler_fence_miss(Some("worker-a"), 2, "worker-a", 1),
            SchedulerMutationOutcome::StaleFence
        );
        assert_eq!(
            classify_scheduler_fence_miss(Some("worker-a"), 1, "worker-a", 1),
            SchedulerMutationOutcome::InvalidState
        );
    }

    #[test]
    fn maintenance_expired_recovery_requeues_known_idempotent_fails_invalid_and_isolates_unknown() {
        assert_eq!(
            evaluate_expired_maintenance_recovery(true, true),
            MaintenanceExpiredRecoveryDecision::RequeuePending
        );
        assert_eq!(
            evaluate_expired_maintenance_recovery(true, false),
            MaintenanceExpiredRecoveryDecision::FailInvalidPayload
        );
        assert_eq!(
            evaluate_expired_maintenance_recovery(false, true),
            MaintenanceExpiredRecoveryDecision::RecoveryRequired
        );
        assert_eq!(
            evaluate_expired_maintenance_recovery(false, false),
            MaintenanceExpiredRecoveryDecision::RecoveryRequired
        );
    }
}
