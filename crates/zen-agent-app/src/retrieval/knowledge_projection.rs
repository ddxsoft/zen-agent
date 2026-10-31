//! Full JSON budgets preserve citation identities and original chunk digests.
use super::{
    knowledge_references::{KnowledgeReferenceStore, ReferenceLease},
    snapshots::RetrievalScope,
};
use crate::KnowledgeSearchResponse;
use serde_json::{json, Value};
use time::OffsetDateTime;
use zen_agent_domain::*;
const PLACEHOLDER: &str = "00000000-0000-4000-8000-000000000000";
pub struct PreparedKnowledgeProjection {
    pub(crate) value: Value,
    pub(crate) lease: ReferenceLease,
}
impl PreparedKnowledgeProjection {
    pub fn value(&self) -> &Value {
        &self.value
    }
    pub fn commit(self, now: OffsetDateTime) -> Result<Value, RetrievalError> {
        self.lease.commit(now)?;
        Ok(self.value)
    }
}
fn small() -> RetrievalError {
    RetrievalError::new("retrieval.output_budget_too_small")
}
fn response_limit() -> RetrievalError {
    RetrievalError::new("knowledge.backend_response_limit")
}
fn size(v: &Value) -> Result<usize, RetrievalError> {
    Ok(serde_json::to_vec(v).map_err(|_| small())?.len())
}
fn prefix(text: &str, limit: usize) -> usize {
    let mut n = text.len().min(limit);
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    n
}
pub(crate) fn validate_citation(c: &KnowledgeCitation) -> Result<(), RetrievalError> {
    let r = &c.reference;
    if c.title.as_str().len() > 512
        || [
            Some(r.backend_id.as_str()),
            Some(r.source_id.as_str()),
            Some(r.document_id.as_str()),
            r.chunk_id.as_ref().map(|x| x.as_str()),
            r.content_digest.as_ref().map(|x| x.as_str()),
        ]
        .into_iter()
        .flatten()
        .any(|s| s.is_empty() || s.len() > 128)
        || r.uri.as_ref().is_some_and(|u| u.as_str().len() > 2048)
    {
        return Err(response_limit());
    }
    Ok(())
}
fn validate_metadata(m: &KnowledgeMetadata) -> Result<(), RetrievalError> {
    if m.as_map().len() > 32
        || m.as_map()
            .iter()
            .any(|(k, v)| k.len() > 64 || v.len() > 512)
    {
        return Err(response_limit());
    }
    Ok(())
}
pub(crate) fn validate_document(d: &KnowledgeDocument) -> Result<(), RetrievalError> {
    if d.content.as_str().is_empty()
        || d.content.as_str().len() > 65536
        || d.content_type
            .as_ref()
            .is_some_and(|x| x.as_str().len() > 128)
    {
        return Err(response_limit());
    }
    validate_citation(&d.citation)?;
    validate_metadata(&d.metadata)
}
pub(crate) fn validate_hits(r: &KnowledgeSearchResponse) -> Result<(), RetrievalError> {
    if r.hits.len() > 20 || r.diagnostics.backend_diagnostics.len() > 64 {
        return Err(response_limit());
    }
    for h in &r.hits {
        if h.excerpt.as_str().len() > 16384 {
            return Err(response_limit());
        }
        validate_citation(&h.citation)?;
        validate_metadata(&h.metadata)?;
    }
    if serde_json::to_vec(&r.hits)
        .map_err(|_| response_limit())?
        .len()
        > 262144
    {
        return Err(response_limit());
    }
    Ok(())
}
fn search_value(
    r: &KnowledgeSearchResponse,
    count: usize,
    blocked: usize,
    reasons: &[String],
    search_id: Option<&str>,
) -> Result<Value, RetrievalError> {
    let mut hits = serde_json::to_value(&r.hits[..count]).map_err(|_| response_limit())?;
    for h in hits.as_array_mut().ok_or_else(response_limit)? {
        h["reference_id"] = json!(PLACEHOLDER);
    }
    let output = count < r.hits.len();
    let truncated = output || r.diagnostics.truncated || blocked > 0;
    let state = if blocked > 0 {
        if count == 0 {
            "failed"
        } else {
            "degraded"
        }
    } else {
        match r.diagnostics.state {
            KnowledgeSearchState::Ready if !truncated && count > 0 => "ready",
            KnowledgeSearchState::ZeroMatch => "zero_match",
            KnowledgeSearchState::Blocked | KnowledgeSearchState::Timeout => "failed",
            _ => {
                if count == 0 {
                    "failed"
                } else {
                    "degraded"
                }
            }
        }
    };
    let mut value = json!({"hits":hits,"state":state,"diagnostics":r.diagnostics,"truncated":truncated,"partial_reason":if output {Some("output_limit")}else if blocked>0 {Some("content_blocked")}else if truncated {Some("source_limit")}else{None}});
    if let Some(id) = search_id {
        value["search_id"] = json!(id);
    }
    if blocked > 0 {
        value["guard_blocked_count"] = json!(blocked);
        value["guard_reason_codes"] = json!(reasons);
    }
    Ok(value)
}
pub fn project_knowledge_search(
    store: &KnowledgeReferenceStore,
    scope: &RetrievalScope,
    result: &KnowledgeSearchResponse,
    budget: usize,
    now: OffsetDateTime,
) -> Result<PreparedKnowledgeProjection, RetrievalError> {
    project_knowledge_search_with_guard(store, scope, result, budget, now, 0, &[], None)
}
pub(crate) fn project_knowledge_search_with_guard(
    store: &KnowledgeReferenceStore,
    scope: &RetrievalScope,
    result: &KnowledgeSearchResponse,
    budget: usize,
    now: OffsetDateTime,
    blocked: usize,
    reasons: &[String],
    search_id: Option<&str>,
) -> Result<PreparedKnowledgeProjection, RetrievalError> {
    validate_output_bytes(budget)?;
    validate_hits(result)?;
    let mut count = 0;
    for n in 1..=result.hits.len() {
        if size(&search_value(result, n, blocked, reasons, search_id)?)? > budget {
            break;
        }
        count = n;
    }
    if count == 0 && !result.hits.is_empty() {
        return Err(small());
    }
    let mut value = search_value(result, count, blocked, reasons, search_id)?;
    if size(&value)? > budget {
        return Err(small());
    }
    let refs = result.hits[..count]
        .iter()
        .map(|h| h.citation.reference.clone())
        .collect::<Vec<_>>();
    let lease = store.prepare(scope, &refs, now)?;
    for (hit, id) in value["hits"]
        .as_array_mut()
        .ok_or_else(response_limit)?
        .iter_mut()
        .zip(&lease.ids)
    {
        hit["reference_id"] = json!(id);
    }
    if size(&value)? > budget {
        return Err(small());
    }
    Ok(PreparedKnowledgeProjection { value, lease })
}
fn fetch_value(
    d: &KnowledgeDocument,
    n: usize,
    output: bool,
    adapter_kind: Option<&KnowledgeAdapterKind>,
) -> Value {
    let truncated = n < d.content.as_str().len();
    json!({"adapter_kind":adapter_kind,"state":if truncated{"partial"}else{"ready"},"citation":d.citation,"content":&d.content.as_str()[..n],"content_type":d.content_type,"freshness":d.freshness,"metadata":d.metadata,"returned_bytes":n,"content_truncated":truncated,"partial_reason":if output{Some("output_limit")}else if truncated{Some("content_limit")}else{None}})
}
pub fn project_knowledge_fetch(
    document: &KnowledgeDocument,
    max_bytes: usize,
    budget: usize,
) -> Result<Value, RetrievalError> {
    project_knowledge_fetch_with_backend(document, max_bytes, budget, None)
}
pub(crate) fn project_knowledge_fetch_with_backend(
    document: &KnowledgeDocument,
    max_bytes: usize,
    budget: usize,
    adapter_kind: Option<&KnowledgeAdapterKind>,
) -> Result<Value, RetrievalError> {
    validate_output_bytes(budget)?;
    if !(4..=32768).contains(&max_bytes) {
        return Err(invalid_argument());
    }
    validate_document(document)?;
    let text = document.content.as_str();
    let full = prefix(text, max_bytes);
    let v = fetch_value(document, full, false, adapter_kind);
    if size(&v)? <= budget {
        return Ok(v);
    }
    let (mut low, mut high) = (0, full.min(budget));
    while low < high {
        let mid = low + (high - low).div_ceil(2);
        let n = prefix(text, mid);
        if size(&fetch_value(document, n, true, adapter_kind))? <= budget {
            low = mid;
        } else {
            high = mid - 1;
        }
    }
    let n = prefix(text, low);
    if n == 0 {
        return Err(small());
    }
    let v = fetch_value(document, n, true, adapter_kind);
    if size(&v)? > budget {
        return Err(small());
    }
    Ok(v)
}
