use time::{Duration, OffsetDateTime};
use zen_agent_domain::{BackgroundJobId, SchedulerFailureClass, SchedulerRetryDisposition};

pub(crate) const BACKGROUND_JOB_BATCH_LIMIT: usize = 100;
pub(crate) const BACKGROUND_JOB_LEASE_TTL: Duration = Duration::seconds(30);
pub(crate) const BACKGROUND_JOB_EXECUTION_TIMEOUT: Duration = Duration::minutes(5);
const RETRY_BASE_SECONDS: i64 = 5;
const RETRY_MAX_SECONDS: i64 = 300;

pub(crate) fn retry_disposition(
    failure: SchedulerFailureClass,
    attempt_no: u32,
    max_attempts: u32,
) -> SchedulerRetryDisposition {
    match failure {
        SchedulerFailureClass::RetryableDependency if attempt_no < max_attempts => {
            SchedulerRetryDisposition::RetryScheduled
        }
        SchedulerFailureClass::LeaseLost | SchedulerFailureClass::OutcomeUnknown => {
            SchedulerRetryDisposition::RecoveryRequired
        }
        _ => SchedulerRetryDisposition::DeadLettered,
    }
}

pub(crate) fn retry_due_at(
    job_id: &BackgroundJobId,
    attempt_no: u32,
    now: OffsetDateTime,
) -> OffsetDateTime {
    let exponent = attempt_no.saturating_sub(1).min(6);
    let seconds = RETRY_BASE_SECONDS
        .saturating_mul(1_i64 << exponent)
        .min(RETRY_MAX_SECONDS);
    let jitter_ms = i64::from(
        job_id
            .0
            .as_bytes()
            .iter()
            .fold(0_u16, |sum, value| sum.wrapping_add(u16::from(*value)))
            % 1000,
    );
    now + Duration::seconds(seconds) + Duration::milliseconds(jitter_ms)
}

pub(crate) fn sanitize_scheduler_error(value: &str) -> String {
    let mut end = value.len().min(256);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    value[..end].to_owned()
}
#[cfg(test)]
mod tests {
    use time::{macros::datetime, Duration};
    use uuid::Uuid;
    use zen_agent_domain::{BackgroundJobId, SchedulerFailureClass, SchedulerRetryDisposition};

    use super::{retry_disposition, retry_due_at, sanitize_scheduler_error};

    #[test]
    fn retry_policy_uses_persisted_attempt_bounds() {
        assert_eq!(
            retry_disposition(SchedulerFailureClass::RetryableDependency, 1, 3),
            SchedulerRetryDisposition::RetryScheduled
        );
        assert_eq!(
            retry_disposition(SchedulerFailureClass::RetryableDependency, 3, 3),
            SchedulerRetryDisposition::DeadLettered
        );
        assert_eq!(
            retry_disposition(SchedulerFailureClass::OutcomeUnknown, 1, 3),
            SchedulerRetryDisposition::RecoveryRequired
        );
    }

    #[test]
    fn retry_due_is_exponential_capped_and_deterministic() {
        let now = datetime!(2026-07-15 00:00:00 UTC);
        let zero = BackgroundJobId(Uuid::nil());
        assert_eq!(retry_due_at(&zero, 1, now), now + Duration::seconds(5));
        assert_eq!(retry_due_at(&zero, 2, now), now + Duration::seconds(10));
        assert_eq!(retry_due_at(&zero, 20, now), now + Duration::seconds(300));

        let one = BackgroundJobId(Uuid::from_u128(1));
        assert_eq!(
            retry_due_at(&one, 1, now),
            now + Duration::seconds(5) + Duration::milliseconds(1)
        );
        assert_eq!(retry_due_at(&one, 1, now), retry_due_at(&one, 1, now));
    }

    #[test]
    fn scheduler_error_is_utf8_safe_and_bounded() {
        let sanitized = sanitize_scheduler_error(&"界".repeat(100));
        assert!(sanitized.len() <= 256);
        assert!(sanitized.is_char_boundary(sanitized.len()));
    }
}
