use anyhow::Result;
use serde::Serialize;

use crate::client::{
    self, ExplicitSkillFeedbackChoice, GetSkillEffectivenessFeedbackRequest,
    RecordExplicitSkillFeedbackRequest, RecordExplicitSkillFeedbackSnapshot,
    SkillEffectivenessFeedbackSnapshot, SkillFeedbackEvidenceSnapshot,
    SkillFeedbackReasonCountSnapshot,
};

#[derive(Debug, Clone, Serialize)]
pub struct SkillFeedbackEvidenceView<'a> {
    pub occurred_at: &'a str,
    pub signal_kind: &'a str,
    pub reason_code: Option<&'a str>,
}

impl<'a> From<&'a SkillFeedbackEvidenceSnapshot> for SkillFeedbackEvidenceView<'a> {
    fn from(value: &'a SkillFeedbackEvidenceSnapshot) -> Self {
        Self {
            occurred_at: &value.occurred_at,
            signal_kind: &value.signal_kind,
            reason_code: value.reason_code.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SkillEffectivenessFeedbackView<'a> {
    pub stable_skill_name: &'a str,
    pub lifecycle_version_id: Option<&'a str>,
    pub generated_at: &'a str,
    pub sample_count: u64,
    pub recommended_count: u64,
    pub selected_count: u64,
    pub attached_count: u64,
    pub skipped_reason_histogram: &'a [SkillFeedbackReasonCountSnapshot],
    pub succeeded_outcome_count: u64,
    pub failed_outcome_count: u64,
    pub helpful_count: u64,
    pub unhelpful_count: u64,
    pub needs_review_count: u64,
    pub posture: &'a str,
    pub reason_codes: &'a [String],
    pub next_action: &'a str,
    pub latest_positive_evidence: Vec<SkillFeedbackEvidenceView<'a>>,
    pub latest_negative_evidence: Vec<SkillFeedbackEvidenceView<'a>>,
}

impl<'a> From<&'a SkillEffectivenessFeedbackSnapshot> for SkillEffectivenessFeedbackView<'a> {
    fn from(value: &'a SkillEffectivenessFeedbackSnapshot) -> Self {
        Self {
            stable_skill_name: &value.stable_skill_name,
            lifecycle_version_id: value.lifecycle_version_id.as_deref(),
            generated_at: &value.generated_at,
            sample_count: value.sample_count,
            recommended_count: value.recommended_count,
            selected_count: value.selected_count,
            attached_count: value.attached_count,
            skipped_reason_histogram: &value.skipped_reason_histogram,
            succeeded_outcome_count: value.succeeded_outcome_count,
            failed_outcome_count: value.failed_outcome_count,
            helpful_count: value.helpful_count,
            unhelpful_count: value.unhelpful_count,
            needs_review_count: value.needs_review_count,
            posture: &value.posture,
            reason_codes: &value.reason_codes,
            next_action: &value.next_action,
            latest_positive_evidence: value
                .latest_positive_evidence
                .iter()
                .map(Into::into)
                .collect(),
            latest_negative_evidence: value
                .latest_negative_evidence
                .iter()
                .map(Into::into)
                .collect(),
        }
    }
}

pub fn format_skill_effectiveness_feedback(
    snapshot: &SkillEffectivenessFeedbackSnapshot,
) -> String {
    let mut out = format!(
        "stable_skill_name: {}\nlifecycle_version_id: {}\ngenerated_at: {}\nsample_count: {}\nrecommended_count: {}\nselected_count: {}\nattached_count: {}\nsucceeded_outcome_count: {}\nfailed_outcome_count: {}\nhelpful_count: {}\nunhelpful_count: {}\nneeds_review_count: {}\nposture: {}\nreason_codes: {}\nnext_action: {}\n",
        snapshot.stable_skill_name,
        snapshot.lifecycle_version_id.as_deref().unwrap_or(""),
        snapshot.generated_at,
        snapshot.sample_count,
        snapshot.recommended_count,
        snapshot.selected_count,
        snapshot.attached_count,
        snapshot.succeeded_outcome_count,
        snapshot.failed_outcome_count,
        snapshot.helpful_count,
        snapshot.unhelpful_count,
        snapshot.needs_review_count,
        snapshot.posture,
        snapshot.reason_codes.join(","),
        snapshot.next_action,
    );
    for reason in &snapshot.skipped_reason_histogram {
        out.push_str(&format!(
            "skip_reason: {} count={}\n",
            reason.reason_code, reason.count
        ));
    }
    for (label, evidence) in [
        ("positive_evidence", &snapshot.latest_positive_evidence),
        ("negative_evidence", &snapshot.latest_negative_evidence),
    ] {
        for item in evidence {
            out.push_str(&format!(
                "{label}: occurred_at={} signal_kind={} reason_code={}\n",
                item.occurred_at,
                item.signal_kind,
                item.reason_code.as_deref().unwrap_or("")
            ));
        }
    }
    out
}

