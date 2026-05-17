use anyhow::{anyhow, Result};
use time::{Date, Duration, Month, OffsetDateTime, Time};
use zen_agent_domain::{
    ScheduleIntentRecurrence, ScheduledAutomationRun, ScheduledAutomationRunState,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateWatchTriggerRequest {
    pub goal_id: String,
    pub follow_up_task_id: String,
    pub kind: String,
    pub due_at: Option<OffsetDateTime>,
    pub channel_adapter_id: Option<String>,
    pub external_thread_id: Option<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FollowUpSchedulerTickResult {
    pub fired_trigger_count: usize,
    pub ready_follow_up_count: usize,
    pub rescheduled_trigger_count: usize,
    pub skipped_trigger_count: usize,
    pub gated_trigger_count: usize,
    pub degraded_trigger_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecuteScheduledAutomationRunsRequest {
    pub workspace_id: String,
    pub now: OffsetDateTime,
    pub limit: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledAutomationTickResult {
    pub inspected_count: usize,
    pub observed_count: usize,
    pub draft_created_count: usize,
    pub approval_created_count: usize,
    pub delivery_queued_count: usize,
    pub tool_executed_count: usize,
    pub blocked_count: usize,
    pub degraded_count: usize,
}

impl ScheduledAutomationTickResult {
    pub fn empty(inspected_count: usize) -> Self {
        Self {
            inspected_count,
            observed_count: 0,
            draft_created_count: 0,
            approval_created_count: 0,
            delivery_queued_count: 0,
            tool_executed_count: 0,
            blocked_count: 0,
            degraded_count: 0,
        }
    }

    pub fn from_runs(inspected_count: usize, runs: &[ScheduledAutomationRun]) -> Self {
        let mut result = Self::empty(inspected_count);
        for run in runs {
            match run.state {
                ScheduledAutomationRunState::Observed => result.observed_count += 1,
                ScheduledAutomationRunState::DraftCreated => result.draft_created_count += 1,
                ScheduledAutomationRunState::ApprovalPending => {
                    result.approval_created_count += 1;
                }
                ScheduledAutomationRunState::DeliveryQueued => result.delivery_queued_count += 1,
                ScheduledAutomationRunState::ToolExecuted => result.tool_executed_count += 1,
                ScheduledAutomationRunState::Blocked => result.blocked_count += 1,
                ScheduledAutomationRunState::Degraded => result.degraded_count += 1,
                ScheduledAutomationRunState::Pending => {}
            }
        }
        result
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonTimeTriggerFireResult {
    pub fired_trigger_count: usize,
    pub ready_follow_up_count: usize,
    pub conflict_trigger_count: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManualFollowUpResumeRequest {
    pub follow_up_task_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeRequest {
    pub follow_up_task_id: String,
    pub operator_reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DraftFollowUpResumeSnapshot {
    pub follow_up_task_id: String,
    pub goal_id: String,
    pub source_session_id: String,
    pub draft_task_id: String,
    pub status: String,
    pub autonomy_decision_kind: String,
    pub blocked_reason: String,
    pub delegation_scope_id: String,
    pub channel_adapter_id: String,
    pub external_thread_id: String,
    pub source_channel_message_id: String,
    pub trigger_evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateScheduleIntentRequest {
    pub workspace_id: String,
    pub goal_id: Option<String>,
    pub natural_language: String,
    pub target_channel_id: Option<String>,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivateScheduleIntentRequest {
    pub schedule_intent_id: String,
    pub operator_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivateScheduleIntentResult {
    pub schedule_intent: ScheduleIntentSnapshot,
    pub follow_up_task_id: String,
    pub watch_trigger_id: String,
    pub created: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PauseRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResumeRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CancelRecurringTriggerRequest {
    pub watch_trigger_id: String,
    pub reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduleIntentSnapshot {
    pub schedule_intent_id: String,
    pub workspace_id: String,
    pub goal_id: String,
    pub goal_proposal: String,
    pub action_summary: String,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: String,
    pub target_action: String,
    pub target_channel_id: String,
    pub allowed_tools: Vec<String>,
    pub required_autonomy_level: String,
    pub source_text: String,
    pub prompt_guard_verdict: String,
    pub state: String,
    pub review_state: String,
    pub review_note: String,
    pub blocked_reason: String,
    pub cancel_reason: String,
    pub watch_trigger_created: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedScheduleIntent {
    pub recurrence: ScheduleIntentRecurrence,
    pub recurrence_kind: String,
    pub recurrence_summary: String,
    pub timezone: String,
    pub next_due_at: OffsetDateTime,
    pub action_summary: String,
    pub state: String,
    pub review_note: String,
    pub ambiguous_reason: String,
}

pub fn parse_schedule_intent_text_for_test(
    source_text: &str,
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent> {
    Ok(parse_schedule_intent_text(source_text, now))
}

pub fn compute_next_due_after_for_test(
    recurrence: &ScheduleIntentRecurrence,
    after: OffsetDateTime,
) -> Result<OffsetDateTime> {
    compute_next_due_after(recurrence, after)
}

pub(crate) fn compute_next_due_after(
    recurrence: &ScheduleIntentRecurrence,
    after: OffsetDateTime,
) -> Result<OffsetDateTime> {
    match recurrence {
        ScheduleIntentRecurrence::Daily { hour, minute } => {
            Ok(next_daily_due(after, *hour, *minute))
        }
        ScheduleIntentRecurrence::Weekly {
            weekday,
            hour,
            minute,
        } => Ok(next_weekly_due(after, *weekday, *hour, *minute)),
        ScheduleIntentRecurrence::Monthly {
            day_of_month,
            hour,
            minute,
        } => next_monthly_due_after(after, *day_of_month, *hour, *minute),
        ScheduleIntentRecurrence::Cron { expression } => {
            compute_simple_cron_next_due(expression, after)
        }
    }
}

pub(crate) fn parse_schedule_intent_text(
    source_text: &str,
    now: OffsetDateTime,
) -> ParsedScheduleIntent {
    let trimmed = source_text.trim();
    let normalized = trimmed.to_lowercase();
    let tokens = trimmed.split_whitespace().collect::<Vec<_>>();
    let lower_tokens = normalized.split_whitespace().collect::<Vec<_>>();

    let parsed = if lower_tokens.first() == Some(&"daily") {
        parse_daily(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"weekly") {
        parse_weekly(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"monthly") {
        parse_monthly(&tokens, &lower_tokens, now)
    } else if lower_tokens.first() == Some(&"cron") {
        parse_cron(&tokens, now)
    } else {
        Err("ambiguous schedule: unsupported recurrence".to_owned())
    };

    match parsed {
        Ok(mut parsed) => {
            parsed.action_summary = infer_action_summary(trimmed);
            parsed
        }
        Err(reason) => clarification_result(trimmed, now, reason),
    }
}

fn parse_daily(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: daily recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Daily { hour, minute };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_daily_due(now, hour, minute),
    ))
}

fn parse_weekly(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    let weekday = lower_tokens
        .get(1)
        .and_then(|value| weekday_number(value))
        .ok_or_else(|| "ambiguous schedule: weekly recurrence requires weekday".to_owned())?;
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: weekly recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Weekly {
        weekday,
        hour,
        minute,
    };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_weekly_due(now, weekday, hour, minute),
    ))
}

fn parse_monthly(
    tokens: &[&str],
    lower_tokens: &[&str],
    now: OffsetDateTime,
) -> Result<ParsedScheduleIntent, String> {
    if lower_tokens.get(1) != Some(&"day") {
        return Err("ambiguous schedule: monthly recurrence requires `day N`".to_owned());
    }
    let day_of_month = tokens
        .get(2)
        .ok_or_else(|| "ambiguous schedule: monthly day missing".to_owned())?
        .parse::<u8>()
        .map_err(|_| "ambiguous schedule: monthly day invalid".to_owned())?;
    let at_index = find_token(lower_tokens, "at")
        .ok_or_else(|| "ambiguous schedule: monthly recurrence requires `at HH:MM`".to_owned())?;
    let (hour, minute) = parse_clock(tokens.get(at_index + 1).copied())
        .map_err(|err| format!("ambiguous schedule: {err}"))?;
    let timezone = parse_timezone_token(tokens.get(at_index + 2).copied()).unwrap_or("UTC");
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Monthly {
        day_of_month,
        hour,
        minute,
    };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_monthly_due(now, day_of_month, hour, minute),
    ))
}

fn parse_cron(tokens: &[&str], now: OffsetDateTime) -> Result<ParsedScheduleIntent, String> {
    if tokens.len() < 6 {
        return Err("ambiguous schedule: cron recurrence requires five fields".to_owned());
    }
    let expression = tokens[1..6].join(" ");
    let timezone = parse_timezone_token(tokens.get(6).copied()).unwrap_or("UTC");
    ensure_supported_timezone(timezone)?;
    let recurrence = ScheduleIntentRecurrence::Cron { expression };
    Ok(parsed_result(
        recurrence,
        timezone,
        now,
        next_cron_due(tokens, now),
    ))
}

fn parsed_result(
    recurrence: ScheduleIntentRecurrence,
    timezone: &str,
    now: OffsetDateTime,
    next_due_at: OffsetDateTime,
) -> ParsedScheduleIntent {
    ParsedScheduleIntent {
        recurrence_kind: recurrence.kind().to_owned(),
        recurrence_summary: recurrence.summary(),
        recurrence,
        timezone: timezone.to_owned(),
        next_due_at: if next_due_at > now {
            next_due_at
        } else {
            now + Duration::days(1)
        },
        action_summary: String::new(),
        state: "PENDING_REVIEW".to_owned(),
        review_note: if timezone == "UTC" {
            "timezone defaulted to UTC when not specified or explicitly UTC".to_owned()
        } else {
            String::new()
        },
        ambiguous_reason: String::new(),
    }
}

fn clarification_result(
    source_text: &str,
    now: OffsetDateTime,
    reason: String,
) -> ParsedScheduleIntent {
    let recurrence = ScheduleIntentRecurrence::Cron {
        expression: "0 0 * * *".to_owned(),
    };
    ParsedScheduleIntent {
        recurrence_kind: recurrence.kind().to_owned(),
        recurrence_summary: recurrence.summary(),
        recurrence,
        timezone: "UTC".to_owned(),
        next_due_at: now + Duration::days(1),
        action_summary: infer_action_summary(source_text),
        state: "CLARIFICATION_NEEDED".to_owned(),
        review_note: reason.clone(),
        ambiguous_reason: reason,
    }
}

fn find_token(tokens: &[&str], expected: &str) -> Option<usize> {
    tokens.iter().position(|token| *token == expected)
}

fn parse_clock(value: Option<&str>) -> Result<(u8, u8)> {
    let value = value.ok_or_else(|| anyhow!("time is missing"))?;
    let (hour, minute) = value
        .split_once(':')
        .ok_or_else(|| anyhow!("time must use HH:MM"))?;
    let hour = hour.parse::<u8>()?;
    let minute = minute.parse::<u8>()?;
    if hour > 23 || minute > 59 {
        return Err(anyhow!("time is out of range"));
    }
    Ok((hour, minute))
}

fn parse_timezone_token(value: Option<&str>) -> Option<&str> {
    let value = value?;
    if is_supported_timezone(value) {
        Some(value)
    } else {
        None
    }
}

fn ensure_supported_timezone(value: &str) -> Result<(), String> {
    if is_supported_timezone(value) {
        Ok(())
    } else {
        Err(format!("ambiguous schedule: unsupported timezone {value}"))
    }
}

fn is_supported_timezone(value: &str) -> bool {
    if value == "UTC" || value == "Asia/Shanghai" {
        return true;
    }
    let bytes = value.as_bytes();
    if bytes.len() != 6 || !(bytes[0] == b'+' || bytes[0] == b'-') || bytes[3] != b':' {
        return false;
    }
    let hour = value[1..3].parse::<u8>();
    let minute = value[4..6].parse::<u8>();
    matches!((hour, minute), (Ok(hour), Ok(minute)) if hour <= 23 && minute <= 59)
}

fn weekday_number(value: &str) -> Option<u8> {
    match value {
        "monday" => Some(1),
        "tuesday" => Some(2),
        "wednesday" => Some(3),
        "thursday" => Some(4),
        "friday" => Some(5),
        "saturday" => Some(6),
        "sunday" => Some(7),
        _ => None,
    }
}

fn next_daily_due(now: OffsetDateTime, hour: u8, minute: u8) -> OffsetDateTime {
    let candidate = now
        .replace_hour(hour)
        .and_then(|value| value.replace_minute(minute))
        .and_then(|value| value.replace_second(0))
        .and_then(|value| value.replace_nanosecond(0))
        .unwrap_or(now + Duration::days(1));
    if candidate > now {
        candidate
    } else {
        candidate + Duration::days(1)
    }
}

fn next_weekly_due(now: OffsetDateTime, weekday: u8, hour: u8, minute: u8) -> OffsetDateTime {
    let current = now.weekday().number_from_monday();
    let time = match Time::from_hms(hour, minute, 0) {
        Ok(time) => time,
        Err(_) => return now + Duration::days(7),
    };
    for offset in 0..=7 {
        let candidate_day = now + Duration::days(offset);
        if candidate_day.weekday().number_from_monday() == weekday {
            let candidate = candidate_day
                .date()
                .with_time(time)
                .assume_offset(now.offset());
            if candidate > now {
                return candidate;
            }
        }
    }
    let days = i64::from((weekday + 7 - current) % 7).max(1);
    now + Duration::days(days)
}

fn next_monthly_due(
    now: OffsetDateTime,
    _day_of_month: u8,
    hour: u8,
    minute: u8,
) -> OffsetDateTime {
    // Keep M4 deterministic without implementing a full calendar recurrence engine.
    next_daily_due(now + Duration::days(30), hour, minute)
}

fn next_monthly_due_after(
    after: OffsetDateTime,
    day_of_month: u8,
    hour: u8,
    minute: u8,
) -> Result<OffsetDateTime> {
    let time = Time::from_hms(hour, minute, 0)?;
    let mut year = after.year();
    let mut month = after.month();
    for _ in 0..24 {
        if let Some(candidate) = calendar_candidate(year, month, day_of_month, time, after) {
            if candidate > after {
                return Ok(candidate);
            }
        }
        (year, month) = next_month(year, month);
    }
    Err(anyhow!("unsupported monthly recurrence"))
}

fn calendar_candidate(
    year: i32,
    month: Month,
    day_of_month: u8,
    time: Time,
    after: OffsetDateTime,
) -> Option<OffsetDateTime> {
    let date = Date::from_calendar_date(year, month, day_of_month).ok()?;
    Some(date.with_time(time).assume_offset(after.offset()))
}

fn next_month(year: i32, month: Month) -> (i32, Month) {
    match month.next() {
        Month::January => (year + 1, Month::January),
        next => (year, next),
    }
}

fn next_cron_due(tokens: &[&str], now: OffsetDateTime) -> OffsetDateTime {
    let minute = tokens.get(1).and_then(|value| value.parse::<u8>().ok());
    let hour = tokens.get(2).and_then(|value| value.parse::<u8>().ok());
    match (hour, minute) {
        (Some(hour), Some(minute)) if hour <= 23 && minute <= 59 => {
            next_daily_due(now, hour, minute)
        }
        _ => now + Duration::days(1),
    }
}

fn compute_simple_cron_next_due(expression: &str, after: OffsetDateTime) -> Result<OffsetDateTime> {
    let fields = expression.split_whitespace().collect::<Vec<_>>();
    if fields.len() != 5 {
        return Err(anyhow!("unsupported cron recurrence: expected five fields"));
    }
    let minute = fields[0]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: minute must be numeric"))?;
    let hour = fields[1]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: hour must be numeric"))?;
    if hour > 23 || minute > 59 {
        return Err(anyhow!("unsupported cron recurrence: time out of range"));
    }
    if fields[2] != "*" || fields[3] != "*" {
        return Err(anyhow!(
            "unsupported cron recurrence: day and month fields must be wildcard"
        ));
    }
    if fields[4] == "*" {
        return Ok(next_daily_due(after, hour, minute));
    }
    let weekday = fields[4]
        .parse::<u8>()
        .map_err(|_| anyhow!("unsupported cron recurrence: weekday must be numeric"))?;
    if !(1..=7).contains(&weekday) {
        return Err(anyhow!(
            "unsupported cron recurrence: weekday must be 1..=7"
        ));
    }
    Ok(next_weekly_due(after, weekday, hour, minute))
}

fn infer_action_summary(source_text: &str) -> String {
    let trimmed = source_text.trim();
    if trimmed.is_empty() {
        "scheduled action".to_owned()
    } else {
        trimmed.to_owned()
    }
}
