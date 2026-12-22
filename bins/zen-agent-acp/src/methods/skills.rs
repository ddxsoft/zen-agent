use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use zen_agent_client::{
    ConfirmSkillUseRequest, DetachSessionSkillRequest, GetSkillUsageRequest,
    PrepareSkillUseRequest, SkillUseOutcome,
};

use crate::{
    error::{BridgeError, BridgeErrorKind},
    session_runtime::AcpSessionRegistry,
    zen_client::{map_skill_client_error, ZenGrpcSkillClient},
};

const CATALOG: &str = "zen/skills/catalog";
const USAGE: &str = "zen/skills/usage";
const PREPARE: &str = "zen/skills/prepare";
const CONFIRM: &str = "zen/skills/confirm";
const STAGE: &str = "zen/skills/stage";
const DETACH: &str = "zen/skills/detach";
const OPERATOR_SOURCE: &str = "operator_api";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CatalogParams {}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UsageParams {
    session_id: String,
    page_size: Option<u32>,
    page_token: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PrepareParams {
    session_id: String,
    skill_name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ConfirmParams {
    session_id: String,
    skill_name: String,
    proposal_id: String,
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StageParams {
    session_id: String,
    stage: Value,
    expected_revision: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct DetachParams {
    session_id: String,
    skill_name: String,
    expected_revision: u64,
}

pub(crate) fn is_skill_method(method: &str) -> bool {
    matches!(method, CATALOG | USAGE | PREPARE | CONFIRM | STAGE | DETACH)
}

fn parse_stage_value(value: Value) -> Result<Option<String>, BridgeError> {
    match value {
        Value::Null => Ok(None),
        Value::String(stage) => {
            if stage.trim().is_empty() || stage.chars().any(char::is_control) {
                return Err(invalid_params());
            }
            Ok(Some(stage))
        }
        _ => Err(invalid_params()),
    }
}

fn session_skill_mutation_value(
    input: &str,
    mutation: &zen_agent_client::SessionSkillMutationSnapshot,
) -> Value {
    json!({
        "sessionId": input,
        "revision": mutation.state.revision,
        "activeStage": mutation.state.active_stage,
        "posture": mutation.posture,
        "reasonCode": mutation.reason_code,
        "nextAction": mutation.next_action,
        "humanSummary": mutation.human_summary
    })
}

pub(crate) async fn handle_skill_method(
    method: &str,
    params: Value,
    registry: &AcpSessionRegistry,
    grpc: &ZenGrpcSkillClient,
) -> Result<Value, BridgeError> {
    match method {
        CATALOG => {
            if !params.is_null() {
                let _: CatalogParams = decode(params)?;
            }
            let catalog = grpc
                .client()
                .await?
                .list_skill_catalog(false, None)
                .await
                .map_err(map_skill_client_error)?;
            let entries: Vec<_> = catalog
                .entries
                .into_iter()
                .map(|entry| {
                    json!({
                        "skillName": entry.identity.stable_name,
                        "displayName": entry.display_name,
                        "availability": entry.availability,
                        "reasonCodes": entry.reason_codes,
                        "nextAction": entry.next_action,
                        "packageVersion": entry.package_version,
                        "manifestSha256": entry.manifest_sha256,
                        "stages": entry.stages,
                        "exclusiveGroup": entry.exclusive_group
                    })
                })
                .collect();
            Ok(json!({ "generatedAt": catalog.generated_at, "entries": entries }))
        }
        USAGE => {
            let input: UsageParams = decode(params)?;
            let session_id = backend_session(registry, &input.session_id).await?;
            let page_size = input.page_size.unwrap_or(20);
            if !(1..=100).contains(&page_size) {
                return Err(invalid_params());
            }
            let usage = grpc
                .client()
                .await?
                .get_skill_usage(GetSkillUsageRequest {
                    session_id: Some(session_id.clone()),
                    workspace_id: None,
                    page_size,
                    page_token: input.page_token,
                    refresh: false,
                })
                .await
                .map_err(map_skill_client_error)?;
            let state = grpc
                .client()
                .await?
                .get_session_skill_state(session_id)
                .await
                .map_err(map_skill_client_error)?;
            Ok(json!({
                "sessionId": input.session_id,
                "revision": usage.revision,
                "activeStage": state.active_stage,
                "dailyUseEnabled": usage.daily_use_ui_enabled,
                "items": usage.items,
                "nextPageToken": usage.next_page_token,
                "truncated": usage.truncated,
                "omittedCount": usage.omitted_count
            }))
        }
        PREPARE => {
            let input: PrepareParams = decode(params)?;
            let session_id = backend_session(registry, &input.session_id).await?;
            let review = grpc
                .client()
                .await?
                .prepare_skill_use(PrepareSkillUseRequest {
                    session_id,
                    skill_name: input.skill_name,
                    operator_source: OPERATOR_SOURCE.to_owned(),
                })
                .await
                .map_err(map_skill_client_error)?;
            Ok(json!({
                "sessionId": input.session_id,
                "skillName": review.skill_name,
                "outcome": review.outcome,
                "proposalId": review.proposal_id,
                "expectedRevision": review.expected_revision,
                "expiresAtUnixSecs": review.expires_at_unix_secs,
                "reasonCodes": review.reason_codes,
                "primaryAction": review.primary_action
            }))
        }
        CONFIRM => {
            let input: ConfirmParams = decode(params)?;
            let session_id = backend_session(registry, &input.session_id).await?;
            let result = grpc
                .client()
                .await?
                .confirm_skill_use(ConfirmSkillUseRequest {
                    session_id,
                    skill_name: input.skill_name,
                    proposal_id: input.proposal_id,
                    expected_revision: input.expected_revision,
                    operator_source: OPERATOR_SOURCE.to_owned(),
                })
                .await
                .map_err(map_skill_client_error)?;
            match result.outcome {
                SkillUseOutcome::Attached | SkillUseOutcome::AlreadyAttached => Ok(json!({
                    "sessionId": input.session_id,
                    "skillName": result.skill_name,
                    "outcome": result.outcome,
                    "revision": result.state.revision,
                    "reasonCodes": result.reason_codes,
                    "primaryAction": result.primary_action
                })),
                SkillUseOutcome::Conflict => Err(BridgeError::new(
                    BridgeErrorKind::SessionConflict,
                    "acp.skills.revision_conflict",
                )),
                _ => Err(BridgeError::new(
                    BridgeErrorKind::InvalidParams,
                    "acp.skills.confirmation_rejected",
                )),
            }
        }
        STAGE => {
            let input: StageParams = decode(params)?;
            let stage = parse_stage_value(input.stage)?;
            let session_id = backend_session(registry, &input.session_id).await?;
            let mutation = grpc
                .client()
                .await?
                .set_session_skill_stage(
                    session_id,
                    stage,
                    input.expected_revision,
                    OPERATOR_SOURCE.to_owned(),
                )
                .await
                .map_err(map_skill_client_error)?;
            Ok(session_skill_mutation_value(&input.session_id, &mutation))
        }
        DETACH => {
            let input: DetachParams = decode(params)?;
            let session_id = backend_session(registry, &input.session_id).await?;
            let mutation = grpc
                .client()
                .await?
                .detach_session_skill(DetachSessionSkillRequest {
                    session_id,
                    skill_name: input.skill_name,
                    expected_revision: input.expected_revision,
                    operator_source: OPERATOR_SOURCE.to_owned(),
                })
                .await
                .map_err(map_skill_client_error)?;
            Ok(session_skill_mutation_value(&input.session_id, &mutation))
        }
        _ => unreachable!("extension dispatch filters supported methods"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn acp_skills_stage_detach() {
        assert!(is_skill_method(STAGE));
        assert!(is_skill_method(DETACH));
        let missing = serde_json::from_value::<StageParams>(json!({
            "sessionId": "session-1",
            "expectedRevision": 0
        }));
        assert!(missing.is_err());
        let blank: StageParams = serde_json::from_value(json!({
            "sessionId": "session-1",
            "stage": "   ",
            "expectedRevision": 0
        }))
        .expect("blank params decode");
        assert_eq!(
            parse_stage_value(blank.stage)
                .expect_err("blank stage")
                .public_code(),
            "acp.skills.invalid_params"
        );
        let non_string: StageParams = serde_json::from_value(json!({
            "sessionId": "session-1",
            "stage": 7,
            "expectedRevision": 0
        }))
        .expect("non string params decode");
        assert_eq!(
            parse_stage_value(non_string.stage)
                .expect_err("non string stage")
                .public_code(),
            "acp.skills.invalid_params"
        );
        let cleared: StageParams = serde_json::from_value(json!({
            "sessionId": "session-1",
            "stage": null,
            "expectedRevision": 2
        }))
        .expect("clear params decode");
        assert_eq!(parse_stage_value(cleared.stage).expect("null clears"), None);
        let valid: StageParams = serde_json::from_value(json!({
            "sessionId": "session-1",
            "stage": "review",
            "expectedRevision": 3
        }))
        .expect("valid params decode");
        assert_eq!(
            parse_stage_value(valid.stage).expect("valid stage"),
            Some("review".to_owned())
        );
        assert_eq!(OPERATOR_SOURCE, "operator_api");

        assert!(serde_json::from_value::<DetachParams>(json!({
            "sessionId": "session-1",
            "expectedRevision": 1
        }))
        .is_err());
        let detach: DetachParams = serde_json::from_value(json!({
            "sessionId": "session-1",
            "skillName": "skill.summary",
            "expectedRevision": 2
        }))
        .expect("detach params decode");
        assert_eq!(detach.skill_name, "skill.summary");
        assert_eq!(detach.expected_revision, 2);
        assert!(serde_json::from_value::<DetachParams>(json!({
            "sessionId": "session-1",
            "skillName": "skill.summary",
            "expectedRevision": 2,
            "extra": true
        }))
        .is_err());
    }
}

async fn backend_session(
    registry: &AcpSessionRegistry,
    session_id: &str,
) -> Result<String, BridgeError> {
    registry
        .get_by_acp(session_id)
        .await
        .map(|session| session.zen_session_id)
        .ok_or_else(|| BridgeError::new(BridgeErrorKind::SessionNotFound, "acp.session.not_found"))
}

fn decode<T: DeserializeOwned>(params: Value) -> Result<T, BridgeError> {
    serde_json::from_value(params).map_err(|_| invalid_params())
}

fn invalid_params() -> BridgeError {
    BridgeError::new(BridgeErrorKind::InvalidParams, "acp.skills.invalid_params")
}
