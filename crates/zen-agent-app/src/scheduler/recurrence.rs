use chrono::{FixedOffset, NaiveDateTime, TimeZone, Utc};
use time::OffsetDateTime;
use zen_agent_domain::{normalize_schedule_timezone, ScheduleIntentRecurrence};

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
            let mut date = local_after.date();
            for _ in 0..=370 {
                let candidate = date
                    .and_hms_opt(u32::from(*hour), u32::from(*minute), 0)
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
        ScheduleIntentRecurrence::Weekly { .. }
        | ScheduleIntentRecurrence::Monthly { .. }
        | ScheduleIntentRecurrence::Cron { .. } => {
            anyhow::bail!("recurrence kind is not implemented by the M1 timezone foundation")
        }
    }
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
