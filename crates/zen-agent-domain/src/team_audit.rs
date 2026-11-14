//! Bounded, metadata-only team audit. No raw input, error text or credentials.
use crate::{ActorContext, ExecutionOrigin};
use anyhow::{ensure, Result};
use serde::{Deserialize, Serialize};
use time::{format_description::well_known::Rfc3339, Duration, OffsetDateTime};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TeamAuditEvent {
    pub event_id: String,
    pub occurred_at: String,
    pub actor_user_id: Option<String>,
    pub on_behalf_of_user_id: Option<String>,
    pub origin: String,
    pub workspace_id: Option<String>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub tool_name: Option<String>,
    pub risk_class: Option<String>,
    pub policy_outcome: Option<String>,
    pub approval_request_id: Option<String>,
    pub approved_by_user_id: Option<String>,
    pub call_digest: Option<String>,
    pub candidate_id: Option<String>,
    pub head_sha: Option<String>,
    pub artifact_id: Option<String>,
    pub execution_status: Option<String>,
    pub duration_ms: Option<i64>,
    pub reason_code: Option<String>,
    pub dedup_key: Option<String>,
}

impl TeamAuditEvent {
    pub fn new(actor: Option<&ActorContext>, reason: &str) -> Result<Self> {
        Ok(Self {
            event_id: uuid::Uuid::new_v4().to_string(),
            occurred_at: OffsetDateTime::now_utc().format(&Rfc3339)?,
            actor_user_id: actor.map(|a| a.user_id().0.to_string()),
            on_behalf_of_user_id: actor
                .and_then(|a| a.on_behalf_of())
                .map(|u| u.0.to_string()),
            origin: match actor.map(ActorContext::origin) {
                None => "system",
                Some(ExecutionOrigin::Channel) => "channel",
                Some(ExecutionOrigin::Scheduler) => "scheduler",
                Some(ExecutionOrigin::LocalInteractive) => "cli",
                _ => "user",
            }
            .into(),
            reason_code: Some(reason.into()),
            ..Self::default()
        })
    }

    pub fn validate(&self) -> Result<()> {
        ensure!(
            uuid::Uuid::parse_str(&self.event_id).is_ok(),
            "team.audit.invalid_event"
        );
        let date = OffsetDateTime::parse(&self.occurred_at, &Rfc3339)?;
        ensure!(date.offset().is_utc(), "team.audit.invalid_time");
        ensure!(
            matches!(
                self.origin.as_str(),
                "user" | "cli" | "channel" | "scheduler" | "system"
            ),
            "team.audit.invalid_origin"
        );
        for id in [
            &self.actor_user_id,
            &self.on_behalf_of_user_id,
            &self.approved_by_user_id,
            &self.session_id,
            &self.task_id,
        ] {
            ensure!(
                id.as_ref().is_none_or(|s| uuid::Uuid::parse_str(s).is_ok()),
                "team.audit.invalid_identity"
            );
        }
        for code in [
            &self.reason_code,
            &self.execution_status,
            &self.policy_outcome,
            &self.risk_class,
        ] {
            ensure!(
                code.as_ref().is_none_or(|s| safe_code(s, 96)),
                "team.audit.invalid_code"
            );
        }
        for value in [
            &self.workspace_id,
            &self.project_id,
            &self.tool_name,
            &self.approval_request_id,
            &self.artifact_id,
            &self.candidate_id,
            &self.dedup_key,
        ] {
            ensure!(
                value.as_ref().is_none_or(|s| safe_code(s, 256)),
                "team.audit.invalid_metadata"
            );
        }
        ensure!(
            self.head_sha
                .as_ref()
                .is_none_or(|s| crate::valid_repository_sha(s)),
            "team.audit.invalid_sha"
        );
        ensure!(
            self.call_digest
                .as_ref()
                .is_none_or(|s| s.strip_prefix("sha256:").unwrap_or(s).len() == 64
                    && s.strip_prefix("sha256:")
                        .unwrap_or(s)
                        .bytes()
                        .all(|b| b.is_ascii_hexdigit())),
            "team.audit.invalid_digest"
        );
        ensure!(
            self.duration_ms.is_none_or(|v| v >= 0),
            "team.audit.invalid_duration"
        );
        Ok(())
    }
}
fn safe_code(s: &str, max: usize) -> bool {
    !s.is_empty()
        && s.len() <= max
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-/".contains(&b))
}

