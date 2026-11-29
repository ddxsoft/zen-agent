use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};
use zen_agent_client::{
    ConfirmSkillUseRequest, GetSkillUsageRequest, PrepareSkillUseRequest, SkillUseOutcome,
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

pub(crate) fn is_skill_method(method: &str) -> bool {
    matches!(method, CATALOG | USAGE | PREPARE | CONFIRM)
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
                        "nextAction": entry.next_action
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
                    session_id: Some(session_id),
                    workspace_id: None,
                    page_size,
                    page_token: input.page_token,
                    refresh: false,
                })
                .await
                .map_err(map_skill_client_error)?;
            Ok(json!({
                "sessionId": input.session_id,
                "revision": usage.revision,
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
        _ => unreachable!("extension dispatch filters supported methods"),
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
