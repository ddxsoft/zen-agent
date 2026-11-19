use std::collections::{BTreeMap, HashSet};

use serde::Deserialize;
use serde_json::{json, Value};
use zen_agent_domain::{
    BackgroundJobRecord, MemoryEvidenceChunk, MemoryEvidenceChunkId, SchedulerFailureClass,
    TaskRecord,
};
use zen_agent_ports::{MemoryEvidenceStorePort, SessionStorePort};

use crate::memory::workflow::retrieval::{bounded_line, render_memory_evidence_summary};

pub(crate) const PAYLOAD_SCHEMA: &str = "v0.5.3-m3-job-v1";
pub(crate) const RESCORE_UNSUPPORTED: &str = "memory.derivation.rescore.unsupported";

#[derive(Debug)]
pub(crate) struct DerivationFailure {
    pub code: &'static str,
    pub class: SchedulerFailureClass,
}

impl std::fmt::Display for DerivationFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.code)
    }
}
impl std::error::Error for DerivationFailure {}

fn invalid(code: &'static str) -> DerivationFailure {
    DerivationFailure {
        code,
        class: SchedulerFailureClass::PermanentInput,
    }
}
fn dependency() -> DerivationFailure {
    DerivationFailure {
        code: "memory.derivation.store_unavailable",
        class: SchedulerFailureClass::RetryableDependency,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DerivationPayload {
    schema_version: String,
    chunk_ids: Vec<String>,
}

pub(crate) fn parse_payload(raw: &str) -> Result<DerivationPayload, DerivationFailure> {
    let bad = || invalid("memory.derivation.payload.invalid");
    if raw.len() > 32_768 {
        return Err(bad());
    }
    let mut payload: DerivationPayload = serde_json::from_str(raw).map_err(|_| bad())?;
    if payload.schema_version != PAYLOAD_SCHEMA
        || payload.chunk_ids.is_empty()
        || payload.chunk_ids.len() > 64
    {
        return Err(bad());
    }
    if payload.chunk_ids.iter().any(|id| {
        !id.starts_with("mev:")
            || id.len() <= 4
            || id.len() > 256
            || id.chars().any(char::is_control)
    }) {
        return Err(bad());
    }
    let mut seen = HashSet::new();
    payload.chunk_ids.retain(|id| seen.insert(id.clone()));
    Ok(payload)
}

pub(crate) async fn derive_summary(
    evidence: &dyn MemoryEvidenceStorePort,
    sessions: &dyn SessionStorePort,
    job: &BackgroundJobRecord,
    task: &TaskRecord,
) -> Result<String, DerivationFailure> {
    let payload = parse_payload(&job.payload_json)?;
    // The caller has restored and authorized the persisted task actor. Payload fields
    // never choose a workspace, owner, project, session, task, or arbitrary raw text.
    let session = sessions
        .get_session(&job.session_id)
        .await
        .map_err(|_| dependency())?
        .ok_or_else(|| invalid("memory.derivation.session_missing"))?;
    if job.task_id != task.task_id
        || job.session_id != task.session_id
        || session.workspace_id != task.workspace_id
    {
        return Err(DerivationFailure {
            code: "memory.derivation.scope_denied",
            class: SchedulerFailureClass::PolicyBlocked,
        });
    }
    let mut selected = Vec::new();
    let mut excluded = Vec::new();
    for id in payload.chunk_ids {
        let chunk = evidence
            .get_memory_evidence_chunk(&MemoryEvidenceChunkId(id.clone()))
            .await
            .map_err(|_| dependency())?;
        let reason = match chunk.as_ref() {
            None => Some("missing"),
            Some(chunk)
                if chunk.chunk_id.0 != id
                    || chunk.workspace_id != task.workspace_id
                    || chunk.provenance.source_session_id.as_ref() != Some(&job.session_id)
                    || chunk.provenance.source_task_id.as_ref() != Some(&job.task_id) =>
            {
                Some("scope_mismatch")
            }
            Some(chunk) if !chunk.is_prompt_eligible() => Some("not_admitted_or_accepted"),
            Some(chunk) if chunk.normalized_content.trim().is_empty() => Some("empty_content"),
            Some(_) if selected.len() >= 8 => Some("entry_limit"),
            Some(_) => None,
        };
        if let Some(reason) = reason {
            excluded.push((id, reason));
        } else if let Some(mut chunk) = chunk {
            // Bound retained content in memory as well as the final rendered line.
            chunk.normalized_content = bounded_line(&chunk.normalized_content, 240);
            selected.push(chunk);
        }
    }
    if selected.is_empty() {
        return Err(invalid("memory.derivation.no_eligible_chunks"));
    }
    bounded_artifact(selected, excluded)
}

fn bounded_artifact(
    mut selected: Vec<MemoryEvidenceChunk>,
    mut excluded: Vec<(String, &'static str)>,
) -> Result<String, DerivationFailure> {
    let mut detail_limit = excluded.len();
    loop {
        let mut reasons = BTreeMap::<&str, usize>::new();
        for (_, reason) in &excluded {
            *reasons.entry(reason).or_default() += 1;
        }
        let entries: Vec<Value> = selected.iter().map(|chunk| json!({
            "chunk_id":chunk.chunk_id.0,
            "source_kind":chunk.provenance.source_kind.as_str(),
            "source_session_id":chunk.provenance.source_session_id.as_ref().map(|id|id.0.to_string()),
            "source_task_id":chunk.provenance.source_task_id.as_ref().map(|id|id.0.to_string()),
        })).collect();
        let details: Vec<Value> = excluded
            .iter()
            .take(detail_limit)
            .map(|(id, reason)| json!({"chunk_id":id,"reason":reason}))
            .collect();
        let output = json!({
            "schema_version":"v0.24-m1-evidence-summary-v1",
            "status":"generated", "content_trust":"untrusted_memory_evidence",
            "summary":render_memory_evidence_summary(&selected),
            "entries":entries,
            "included_chunk_ids":selected.iter().map(|chunk|chunk.chunk_id.0.as_str()).collect::<Vec<_>>(),
            "excluded_chunks":details, "excluded_count":excluded.len(),
            "excluded_reason_counts":reasons,
            "excluded_details_omitted_count":excluded.len().saturating_sub(detail_limit),
        }).to_string();
        if output.len() <= 8192 {
            return Ok(output);
        }
        // Trim complete exclusion details first; keep aggregate reasons and the
        // original durable input IDs. Then remove whole summary entries + citations.
        if detail_limit > 0 {
            detail_limit -= 1;
            continue;
        }
        let chunk = selected
            .pop()
            .ok_or_else(|| invalid("memory.derivation.output_budget_exhausted"))?;
        excluded.push((chunk.chunk_id.0, "output_budget"));
        if selected.is_empty() {
            return Err(invalid("memory.derivation.output_budget_exhausted"));
        }
    }
}
