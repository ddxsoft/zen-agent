use anyhow::Result;
use time::OffsetDateTime;
use zen_agent_domain::{
    ContextBudgetPolicy, MemoryQualitySnapshot, MemoryRecallAdapterPath,
    MemoryRecallDegradedReason, VectorCandidateReadiness,
};

use crate::{
    app::contracts::MemoryRecallToolRuntime,
    memory::workflow::on_demand_recall::{
        build_on_demand_recall_query, project_finalized_operator_recall_results,
        MemoryOnDemandRecallInput, MemoryOnDemandRecallProjection,
    },
};

use super::MemoryService;

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallTriageEvidenceInput {
    pub workspace_id: String,
    pub readiness_snapshot_ref: Option<String>,
    pub enabled_at_unix_secs: i64,
    pub enabled_by: String,
    pub rollback_contact: String,
    pub note: Option<String>,
}

impl HybridRecallTriageEvidenceInput {
    fn is_valid_for_workspace(&self, workspace_id: &str) -> bool {
        self.workspace_id == workspace_id
            && !self.workspace_id.trim().is_empty()
            && !self.enabled_by.trim().is_empty()
            && !self.rollback_contact.trim().is_empty()
            && self
                .note
                .as_ref()
                .is_none_or(|note| note.chars().count() <= 256)
    }

    fn evidence_ref(&self, fallback: String) -> String {
        self.readiness_snapshot_ref
            .clone()
            .filter(|value| !value.trim().is_empty())
            .unwrap_or(fallback)
    }
}

#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallGateInput {
    pub policy: ContextBudgetPolicy,
    pub memory_quality: MemoryQualitySnapshot,
    pub triage_evidence: Option<HybridRecallTriageEvidenceInput>,
    pub privacy_allowed: bool,
    pub vector_index_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct HybridRecallGateDecision {
    pub allowed: bool,
    pub adapter_path_when_degraded: Option<MemoryRecallAdapterPath>,
    pub degraded_reason: Option<MemoryRecallDegradedReason>,
    pub evidence_ref: Option<String>,
    pub readiness_state: String,
    pub policy_state: String,
    pub privacy_state: String,
    pub index_state: String,
}

pub fn build_hybrid_recall_gate_decision(input: HybridRecallGateInput) -> HybridRecallGateDecision {
    let readiness_state = input
        .memory_quality
        .vector_candidate_readiness
        .as_str()
        .to_owned();
    let policy_state = if input.policy.hybrid_recall_enabled {
        "enabled"
    } else {
        "disabled"
    }
    .to_owned();
    let privacy_state = if input.privacy_allowed {
        "allowed"
    } else {
        "denied"
    }
    .to_owned();
    let index_state = if input.vector_index_available {
        "available"
    } else {
        "unavailable"
    }
    .to_owned();
    let fallback_ref = format!(
        "memory-quality:{}:{}",
        input.memory_quality.workspace_id,
        input.memory_quality.generated_at.unix_timestamp()
    );
    let triage_ref = input
        .triage_evidence
        .as_ref()
        .filter(|evidence| evidence.is_valid_for_workspace(&input.memory_quality.workspace_id))
        .map(|evidence| evidence.evidence_ref(fallback_ref.clone()));

    let degraded_reason = if !input.policy.hybrid_recall_enabled {
        Some(MemoryRecallDegradedReason::VectorPolicyDisabled)
    } else if input.memory_quality.vector_candidate_readiness
        != VectorCandidateReadiness::CandidateReady
    {
        Some(MemoryRecallDegradedReason::VectorReadinessNotMet)
    } else if input.policy.require_vector_triage_evidence && triage_ref.is_none() {
        Some(MemoryRecallDegradedReason::VectorTriageMissing)
    } else if !input.privacy_allowed {
        Some(MemoryRecallDegradedReason::VectorPrivacyDenied)
    } else if !input.vector_index_available {
        Some(MemoryRecallDegradedReason::VectorIndexUnavailable)
    } else {
        None
    };

    HybridRecallGateDecision {
        allowed: degraded_reason.is_none(),
        adapter_path_when_degraded: degraded_reason
            .is_some()
            .then_some(MemoryRecallAdapterPath::VectorDegradedToFts),
        degraded_reason,
        evidence_ref: triage_ref,
        readiness_state,
        policy_state,
        privacy_state,
        index_state,
    }
}

