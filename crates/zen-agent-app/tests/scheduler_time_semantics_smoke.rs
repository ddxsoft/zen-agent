use time::macros::datetime;
use zen_agent_app::{recurrence_next_after_for_test, recurrence_upcoming_for_test};
use zen_agent_domain::ScheduleIntentRecurrence;

#[test]
fn asia_shanghai_daily_uses_local_wall_clock() -> anyhow::Result<()> {
    let next = recurrence_next_after_for_test(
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
    let next = recurrence_next_after_for_test(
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
    let upcoming = recurrence_upcoming_for_test(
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
    assert!(recurrence_next_after_for_test(
        &ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "Mars/Olympus",
        datetime!(2026-07-15 00:00 UTC),
    )
    .is_err());
    let fixed = recurrence_next_after_for_test(
        &ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
        "+08:00",
        datetime!(2026-07-15 00:30 UTC),
    )
    .unwrap();
    assert_eq!(fixed.scheduled_at, datetime!(2026-07-15 01:00 UTC));
}