/// The actor comes separately from authenticated ingress, never query parameters.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TeamAuditQuery {
    pub from: Option<String>,
    pub to: Option<String>,
    pub cursor: Option<String>,
    pub limit: Option<u16>,
    pub project_id: Option<String>,
    pub session_id: Option<String>,
}
impl Default for TeamAuditQuery {
    fn default() -> Self {
        Self {
            from: None,
            to: None,
            cursor: None,
            limit: None,
            project_id: None,
            session_id: None,
        }
    }
}
impl TeamAuditQuery {
    /// Fix default bounds once for an entire export, including subsequent pages.
    pub fn bounded(mut self) -> Result<Self> {
        let to = self
            .to
            .as_ref()
            .map(|s| OffsetDateTime::parse(s, &Rfc3339))
            .transpose()?
            .unwrap_or_else(OffsetDateTime::now_utc);
        let from = self
            .from
            .as_ref()
            .map(|s| OffsetDateTime::parse(s, &Rfc3339))
            .transpose()?
            .unwrap_or(to - Duration::days(7));
        ensure!(
            from <= to && to - from <= Duration::days(31),
            "team.audit.invalid_window"
        );
        ensure!(
            self.limit.is_none_or(|n| n > 0 && n <= 500),
            "team.audit.invalid_limit"
        );
        ensure!(
            self.cursor.as_ref().is_none_or(|s| s.len() <= 64),
            "team.audit.invalid_cursor"
        );
        for v in [&self.project_id, &self.session_id] {
            ensure!(
                v.as_ref().is_none_or(|s| safe_code(s, 256)),
                "team.audit.invalid_filter"
            );
        }
        self.from = Some(from.to_offset(time::UtcOffset::UTC).format(&Rfc3339)?);
        self.to = Some(to.to_offset(time::UtcOffset::UTC).format(&Rfc3339)?);
        Ok(self)
    }
}
#[derive(Debug, Serialize, Deserialize)]
pub struct TeamAuditPage {
    pub events: Vec<TeamAuditEvent>,
    pub next_cursor: Option<String>,
}

pub const TEAM_AUDIT_COLUMNS: &[&str] = &[
    "event_id",
    "occurred_at",
    "actor_user_id",
    "on_behalf_of_user_id",
    "origin",
    "workspace_id",
    "project_id",
    "session_id",
    "task_id",
    "tool_name",
    "risk_class",
    "policy_outcome",
    "approval_request_id",
    "approved_by_user_id",
    "call_digest",
    "candidate_id",
    "head_sha",
    "artifact_id",
    "execution_status",
    "duration_ms",
    "reason_code",
    "dedup_key",
];
/// Quote every cell and neutralize spreadsheet formulas, including leading whitespace.
pub fn team_audit_csv_cell(value: &str) -> String {
    let formula = value.trim_start().starts_with(['=', '+', '-', '@'])
        || value.starts_with(['\t', '\r', '\n']);
    format!(
        "\"{}{}\"",
        if formula { "'" } else { "" },
        value.replace('"', "\"\"")
    )
}
pub fn team_audit_csv_row(event: &TeamAuditEvent) -> Result<String> {
    let value = serde_json::to_value(event)?;
    let cells = TEAM_AUDIT_COLUMNS
        .iter()
        .map(|k| match &value[*k] {
            serde_json::Value::Null => team_audit_csv_cell(""),
            serde_json::Value::String(s) => team_audit_csv_cell(s),
            v => team_audit_csv_cell(&v.to_string()),
        })
        .collect::<Vec<_>>();
    Ok(format!("{}\r\n", cells.join(",")))
}
