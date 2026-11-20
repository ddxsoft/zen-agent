use chrono::{Datelike, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use time::OffsetDateTime;
use zen_agent_domain::{
    normalize_schedule_timezone, validate_five_field_cron, ScheduleIntentRecurrence,
    ScheduleMissedRunPolicy,
};

pub const MAX_MISSED_OCCURRENCES: usize = 512;
pub const MAX_MISSED_LOOKBACK_DAYS: i64 = 366;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScheduleTimeAdjustment {
    Exact,
    NonexistentAdjusted,
    AmbiguousEarlier,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecurrenceOccurrence {
    pub scheduled_at: OffsetDateTime,
    pub occurrence_key: String,
    pub adjustment: ScheduleTimeAdjustment,
}

impl RecurrenceOccurrence {
    pub fn adjustment_code(&self) -> &'static str {
        match self.adjustment {
            ScheduleTimeAdjustment::Exact => "schedule.time.exact",
            ScheduleTimeAdjustment::NonexistentAdjusted => "schedule.time.nonexistent_adjusted",
            ScheduleTimeAdjustment::AmbiguousEarlier => "schedule.time.ambiguous_earlier",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MissedRunAction {
    None,
    Skip,
    RunLatest,
    RequireReview,
}

impl MissedRunAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "NONE",
            Self::Skip => "SKIP",
            Self::RunLatest => "RUN_LATEST",
            Self::RequireReview => "REQUIRE_REVIEW",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MissedRunEvaluation {
    pub action: MissedRunAction,
    pub scanned_count: usize,
    pub latest_due_at: Option<OffsetDateTime>,
    pub next_due_at: OffsetDateTime,
    pub truncated: bool,
}

pub struct RecurrenceCalculator;

impl RecurrenceCalculator {
    pub fn next_after(
        &self,
        recurrence: &ScheduleIntentRecurrence,
        timezone: &str,
        after: OffsetDateTime,
    ) -> anyhow::Result<RecurrenceOccurrence> {
        next_occurrence(recurrence, timezone, after)
    }

    pub fn evaluate_missed_runs(
        &self,
        recurrence: &ScheduleIntentRecurrence,
        timezone: &str,
        due_at: OffsetDateTime,
        now: OffsetDateTime,
        policy: ScheduleMissedRunPolicy,
    ) -> anyhow::Result<MissedRunEvaluation> {
        let next_due_at = self.next_after(recurrence, timezone, now)?.scheduled_at;
        if due_at > now {
            return Ok(MissedRunEvaluation {
                action: MissedRunAction::None,
                scanned_count: 0,
                latest_due_at: None,
                next_due_at,
                truncated: false,
            });
        }

        let lookback_start = now - time::Duration::days(MAX_MISSED_LOOKBACK_DAYS);
        let scan_start = due_at.max(lookback_start);
        let mut scanned_count = 0;
        let mut latest_due_at = None;
        let mut cursor = scan_start;
        if scan_start == due_at {
            scanned_count = 1;
            latest_due_at = Some(due_at);
        }

        while scanned_count < MAX_MISSED_OCCURRENCES {
            let occurrence = self.next_after(recurrence, timezone, cursor)?;
            if occurrence.scheduled_at > now {
                break;
            }
            cursor = occurrence.scheduled_at;
            latest_due_at = Some(cursor);
            scanned_count += 1;
        }

        let truncated = if scanned_count == MAX_MISSED_OCCURRENCES {
            self.next_after(recurrence, timezone, cursor)?.scheduled_at <= now
        } else {
            false
        };
        let action = match policy {
            ScheduleMissedRunPolicy::SkipMissed => MissedRunAction::Skip,
            ScheduleMissedRunPolicy::RunLatestOnly => MissedRunAction::RunLatest,
            ScheduleMissedRunPolicy::RequireOperatorReview => MissedRunAction::RequireReview,
        };
        Ok(MissedRunEvaluation {
            action,
            scanned_count,
            latest_due_at,
            next_due_at,
            truncated,
        })
    }

    pub fn upcoming(
        &self,
        recurrence: &ScheduleIntentRecurrence,
        timezone: &str,
        after: OffsetDateTime,
        limit: usize,
    ) -> anyhow::Result<Vec<RecurrenceOccurrence>> {
        let mut values = Vec::with_capacity(limit);
        let mut cursor = after;
        for _ in 0..limit {
            let next = self.next_after(recurrence, timezone, cursor)?;
            cursor = next.scheduled_at;
            values.push(next);
        }
        Ok(values)
    }
}

#[derive(Debug, Clone, Copy)]
enum ScheduleTimezone {
    Iana(chrono_tz::Tz),
    Fixed(FixedOffset),
}

fn next_occurrence(
    recurrence: &ScheduleIntentRecurrence,
    timezone: &str,
    after: OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    recurrence.validate()?;
    let timezone = parse_timezone(timezone)?;
    let local_after = local_naive_from_utc(after, timezone)?;
    match recurrence {
        ScheduleIntentRecurrence::Daily { hour, minute } => {
            next_daily(local_after, *hour, *minute, timezone, after)
        }
        ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        } => next_weekly(local_after, *weekday, *hour, *minute, timezone, after),
        ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        } => next_monthly(local_after, *day_of_month, *hour, *minute, timezone, after),
        ScheduleIntentRecurrence::Cron { expression } => {
            next_cron(local_after, expression, timezone, after)
        }
    }
}

fn next_daily(
    local_after: NaiveDateTime,
    hour: u8,
    minute: u8,
    timezone: ScheduleTimezone,
    after: OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    let mut date = local_after.date();
    for _ in 0..=370 {
        let candidate = date
            .and_hms_opt(u32::from(hour), u32::from(minute), 0)
            .ok_or_else(|| anyhow::anyhow!("schedule local time is invalid"))?;
        let occurrence = resolve_local_candidate(candidate, timezone)?;
        if occurrence.scheduled_at > after {
            return Ok(occurrence);
        }
        date = date
            .succ_opt()
            .ok_or_else(|| anyhow::anyhow!("schedule date overflow"))?;
    }
    anyhow::bail!("daily next occurrence search exceeded 370 days")
}

fn next_weekly(
    local_after: NaiveDateTime,
    weekday: u8,
    hour: u8,
    minute: u8,
    timezone: ScheduleTimezone,
    after: OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    let mut date = local_after.date();
    for _ in 0..=8 {
        if date.weekday().number_from_monday() == u32::from(weekday) {
            let candidate = date
                .and_hms_opt(u32::from(hour), u32::from(minute), 0)
                .ok_or_else(|| anyhow::anyhow!("schedule local time is invalid"))?;
            let occurrence = resolve_local_candidate(candidate, timezone)?;
            if occurrence.scheduled_at > after {
                return Ok(occurrence);
            }
        }
        date = date
            .succ_opt()
            .ok_or_else(|| anyhow::anyhow!("schedule date overflow"))?;
    }
    anyhow::bail!("weekly next occurrence search exceeded 8 days")
}

fn next_monthly(
    local_after: NaiveDateTime,
    day_of_month: u8,
    hour: u8,
    minute: u8,
    timezone: ScheduleTimezone,
    after: OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    let base_month = local_after
        .year()
        .checked_mul(12)
        .and_then(|value| value.checked_add(local_after.month0() as i32))
        .ok_or_else(|| anyhow::anyhow!("schedule month overflow"))?;
    for offset in 0..240_i32 {
        let month_index = base_month
            .checked_add(offset)
            .ok_or_else(|| anyhow::anyhow!("schedule month overflow"))?;
        let year = month_index.div_euclid(12);
        let month = month_index.rem_euclid(12) as u32 + 1;
        let Some(date) = NaiveDate::from_ymd_opt(year, month, u32::from(day_of_month)) else {
            continue;
        };
        let candidate = date
            .and_hms_opt(u32::from(hour), u32::from(minute), 0)
            .ok_or_else(|| anyhow::anyhow!("schedule local time is invalid"))?;
        let occurrence = resolve_local_candidate(candidate, timezone)?;
        if occurrence.scheduled_at > after {
            return Ok(occurrence);
        }
    }
    anyhow::bail!("monthly next occurrence search exceeded 240 months")
}

fn next_cron(
    local_after: NaiveDateTime,
    expression: &str,
    timezone: ScheduleTimezone,
    after: OffsetDateTime,
) -> anyhow::Result<RecurrenceOccurrence> {
    let cron = strict_cron(expression)?;
    let mut cursor = chrono::DateTime::<Utc>::from_naive_utc_and_offset(local_after, Utc);
    for _ in 0..=4096 {
        let matching_wall_clock = cron.find_next_occurrence(&cursor, false)?;
        let occurrence = resolve_local_candidate(matching_wall_clock.naive_utc(), timezone)?;
        if occurrence.scheduled_at > after {
            return Ok(occurrence);
        }
        cursor = matching_wall_clock;
    }
    anyhow::bail!("cron next occurrence search exceeded 4096 candidates")
}

fn strict_cron(expression: &str) -> anyhow::Result<croner::Cron> {
    validate_five_field_cron(expression)?;
    croner::parser::CronParser::builder()
        .seconds(croner::parser::Seconds::Disallowed)
        .year(croner::parser::Year::Disallowed)
        .build()
        .parse(expression)
        .map_err(|error| anyhow::anyhow!("invalid five-field cron: {error}"))
}

fn parse_timezone(value: &str) -> anyhow::Result<ScheduleTimezone> {
    let normalized = normalize_schedule_timezone(value)?;
    if let Ok(timezone) = normalized.parse::<chrono_tz::Tz>() {
        return Ok(ScheduleTimezone::Iana(timezone));
    }
    let bytes = normalized.as_bytes();
    let hour = normalized[1..3].parse::<i32>()?;
    let minute = normalized[4..6].parse::<i32>()?;
    let sign = if bytes[0] == b'-' { -1 } else { 1 };
    let seconds = sign * (hour * 3_600 + minute * 60);
    let offset = FixedOffset::east_opt(seconds)
        .ok_or_else(|| anyhow::anyhow!("schedule fixed offset is invalid: {normalized}"))?;
    Ok(ScheduleTimezone::Fixed(offset))
}

fn local_naive_from_utc(
    value: OffsetDateTime,
    timezone: ScheduleTimezone,
) -> anyhow::Result<NaiveDateTime> {
    let utc = chrono_from_time(value)?;
    Ok(match timezone {
        ScheduleTimezone::Iana(timezone) => utc.with_timezone(&timezone).naive_local(),
        ScheduleTimezone::Fixed(offset) => utc.with_timezone(&offset).naive_local(),
    })
}

fn chrono_from_time(value: OffsetDateTime) -> anyhow::Result<chrono::DateTime<Utc>> {
    chrono::DateTime::<Utc>::from_timestamp(value.unix_timestamp(), value.nanosecond())
        .ok_or_else(|| anyhow::anyhow!("schedule instant is outside chrono range"))
}

fn resolve_local_candidate(
    candidate: NaiveDateTime,
    timezone: ScheduleTimezone,
) -> anyhow::Result<RecurrenceOccurrence> {
    match timezone {
        ScheduleTimezone::Fixed(offset) => match offset.from_local_datetime(&candidate) {
            chrono::LocalResult::Single(value) => occurrence(value, ScheduleTimeAdjustment::Exact),
            _ => anyhow::bail!("fixed schedule offset produced a non-unique local time"),
        },
        ScheduleTimezone::Iana(timezone) => match timezone.from_local_datetime(&candidate) {
            chrono::LocalResult::Single(value) => occurrence(value, ScheduleTimeAdjustment::Exact),
            chrono::LocalResult::Ambiguous(first, second) => {
                let earlier = if first.timestamp() <= second.timestamp() {
                    first
                } else {
                    second
                };
                occurrence(earlier, ScheduleTimeAdjustment::AmbiguousEarlier)
            }
            chrono::LocalResult::None => {
                let mut shifted = candidate;
                for _ in 0..=180 {
                    shifted += chrono::Duration::minutes(1);
                    match timezone.from_local_datetime(&shifted) {
                        chrono::LocalResult::Single(value) => {
                            return occurrence(value, ScheduleTimeAdjustment::NonexistentAdjusted);
                        }
                        chrono::LocalResult::Ambiguous(first, second) => {
                            let earlier = if first.timestamp() <= second.timestamp() {
                                first
                            } else {
                                second
                            };
                            return occurrence(
                                earlier,
                                ScheduleTimeAdjustment::NonexistentAdjusted,
                            );
                        }
                        chrono::LocalResult::None => {}
                    }
                }
                anyhow::bail!("schedule local time gap exceeds 180 minutes")
            }
        },
    }
}

fn occurrence<Tz: TimeZone>(
    value: chrono::DateTime<Tz>,
    adjustment: ScheduleTimeAdjustment,
) -> anyhow::Result<RecurrenceOccurrence> {
    let unix_nanos =
        i128::from(value.timestamp()) * 1_000_000_000 + i128::from(value.timestamp_subsec_nanos());
    let scheduled_at = OffsetDateTime::from_unix_timestamp_nanos(unix_nanos)?;
    Ok(RecurrenceOccurrence {
        scheduled_at,
        occurrence_key: format!(
            "SCHEDULE_OCCURRENCE:{}:{}",
            scheduled_at.unix_timestamp(),
            scheduled_at.nanosecond()
        ),
        adjustment,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn asia_shanghai_daily_uses_local_wall_clock() -> anyhow::Result<()> {
        let next = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
            "Asia/Shanghai",
            datetime!(2026-07-15 00:30 UTC),
        )?;
        assert_eq!(next.scheduled_at, datetime!(2026-07-15 01:00 UTC));
        assert_eq!(next.adjustment_code(), "schedule.time.exact");
        Ok(())
    }

    #[test]
    fn nonexistent_local_time_moves_to_first_valid_instant() -> anyhow::Result<()> {
        let next = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Daily {
                hour: 2,
                minute: 30,
            },
            "America/New_York",
            datetime!(2026-03-07 12:00 UTC),
        )?;
        assert_eq!(next.scheduled_at, datetime!(2026-03-08 07:00 UTC));
        assert_eq!(next.adjustment_code(), "schedule.time.nonexistent_adjusted");
        Ok(())
    }

    #[test]
    fn ambiguous_local_time_uses_earlier_utc_occurrence_once() -> anyhow::Result<()> {
        let upcoming = RecurrenceCalculator.upcoming(
            &ScheduleIntentRecurrence::Daily {
                hour: 1,
                minute: 30,
            },
            "America/New_York",
            datetime!(2026-10-31 12:00 UTC),
            2,
        )?;
        assert_eq!(upcoming[0].scheduled_at, datetime!(2026-11-01 05:30 UTC));
        assert_eq!(
            upcoming[0].adjustment_code(),
            "schedule.time.ambiguous_earlier"
        );
        assert_eq!(upcoming[1].scheduled_at, datetime!(2026-11-02 06:30 UTC));
        assert_ne!(upcoming[0].occurrence_key, upcoming[1].occurrence_key);
        Ok(())
    }

    #[test]
    fn invalid_timezone_and_fixed_offset_are_deterministic() {
        assert!(RecurrenceCalculator
            .next_after(
                &ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
                "Mars/Olympus",
                datetime!(2026-07-15 00:00 UTC),
            )
            .is_err());
        let fixed = RecurrenceCalculator
            .next_after(
                &ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
                "+08:00",
                datetime!(2026-07-15 00:30 UTC),
            )
            .unwrap();
        assert_eq!(fixed.scheduled_at, datetime!(2026-07-15 01:00 UTC));
    }

    #[test]
    fn monthly_missing_day_skips_month_instead_of_clamping() -> anyhow::Result<()> {
        let next = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Monthly {
                day_of_month: 31,
                hour: 9,
                minute: 0,
            },
            "UTC",
            datetime!(2026-04-01 00:00 UTC),
        )?;
        assert_eq!(next.scheduled_at, datetime!(2026-05-31 09:00 UTC));
        Ok(())
    }

    #[test]
    fn cron_lists_ranges_steps_and_names_compute_in_timezone() -> anyhow::Result<()> {
        let cases = [
            (
                "*/15 9-10 * * MON-FRI",
                datetime!(2026-07-15 01:00 UTC),
                datetime!(2026-07-15 01:15 UTC),
            ),
            (
                "0 9 1,15 * *",
                datetime!(2026-07-15 01:01 UTC),
                datetime!(2026-08-01 01:00 UTC),
            ),
            (
                "0 9 * JAN,MAR MON",
                datetime!(2026-01-01 00:00 UTC),
                datetime!(2026-01-05 01:00 UTC),
            ),
        ];
        for (expression, after, expected) in cases {
            let next = RecurrenceCalculator.next_after(
                &ScheduleIntentRecurrence::Cron {
                    expression: expression.to_owned(),
                },
                "Asia/Shanghai",
                after,
            )?;
            assert_eq!(next.scheduled_at, expected, "{expression}");
        }
        Ok(())
    }

    #[test]
    fn cron_dst_candidates_use_the_common_local_time_resolver() -> anyhow::Result<()> {
        let spring = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Cron {
                expression: "30 2 * * *".to_owned(),
            },
            "America/New_York",
            datetime!(2026-03-07 12:00 UTC),
        )?;
        assert_eq!(spring.scheduled_at, datetime!(2026-03-08 07:00 UTC));
        assert_eq!(
            spring.adjustment_code(),
            "schedule.time.nonexistent_adjusted"
        );

        let autumn = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Cron {
                expression: "30 1 * * *".to_owned(),
            },
            "America/New_York",
            datetime!(2026-10-31 12:00 UTC),
        )?;
        assert_eq!(autumn.scheduled_at, datetime!(2026-11-01 05:30 UTC));
        assert_eq!(autumn.adjustment_code(), "schedule.time.ambiguous_earlier");
        Ok(())
    }

    #[test]
    fn cron_validation_rejects_non_five_field_and_extensions() {
        for expression in [
            "0 0 9 * * MON",
            "0 9 * *",
            "@daily",
            "0 9 ? * MON",
            "0 9 L * *",
            "0 9 1W * *",
            "0 9 * * MON#2",
            "0 9 * * MON+TUE",
        ] {
            let result = RecurrenceCalculator.next_after(
                &ScheduleIntentRecurrence::Cron {
                    expression: expression.to_owned(),
                },
                "UTC",
                datetime!(2026-07-15 00:00 UTC),
            );
            assert!(result.is_err(), "accepted {expression}");
        }
    }

    #[test]
    fn weekly_uses_local_weekday_and_wall_clock() -> anyhow::Result<()> {
        let next = RecurrenceCalculator.next_after(
            &ScheduleIntentRecurrence::Weekly {
                weekday: 1,
                hour: 9,
                minute: 0,
            },
            "Asia/Shanghai",
            datetime!(2026-07-15 00:30 UTC),
        )?;
        assert_eq!(next.scheduled_at, datetime!(2026-07-20 01:00 UTC));
        Ok(())
    }

    #[test]
    fn missed_run_policies_share_one_bounded_scan() -> anyhow::Result<()> {
        let recurrence = ScheduleIntentRecurrence::Cron {
            expression: "* * * * *".to_owned(),
        };
        for (policy, action) in [
            (ScheduleMissedRunPolicy::SkipMissed, "SKIP"),
            (ScheduleMissedRunPolicy::RunLatestOnly, "RUN_LATEST"),
            (
                ScheduleMissedRunPolicy::RequireOperatorReview,
                "REQUIRE_REVIEW",
            ),
        ] {
            let result = RecurrenceCalculator.evaluate_missed_runs(
                &recurrence,
                "UTC",
                datetime!(2025-01-01 00:00 UTC),
                datetime!(2026-07-15 00:00 UTC),
                policy,
            )?;
            assert_eq!(result.action.as_str(), action);
            assert_eq!(result.scanned_count, 512);
            assert!(result.truncated);
            assert!(result.latest_due_at.is_some());
            assert!(result.next_due_at > datetime!(2026-07-15 00:00 UTC));
        }
        Ok(())
    }
}