#[async_trait::async_trait]
impl MemoryRecallToolRuntime for MemoryService {
    async fn recall_memory_for_model(
        &self,
        context: crate::app::contracts::TrustedModelRecallContext,
        args: crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs,
    ) -> Result<zen_agent_domain::MemoryRecallOutcome> {
        let session = self
            .deps
            .sessions
            .authorize_memory_session(&context.session().session_id, context.actor())
            .await?;
        anyhow::ensure!(&session == context.session(), "team.retrieval.denied");
        let query = model_recall_query(&session, args)?;
        let outcome = self.recall_finalized_query(query, true).await?;
        let current = self
            .deps
            .sessions
            .authorize_memory_session(&session.session_id, context.actor())
            .await?;
        anyhow::ensure!(current == session, "team.retrieval.denied");
        Ok(outcome)
    }

    async fn recall_memory_on_demand(
        &self,
        input: MemoryOnDemandRecallInput,
    ) -> Result<MemoryOnDemandRecallProjection> {
        let mut query = match build_on_demand_recall_query(&input, OffsetDateTime::now_utc()) {
            Ok(query) => query,
            Err(_) => {
                return Ok(MemoryOnDemandRecallProjection {
                    state: "degraded".to_owned(),
                    reason: "validation_failed".to_owned(),
                    summary: Some("Memory recall was not executed: invalid arguments. Retry with nonblank query_text (1..512 characters), nonempty scopes containing only USER, WORKSPACE, or SESSION (case-sensitive), limit 1..20, and optional char_budget 1..8192 and min_score 0..4294967295. SESSION requires a valid current session.".to_owned()),
                    citations: Vec::new(),
                    rendered_chars: 0,
                    adapter_path: "unknown".to_owned(),
                    candidate_count: 0,
                    scored_count: 0,
                    post_min_score_count: 0,
                    selected_count: 0,
                    zero_match_bucket: None,
                    degraded_reason: Some("validation_failed".to_owned()),
                    top_result_breakdown: None,
                });
            }
        };
        if let Some(id) = query.session_id.as_ref() {
            let session = self
                .deps
                .sessions
                .authorize_memory_session(id, None)
                .await?;
            anyhow::ensure!(
                session.workspace_id == query.workspace_id,
                "team.retrieval.denied"
            );
            query.owner_id = session.owner_id;
        } else {
            anyhow::ensure!(
                self.deps.sessions.local_memory_profile_enabled(),
                "team.retrieval.denied"
            );
        }
        let caller_limit = input.limit;
        let result = self.recall_finalized_query(query, false).await;
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error)
                if error
                    .chain()
                    .any(|cause| cause.to_string().contains(".denied")) =>
            {
                return Err(error)
            }
            Err(_) => {
                return Ok(MemoryOnDemandRecallProjection {
                    state: "degraded".to_owned(),
                    reason: "store_unavailable".to_owned(),
                    summary: None,
                    citations: Vec::new(),
                    rendered_chars: 0,
                    adapter_path: "unknown".to_owned(),
                    candidate_count: 0,
                    scored_count: 0,
                    post_min_score_count: 0,
                    selected_count: 0,
                    zero_match_bucket: None,
                    degraded_reason: Some("store_unavailable".to_owned()),
                    top_result_breakdown: None,
                });
            }
        };
        Ok(project_finalized_operator_recall_results(
            outcome,
            caller_limit,
            input.char_budget,
        ))
    }
}

