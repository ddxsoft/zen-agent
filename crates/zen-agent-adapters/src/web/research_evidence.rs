use serde_json::Value;
use sha2::{Digest, Sha256};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;
use zen_agent_domain::{WebCitation, WebCitationKind, RETRIEVAL_OUTPUT_MAX};
use zen_agent_ports::ResearchEvidenceRef;

pub fn research_evidence_id(call_id: &str) -> String {
    Uuid::new_v5(&Uuid::NAMESPACE_OID, call_id.as_bytes()).to_string()
}

pub fn research_page_reference(
    page: &Value,
    call_id: &str,
    snapshot_id: &str,
    origin: &str,
) -> Option<ResearchEvidenceRef> {
    let id = page["evidence_id"].as_str()?;
    let content = page["content"].as_str()?;
    let citation: WebCitation = serde_json::from_value(page["citation"].clone()).ok()?;
    let offset_bytes: usize = page["offset_bytes"].as_u64()?.try_into().ok()?;
    let returned_bytes: usize = page["returned_bytes"].as_u64()?.try_into().ok()?;
    let next_offset: usize = page["next_offset_bytes"].as_u64()?.try_into().ok()?;
    let source_digest = page["content_digest"].as_str()?;
    let url = super::normalize_web_url(page["url"].as_str()?).ok()?;
    if id != research_evidence_id(call_id)
        || content.is_empty()
        || content.len() != returned_bytes
        || returned_bytes > RETRIEVAL_OUTPUT_MAX
        || offset_bytes.checked_add(returned_bytes)? != next_offset
        || source_digest != citation.reference.content_digest.as_ref()?.as_str()
        || !matches!(
            citation.kind,
            WebCitationKind::ExtractedPage | WebCitationKind::ExtractedExcerpt
        )
    {
        return None;
    }
    Some(ResearchEvidenceRef {
        evidence_id: id.to_owned(),
        tool_call_id: call_id.to_owned(),
        url,
        fetched_at: citation.fetched_at.format(&Rfc3339).ok()?,
        content_scope: citation.kind,
        offset_bytes,
        returned_bytes,
        content_digest: format!("{:x}", Sha256::digest(content.as_bytes())),
        source_digest: source_digest.to_owned(),
        snapshot_id: snapshot_id.to_owned(),
        fetch_origin: origin.to_owned(),
    })
}
