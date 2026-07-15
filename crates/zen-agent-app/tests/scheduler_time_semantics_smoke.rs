use time::macros::datetime;
use zen_agent_app::{
    evaluate_missed_runs_for_test, parse_schedule_intent_text_for_test,
    recurrence_next_after_for_test, recurrence_upcoming_for_test,
};
use zen_agent_domain::{ScheduleIntentRecurrence, ScheduleMissedRunPolicy};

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

#[test]
fn monthly_missing_day_skips_month_instead_of_clamping() -> anyhow::Result<()> {
    let next = recurrence_next_after_for_test(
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
        let next = recurrence_next_after_for_test(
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
    let spring = recurrence_next_after_for_test(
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

    let autumn = recurrence_next_after_for_test(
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
        let result = recurrence_next_after_for_test(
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
    let next = recurrence_next_after_for_test(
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
fn parser_and_runtime_share_timezone_calculation() -> anyhow::Result<()> {
    let now = datetime!(2026-07-15 00:30 UTC);
    let parsed =
        parse_schedule_intent_text_for_test("daily at 09:00 Asia/Shanghai draft report", now)?;
    let runtime = recurrence_next_after_for_test(&parsed.recurrence, &parsed.timezone, now)?;
    assert_eq!(parsed.next_due_at, runtime.scheduled_at);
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
        let result = evaluate_missed_runs_for_test(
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

#[test]
fn parser_rejects_explicit_invalid_timezone_and_sixth_cron_field() -> anyhow::Result<()> {
    let now = datetime!(2026-07-15 00:00 UTC);
    let invalid_timezone =
        parse_schedule_intent_text_for_test("daily at 09:00 Mars/Olympus draft report", now)?;
    assert_eq!(invalid_timezone.state, "CLARIFICATION_NEEDED");
    assert!(invalid_timezone.review_note.contains("unsupported"));

    let sixth_field = parse_schedule_intent_text_for_test("cron 0 0 9 * * MON", now)?;
    assert_eq!(sixth_field.state, "CLARIFICATION_NEEDED");
    assert!(sixth_field.review_note.contains("five fields"));
    Ok(())
}