fn model_recall_query(
    session: &zen_agent_domain::SessionRecord,
    args: crate::memory::workflow::on_demand_recall::ModelMemoryRecallArgs,
) -> Result<zen_agent_domain::MemoryRecallQuery> {
    let input = MemoryOnDemandRecallInput {
        workspace_id: session.workspace_id.clone(),
        session_id: Some(session.session_id.0.to_string()),
        query_text: args.query_text,
        scopes: args.scopes,
        limit: args.limit,
        min_score: args.min_score,
        char_budget: args.char_budget,
        external_scope: args.external_scope,
    };
    let mut query = build_on_demand_recall_query(&input, OffsetDateTime::now_utc())?;
    query.owner_id = session.owner_id;
    Ok(query)
}

impl MemoryService {
    /// Resolve the exact recalled IDs in their original scope. A new search
    /// could select different records and cannot authorize the old excerpts.
    pub(crate) async fn authorize_replayed_memory(
        &self,
        session: &zen_agent_domain::SessionRecord,
        actor: Option<&zen_agent_domain::ActorContext>,
        arguments: &str,
        output: &serde_json::Value,
    ) -> Result<()> {
        use anyhow::{anyhow, ensure};
        use zen_agent_domain::{MemoryId, MemoryIdentity};
        const DENIED: &str = "replay.source_denied";
        let query = model_recall_query(session, serde_json::from_str(arguments)?)?;
        let entries = output["entries"]
            .as_array()
            .ok_or_else(|| anyhow!(DENIED))?;
        let citations = output["citations"]
            .as_array()
            .ok_or_else(|| anyhow!(DENIED))?;
        ensure!(
            entries.len() == citations.len()
                && entries.len() <= query.limit
                && output["selected_count"].as_u64() == Some(entries.len() as u64),
            DENIED
        );
        let identities = entries
            .iter()
            .map(|entry| {
                let id = entry["memory_id"].as_str().ok_or_else(|| anyhow!(DENIED))?;
                Ok(MemoryIdentity(MemoryId(uuid::Uuid::parse_str(id)?)))
            })
            .collect::<Result<Vec<_>>>()?;
        let current = self
            .deps
            .sessions
            .authorize_memory_session(&session.session_id, actor)
            .await?;
        ensure!(&current == session, DENIED);
        let records = self
            .deps
            .memories
            .resolve_recall_records(&query, &identities)
            .await?;
        ensure!(records.len() == identities.len(), DENIED);
        for ((entry, citation), identity) in entries.iter().zip(citations).zip(identities) {
            let record = records
                .iter()
                .find(|r| r.memory_id == identity.0)
                .ok_or_else(|| anyhow!(DENIED))?;
            let excerpt = entry["excerpt"].as_str().ok_or_else(|| anyhow!(DENIED))?;
            let text = zen_agent_domain::redact_credential_text(&record.content);
            let source = format!("memory:{}", record.memory_id.0);
            ensure!(
                entry["scope"] == record.scope.as_str()
                    && entry["source"] == source
                    && citation["memory_id"] == entry["memory_id"]
                    && citation["scope"] == entry["scope"]
                    && citation["source"] == source
                    && !excerpt.is_empty()
                    && text.starts_with(excerpt)
                    && entry["truncated"].as_bool() == Some(excerpt.len() < text.len()),
                DENIED
            );
        }
        Ok(())
    }

    async fn recall_finalized_query(
        &self,
        query: zen_agent_domain::MemoryRecallQuery,
        model: bool,
    ) -> Result<zen_agent_domain::MemoryRecallOutcome> {
        let execution = if model {
            self.deps
                .prompt_context
                .recall_memories_for_model(query)
                .await?
        } else {
            self.deps
                .prompt_context
                .recall_memories_on_demand(query)
                .await?
        };
        anyhow::ensure!(
            !matches!(
                execution.status,
                zen_agent_domain::MemoryRecallExecutionStatus::AllChannelsFailed
                    | zen_agent_domain::MemoryRecallExecutionStatus::AuthoritativeStoreFailed
            ),
            "memory.recall.store_unavailable"
        );
        Ok(execution.outcome)
    }
}
