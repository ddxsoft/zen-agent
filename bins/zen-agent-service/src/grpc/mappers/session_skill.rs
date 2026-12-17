#[allow(unused_imports)]
use super::super::*;

pub(crate) fn parse_session_skill_decision(
    value: zen_agent_proto::control::SkillProposalDecisionKind,
) -> Result<zen_agent_app::ResolveSkillAttachmentProposalDecision, tonic::Status> {
    use zen_agent_proto::control::SkillProposalDecisionKind;
    match value {
        SkillProposalDecisionKind::Accept => {
            Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Accept)
        }
        SkillProposalDecisionKind::Reject => {
            Ok(zen_agent_app::ResolveSkillAttachmentProposalDecision::Reject)
        }
        SkillProposalDecisionKind::Unspecified => Err(tonic::Status::invalid_argument(
            "invalid session skill decision",
        )),
    }
}

pub(crate) fn parse_session_skill_operator_source(
    value: &str,
) -> Result<zen_agent_app::SessionSkillOperatorSource, tonic::Status> {
    match value {
        "operator_cli" => Ok(zen_agent_app::SessionSkillOperatorSource::Cli),
        "operator_tui" => Ok(zen_agent_app::SessionSkillOperatorSource::Tui),
        "operator_api" => Ok(zen_agent_app::SessionSkillOperatorSource::Api),
        _ => Err(tonic::Status::invalid_argument(
            "invalid session skill operator source",
        )),
    }
}

pub(crate) fn map_session_skill_attachment_error(
    error: zen_agent_app::SessionSkillAttachmentServiceError,
) -> tonic::Status {
    use zen_agent_app::SessionSkillAttachmentServiceErrorKind;
    match error.kind() {
        SessionSkillAttachmentServiceErrorKind::InvalidArgument => {
            tonic::Status::invalid_argument("invalid session skill request")
        }
        SessionSkillAttachmentServiceErrorKind::NotFound => {
            tonic::Status::not_found("session skill resource not found")
        }
        SessionSkillAttachmentServiceErrorKind::Conflict => {
            tonic::Status::aborted("session skill state conflict")
        }
        SessionSkillAttachmentServiceErrorKind::Unavailable => {
            tonic::Status::unavailable("session skill state unavailable")
        }
        SessionSkillAttachmentServiceErrorKind::Internal => {
            tonic::Status::internal("session skill operation failed")
        }
    }
}

pub(crate) fn map_session_skill_state_snapshot(
    snapshot: &zen_agent_app::SessionSkillStateSnapshot,
) -> zen_agent_proto::control::SessionSkillStateSnapshot {
    zen_agent_proto::control::SessionSkillStateSnapshot {
        session_id: snapshot.session_id().to_owned(),
        revision: snapshot.revision(),
        active: snapshot
            .active()
            .iter()
            .map(
                |attachment| zen_agent_proto::control::SessionSkillAttachmentSnapshot {
                    stable_skill_name: attachment.stable_skill_name().to_owned(),
                    content_identity_digest: attachment.content_identity_digest().to_owned(),
                    proposal_id: attachment.proposal_id().map(str::to_owned),
                    attached_by: attachment.attached_by().to_owned(),
                    attached_at_unix_secs: attachment.attached_at_unix_secs(),
                },
            )
            .collect(),
        pending: snapshot
            .pending()
            .iter()
            .map(map_session_skill_pending_proposal_snapshot)
            .collect(),
        updated_at_unix_secs: snapshot.updated_at_unix_secs(),
        active_stage: snapshot.active_stage().map(str::to_owned),
    }
}

pub(crate) fn map_session_skill_pending_proposal_snapshot(
    proposal: &zen_agent_app::SessionSkillPendingProposalSnapshot,
) -> zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
    zen_agent_proto::control::SessionSkillPendingProposalSnapshot {
        proposal_id: proposal.proposal_id().to_owned(),
        stable_skill_name: proposal.stable_skill_name().to_owned(),
        status: proposal.status().to_owned(),
        content_identity_digest: proposal.content_identity_digest().to_owned(),
        created_at_unix_secs: proposal.created_at_unix_secs(),
        expires_at_unix_secs: proposal.expires_at_unix_secs(),
        reason_codes: proposal.reason_codes().to_vec(),
    }
}

pub(crate) fn map_session_skill_mutation_snapshot(
    snapshot: &zen_agent_app::SessionSkillMutationSnapshot,
) -> zen_agent_proto::control::SessionSkillMutationSnapshot {
    zen_agent_proto::control::SessionSkillMutationSnapshot {
        posture: snapshot.posture().to_owned(),
        reason_code: snapshot.reason_code().to_owned(),
        next_action: snapshot.next_action().to_owned(),
        human_summary: snapshot.human_summary().to_owned(),
        state: Some(map_session_skill_state_snapshot(snapshot.state())),
        proposal: snapshot
            .proposal()
            .map(map_session_skill_pending_proposal_snapshot),
    }
}
pub(crate) fn map_skill_package_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.starts_with("skill package not found") || message == "skill package file not found" {
        return tonic::Status::not_found(message);
    }
    if message.contains("skill package file path")
        || message.contains("escapes package root")
        || message.contains("not a file")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}

pub(crate) fn map_remote_registry_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") {
        return tonic::Status::invalid_argument(message);
    }
    if message.contains("no cached remote registry refresh evidence")
        || message.contains("adapter not configured")
        || message.contains("store not configured")
        || message.contains("not pending")
        || message.contains("staging is deferred")
    {
        return tonic::Status::failed_precondition(message);
    }
    internal_error(error)
}

pub(crate) fn map_skill_lifecycle_error(error: anyhow::Error) -> tonic::Status {
    let message = error.to_string();
    if message.contains("not found") || message.contains("not viewable") {
        return tonic::Status::not_found("skill lifecycle target not found");
    }
    if message.contains("already exists") {
        return tonic::Status::already_exists("skill package export target already exists");
    }
    if message.contains("no active version")
        || message.contains("is not ACTIVE")
        || message.contains("only ACCEPTED")
    {
        return tonic::Status::failed_precondition(message);
    }
    if message.contains("blocked")
        || message.contains("export directory")
        || message.contains("escapes skills root")
    {
        return tonic::Status::invalid_argument(message);
    }
    internal_error(error)
}