pub fn format_skill_effectiveness_feedback_json(
    snapshot: &SkillEffectivenessFeedbackSnapshot,
) -> Result<serde_json::Value> {
    Ok(serde_json::to_value(SkillEffectivenessFeedbackView::from(
        snapshot,
    ))?)
}

pub fn strip_skill_feedback_evidence_identifiers(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            fields.remove("session_id");
            fields.remove("task_id");
            for value in fields.values_mut() {
                strip_skill_feedback_evidence_identifiers(value);
            }
        }
        serde_json::Value::Array(values) => {
            for value in values {
                strip_skill_feedback_evidence_identifiers(value);
            }
        }
        _ => {}
    }
}

pub fn build_explicit_skill_feedback_request(
    stable_skill_name: String,
    lifecycle_version_id: Option<String>,
    choice: ExplicitSkillFeedbackChoice,
) -> Result<RecordExplicitSkillFeedbackRequest> {
    Ok(RecordExplicitSkillFeedbackRequest {
        workspace_id: "default".to_owned(),
        request_id: format!("skill-feedback:{}", uuid::Uuid::new_v4()),
        stable_skill_name,
        lifecycle_version_id,
        session_id: None,
        task_id: None,
        choice,
        occurred_at: time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?,
    })
}

pub async fn run_skill_feedback_summary(
    endpoint: String,
    stable_skill_name: String,
    lifecycle_version_id: Option<String>,
) -> Result<SkillEffectivenessFeedbackSnapshot> {
    Ok(client::get_skill_effectiveness_feedback(
        endpoint,
        GetSkillEffectivenessFeedbackRequest {
            workspace_id: "default".to_owned(),
            stable_skill_name,
            lifecycle_version_id,
        },
    )
    .await?)
}

pub async fn run_record_skill_feedback(
    endpoint: String,
    request: RecordExplicitSkillFeedbackRequest,
) -> Result<RecordExplicitSkillFeedbackSnapshot> {
    Ok(client::record_explicit_skill_feedback(endpoint, request).await?)
}

pub async fn run_skill_feedback_summary_command(
    endpoint: String,
    stable_skill_name: String,
) -> Result<String> {
    let snapshot = run_skill_feedback_summary(endpoint, stable_skill_name, None).await?;
    Ok(format_skill_effectiveness_feedback(&snapshot))
}

pub async fn run_skill_feedback_summary_json_command(
    endpoint: String,
    stable_skill_name: String,
) -> Result<String> {
    let snapshot = run_skill_feedback_summary(endpoint, stable_skill_name, None).await?;
    crate::json_output::success_envelope(format_skill_effectiveness_feedback_json(&snapshot)?)
}

pub async fn run_record_skill_feedback_command(
    endpoint: String,
    request: RecordExplicitSkillFeedbackRequest,
) -> Result<String> {
    let reply = run_record_skill_feedback(endpoint, request).await?;
    Ok(format_record_skill_feedback(&reply))
}

pub(crate) fn format_record_skill_feedback(reply: &RecordExplicitSkillFeedbackSnapshot) -> String {
    let mut out = format!("status: {}\nstable_snapshot:\n", reply.status);
    out.push_str(&format_skill_effectiveness_feedback(&reply.stable_snapshot));
    if let Some(version) = &reply.version_snapshot {
        out.push_str("version_snapshot:\n");
        out.push_str(&format_skill_effectiveness_feedback(version));
    }
    out
}

pub async fn run_record_skill_feedback_json_command(
    endpoint: String,
    request: RecordExplicitSkillFeedbackRequest,
) -> Result<String> {
    let reply = run_record_skill_feedback(endpoint, request).await?;
    crate::json_output::success_envelope(record_skill_feedback_json(&reply)?)
}

pub(crate) fn record_skill_feedback_json(
    reply: &RecordExplicitSkillFeedbackSnapshot,
) -> Result<serde_json::Value> {
    Ok(serde_json::json!({
        "status": reply.status,
        "stable_snapshot": format_skill_effectiveness_feedback_json(&reply.stable_snapshot)?,
        "version_snapshot": reply
            .version_snapshot
            .as_ref()
            .map(format_skill_effectiveness_feedback_json)
            .transpose()?,
    }))
}
