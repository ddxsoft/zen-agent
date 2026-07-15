use serde::{Deserialize, Serialize};

macro_rules! scheduler_code_enum {
    ($(#[$meta:meta])* pub enum $name:ident { $($variant:ident => $code:literal),+ $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

scheduler_code_enum! {
    pub enum SchedulerRecoveryReasonCode {
        LeaseExpiredBeforeEffect => "scheduler.recovery.lease_expired_before_effect",
        IdempotentResultAvailable => "scheduler.recovery.idempotent_result_available",
        IdempotentOutcomeUnknown => "scheduler.recovery.idempotent_outcome_unknown",
        NonIdempotentOutcomeUnknown => "scheduler.recovery.non_idempotent_outcome_unknown",
        LegacyRunningWithoutLease => "scheduler.recovery.legacy_running_without_lease",
    }
}
