use crate::{connect::map_status, error::ClientError};
use zen_agent_proto::control::{
    extension_control_client::ExtensionControlClient,
    GetSkillEffectivenessFeedbackRequest as ProtoGetSkillEffectivenessFeedbackRequest,
    RecordExplicitSkillFeedbackRequest as ProtoRecordExplicitSkillFeedbackRequest,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub enum ExplicitSkillFeedbackChoice {
    Helpful,
    Unhelpful,
    NeedsReview,
}

impl ExplicitSkillFeedbackChoice {
    fn as_wire(self) -> &'static str {
        match self {
            Self::Helpful => "skill.feedback.operator_helpful",
            Self::Unhelpful => "skill.feedback.operator_unhelpful",
            Self::NeedsReview => "skill.feedback.operator_needs_review",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordExplicitSkillFeedbackRequest {
    pub workspace_id: String,
    pub request_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
    pub choice: ExplicitSkillFeedbackChoice,
    pub occurred_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSkillEffectivenessFeedbackRequest {
    pub workspace_id: String,
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillFeedbackReasonCountSnapshot {
    pub reason_code: String,
    pub count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillFeedbackEvidenceSnapshot {
    pub occurred_at: String,
    pub signal_kind: String,
    pub reason_code: Option<String>,
    pub session_id: Option<String>,
    pub task_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct SkillEffectivenessFeedbackSnapshot {
    pub stable_skill_name: String,
    pub lifecycle_version_id: Option<String>,
    pub generated_at: String,
    pub sample_count: u64,
    pub recommended_count: u64,
    pub selected_count: u64,
    pub attached_count: u64,
    pub skipped_reason_histogram: Vec<SkillFeedbackReasonCountSnapshot>,
    pub succeeded_outcome_count: u64,
    pub failed_outcome_count: u64,
    pub helpful_count: u64,
    pub unhelpful_count: u64,
    pub needs_review_count: u64,
    pub posture: String,
    pub reason_codes: Vec<String>,
    pub next_action: String,
    pub latest_positive_evidence: Vec<SkillFeedbackEvidenceSnapshot>,
    pub latest_negative_evidence: Vec<SkillFeedbackEvidenceSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RecordExplicitSkillFeedbackSnapshot {
    pub status: String,
    pub stable_snapshot: SkillEffectivenessFeedbackSnapshot,
    pub version_snapshot: Option<SkillEffectivenessFeedbackSnapshot>,
}

pub async fn record_explicit_skill_feedback(
    endpoint: String,
    request: RecordExplicitSkillFeedbackRequest,
) -> Result<RecordExplicitSkillFeedbackSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = ExtensionControlClient::new(channel);
    let reply = client
        .record_explicit_skill_feedback(ProtoRecordExplicitSkillFeedbackRequest {
            workspace_id: request.workspace_id,
            request_id: request.request_id,
            stable_skill_name: request.stable_skill_name,
            lifecycle_version_id: request.lifecycle_version_id,
            session_id: request.session_id,
            task_id: request.task_id,
            choice: request.choice.as_wire().to_owned(),
            occurred_at: request.occurred_at,
        })
        .await
        .map_err(map_status)?
        .into_inner();
    Ok(RecordExplicitSkillFeedbackSnapshot {
        status: reply.status,
        stable_snapshot: map_skill_effectiveness_feedback_snapshot(
            reply.stable_snapshot.ok_or_else(|| {
                missing_skill_effectiveness_field("record_explicit_skill_feedback.stable_snapshot")
            })?,
            "record_explicit_skill_feedback.stable_snapshot",
        )?,
        version_snapshot: reply
            .version_snapshot
            .map(|snapshot| {
                map_skill_effectiveness_feedback_snapshot(
                    snapshot,
                    "record_explicit_skill_feedback.version_snapshot",
                )
            })
            .transpose()?,
    })
}

pub async fn get_skill_effectiveness_feedback(
    endpoint: String,
    request: GetSkillEffectivenessFeedbackRequest,
) -> Result<SkillEffectivenessFeedbackSnapshot, ClientError> {
    let channel = crate::connect::connect_channel(&endpoint).await?;
    let mut client = ExtensionControlClient::new(channel);
    let reply = client
        .get_skill_effectiveness_feedback(ProtoGetSkillEffectivenessFeedbackRequest {
            workspace_id: request.workspace_id,
            stable_skill_name: request.stable_skill_name,
            lifecycle_version_id: request.lifecycle_version_id,
        })
        .await
        .map_err(map_status)?
        .into_inner();
    map_skill_effectiveness_feedback_snapshot(
        reply.snapshot.ok_or_else(|| {
            missing_skill_effectiveness_field("get_skill_effectiveness_feedback.snapshot")
        })?,
        "get_skill_effectiveness_feedback.snapshot",
    )
}

pub(crate) fn map_skill_effectiveness_feedback_snapshot(
    snapshot: zen_agent_proto::control::SkillEffectivenessFeedbackSnapshot,
    path: &str,
) -> Result<SkillEffectivenessFeedbackSnapshot, ClientError> {
    if snapshot.stable_skill_name.is_empty() {
        return Err(missing_skill_effectiveness_field(&format!(
            "{path}.stable_skill_name"
        )));
    }
    if snapshot.generated_at.is_empty() {
        return Err(missing_skill_effectiveness_field(&format!(
            "{path}.generated_at"
        )));
    }
    let map_evidence = |evidence: zen_agent_proto::control::SkillFeedbackEvidence,
                        evidence_path: String|
     -> Result<SkillFeedbackEvidenceSnapshot, ClientError> {
        if evidence.occurred_at.is_empty() {
            return Err(missing_skill_effectiveness_field(&format!(
                "{evidence_path}.occurred_at"
            )));
        }
        if evidence.signal_kind.is_empty() {
            return Err(missing_skill_effectiveness_field(&format!(
                "{evidence_path}.signal_kind"
            )));
        }
        Ok(SkillFeedbackEvidenceSnapshot {
            occurred_at: evidence.occurred_at,
            signal_kind: evidence.signal_kind,
            reason_code: evidence.reason_code,
            session_id: evidence.session_id,
            task_id: evidence.task_id,
        })
    };
    Ok(SkillEffectivenessFeedbackSnapshot {
        stable_skill_name: snapshot.stable_skill_name,
        lifecycle_version_id: snapshot.lifecycle_version_id,
        generated_at: snapshot.generated_at,
        sample_count: snapshot.sample_count,
        recommended_count: snapshot.recommended_count,
        selected_count: snapshot.selected_count,
        attached_count: snapshot.attached_count,
        skipped_reason_histogram: snapshot
            .skipped_reason_histogram
            .into_iter()
            .map(|entry| SkillFeedbackReasonCountSnapshot {
                reason_code: entry.reason_code,
                count: entry.count,
            })
            .collect(),
        succeeded_outcome_count: snapshot.succeeded_outcome_count,
        failed_outcome_count: snapshot.failed_outcome_count,
        helpful_count: snapshot.helpful_count,
        unhelpful_count: snapshot.unhelpful_count,
        needs_review_count: snapshot.needs_review_count,
        posture: snapshot.posture,
        reason_codes: snapshot.reason_codes,
        next_action: snapshot.next_action,
        latest_positive_evidence: snapshot
            .latest_positive_evidence
            .into_iter()
            .enumerate()
            .map(|(index, evidence)| {
                map_evidence(
                    evidence,
                    format!("{path}.latest_positive_evidence[{index}]"),
                )
            })
            .collect::<Result<_, _>>()?,
        latest_negative_evidence: snapshot
            .latest_negative_evidence
            .into_iter()
            .enumerate()
            .map(|(index, evidence)| {
                map_evidence(
                    evidence,
                    format!("{path}.latest_negative_evidence[{index}]"),
                )
            })
            .collect::<Result<_, _>>()?,
    })
}

pub(crate) fn missing_skill_effectiveness_field(path: &str) -> ClientError {
    ClientError::RpcFailed {
        code: "MISSING_FIELD".to_owned(),
        message: format!("missing required skill effectiveness field: {path}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zen_agent_proto::control::{
        SkillEffectivenessFeedbackSnapshot as ProtoSnapshot, SkillFeedbackEvidence,
        SkillFeedbackReasonCount,
    };

    fn snapshot_fixture() -> ProtoSnapshot {
        ProtoSnapshot {
            stable_skill_name: "skill.demo".to_owned(),
            lifecycle_version_id: Some("version-1".to_owned()),
            generated_at: "2026-07-13T12:00:00Z".to_owned(),
            sample_count: 9,
            recommended_count: 8,
            selected_count: 7,
            attached_count: 6,
            skipped_reason_histogram: vec![SkillFeedbackReasonCount {
                reason_code: "skill.feedback.future_skip_reason".to_owned(),
                count: 5,
            }],
            succeeded_outcome_count: 4,
            failed_outcome_count: 3,
            helpful_count: 2,
            unhelpful_count: 1,
            needs_review_count: 1,
            posture: "skill.feedback.future_posture".to_owned(),
            reason_codes: vec!["skill.feedback.future_reason".to_owned()],
            next_action: "skill.feedback.future_action".to_owned(),
            latest_positive_evidence: vec![SkillFeedbackEvidence {
                occurred_at: "2026-07-13T11:00:00Z".to_owned(),
                signal_kind: "skill.feedback.future_signal".to_owned(),
                reason_code: Some("skill.feedback.future_evidence_reason".to_owned()),
                session_id: Some("session-1".to_owned()),
                task_id: Some("task-1".to_owned()),
            }],
            latest_negative_evidence: Vec::new(),
        }
    }

    #[test]
    fn skill_effectiveness_mapping_preserves_complete_snapshot_and_unknown_codes() {
        let mapped = map_skill_effectiveness_feedback_snapshot(
            snapshot_fixture(),
            "get_skill_effectiveness_feedback.snapshot",
        )
        .expect("complete snapshot");

        assert_eq!(mapped.stable_skill_name, "skill.demo");
        assert_eq!(mapped.sample_count, 9);
        assert_eq!(mapped.skipped_reason_histogram[0].count, 5);
        assert_eq!(mapped.posture, "skill.feedback.future_posture");
        assert_eq!(mapped.reason_codes, ["skill.feedback.future_reason"]);
        assert_eq!(
            mapped.latest_positive_evidence[0].signal_kind,
            "skill.feedback.future_signal"
        );
    }

    #[test]
    fn skill_effectiveness_mapping_rejects_missing_generated_at() {
        let mut snapshot = snapshot_fixture();
        snapshot.generated_at.clear();

        assert_missing_field(
            snapshot,
            "get_skill_effectiveness_feedback.snapshot.generated_at",
        );
    }

    #[test]
    fn skill_effectiveness_mapping_reports_indexed_evidence_path() {
        let mut snapshot = snapshot_fixture();
        snapshot.latest_positive_evidence[0].occurred_at.clear();

        assert_missing_field(
            snapshot,
            "get_skill_effectiveness_feedback.snapshot.latest_positive_evidence[0].occurred_at",
        );
    }

    #[test]
    fn skill_effectiveness_mapping_rejects_missing_evidence_signal_kind() {
        let mut snapshot = snapshot_fixture();
        snapshot.latest_positive_evidence[0].signal_kind.clear();

        assert_missing_field(
            snapshot,
            "get_skill_effectiveness_feedback.snapshot.latest_positive_evidence[0].signal_kind",
        );
    }

    fn assert_missing_field(snapshot: ProtoSnapshot, expected_path: &str) {
        let error = map_skill_effectiveness_feedback_snapshot(
            snapshot,
            "get_skill_effectiveness_feedback.snapshot",
        )
        .unwrap_err();
        assert_eq!(
            error,
            ClientError::RpcFailed {
                code: "MISSING_FIELD".to_owned(),
                message: format!("missing required skill effectiveness field: {expected_path}"),
            }
        );
    }
}
