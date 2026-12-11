use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use time::{format_description::well_known::Rfc3339, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    ChatCompletionRequest, ModelMessageRole, RetrievalError, ToolCallId, ToolCallLifecycleState,
    WebCitation, WebCitationKind,
};
use zen_agent_ports::{ResearchEvidenceRef, ToolCallStorePort};

use super::research_run::{store_error, ResearchRun};

const MAX_ITEMS: usize = 20;
const MAX_CITATIONS: usize = 4;
const MAX_QUOTE_BYTES: usize = 512;
const MAX_TEXT_BYTES: usize = 1600;
pub(crate) const MAX_DRAFT_BYTES: usize = 128 * 1024;

pub(crate) type VisibleEvidence = BTreeMap<String, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ResearchReportDraft {
    claims: Vec<Claim>,
    conflicts: Vec<Conflict>,
    gaps: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claim {
    claim_id: String,
    text: String,
    citations: Vec<Citation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Conflict {
    text: String,
    citations: Vec<Citation>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Citation {
    evidence_id: String,
    start_byte: usize,
    end_byte: usize,
    quote: String,
}

pub(super) fn evidence_id(call_id: &str) -> String {
    Uuid::new_v5(&Uuid::NAMESPACE_OID, call_id.as_bytes()).to_string()
}

fn digest(content: &str) -> String {
    format!("{:x}", Sha256::digest(content.as_bytes()))
}

fn invalid() -> RetrievalError {
    RetrievalError::new("research.citation_invalid")
}

fn unavailable() -> RetrievalError {
    RetrievalError::new("research.state_unavailable")
}

fn evidence_from_page(
    page: &Value,
    call_id: &str,
    snapshot_id: &str,
    origin: &str,
) -> Option<ResearchEvidenceRef> {
    let id = page["evidence_id"].as_str()?;
    let content = page["content"].as_str()?;
    let citation: WebCitation = serde_json::from_value(page["citation"].clone()).ok()?;
    let returned_bytes: usize = page["returned_bytes"].as_u64()?.try_into().ok()?;
    let url = zen_agent_adapters::normalize_web_url(page["url"].as_str()?).ok()?;
    if id != evidence_id(call_id)
        || content.is_empty()
        || content.len() != returned_bytes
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
        offset_bytes: page["offset_bytes"].as_u64()?.try_into().ok()?,
        returned_bytes,
        content_digest: digest(content),
        source_digest: page["content_digest"].as_str()?.to_owned(),
        snapshot_id: snapshot_id.to_owned(),
        fetch_origin: origin.to_owned(),
    })
}

pub(super) async fn index_delivered(
    run: &ResearchRun,
    call_id: &str,
    snapshot_id: &str,
    output: &Value,
) -> Result<(), RetrievalError> {
    for page in output["pages"].as_array().into_iter().flatten() {
        if page["evidence_id"].is_null() {
            continue;
        }
        let url = page["url"].as_str().ok_or_else(unavailable)?;
        let origin = run
            .store
            .research_extract_origin(&run.key, snapshot_id, url)
            .await
            .map_err(store_error)?
            .ok_or_else(unavailable)?;
        let reference =
            evidence_from_page(page, call_id, snapshot_id, &origin).ok_or_else(unavailable)?;
        run.store
            .index_research_evidence(&run.key, &reference)
            .await
            .map_err(store_error)?;
    }
    Ok(())
}

pub(crate) fn collect_visible_evidence(request: &ChatCompletionRequest) -> VisibleEvidence {
    let mut visible = VisibleEvidence::new();
    for message in request
        .messages
        .iter()
        .filter(|message| message.role == ModelMessageRole::Tool)
    {
        let Ok(output) = serde_json::from_str::<Value>(&message.content) else {
            continue;
        };
        for page in output["pages"].as_array().into_iter().flatten() {
            if let (Some(id), Some(content)) =
                (page["evidence_id"].as_str(), page["content"].as_str())
            {
                visible.insert(id.to_owned(), digest(content));
            }
        }
    }
    visible
}

pub(crate) async fn verify_report(
    run: &ResearchRun,
    tool_calls: &dyn ToolCallStorePort,
    visible: &VisibleEvidence,
    raw: &str,
) -> Result<String, RetrievalError> {
    let draft = parse_draft(raw)?;
    let ids: BTreeSet<_> = draft
        .claims
        .iter()
        .flat_map(|claim| &claim.citations)
        .chain(
            draft
                .conflicts
                .iter()
                .flat_map(|conflict| &conflict.citations),
        )
        .map(|citation| citation.evidence_id.as_str())
        .collect();
    let references = run
        .store
        .list_research_evidence(&run.key, OffsetDateTime::now_utc())
        .await
        .map_err(store_error)?;
    let mut evidence = BTreeMap::new();
    for reference in references
        .into_iter()
        .filter(|reference| ids.contains(reference.evidence_id.as_str()))
    {
        if visible.get(&reference.evidence_id) != Some(&reference.content_digest) {
            continue;
        }
        let tool_call_id = Uuid::parse_str(&reference.tool_call_id).map_err(|_| unavailable())?;
        let record = tool_calls
            .get_tool_call(&ToolCallId(tool_call_id))
            .await
            .map_err(store_error)?
            .ok_or_else(unavailable)?;
        if record.task_id.0.to_string() != run.key.task_id
            || record.session_id.0.to_string() != run.key.session_id
            || record.tool_name != "native.web.fetch"
            || record.lifecycle_state != ToolCallLifecycleState::Succeeded
        {
            return Err(unavailable());
        }
        let output: Value =
            serde_json::from_str(record.output_json.as_deref().ok_or_else(unavailable)?)
                .map_err(|_| unavailable())?;
        let snapshot_id = output["snapshot_id"].as_str().ok_or_else(unavailable)?;
        let page = output["pages"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|page| page["evidence_id"].as_str() == Some(reference.evidence_id.as_str()))
            .ok_or_else(unavailable)?;
        if evidence_from_page(
            page,
            &reference.tool_call_id,
            snapshot_id,
            &reference.fetch_origin,
        )
        .as_ref()
            != Some(&reference)
        {
            return Err(unavailable());
        }
        let content = page["content"].as_str().ok_or_else(unavailable)?.to_owned();
        evidence.insert(reference.evidence_id.clone(), (reference, content));
    }
    render(draft, &evidence)
}

fn parse_draft(raw: &str) -> Result<ResearchReportDraft, RetrievalError> {
    if raw.len() > MAX_DRAFT_BYTES {
        return Err(invalid());
    }
    let draft: ResearchReportDraft = serde_json::from_str(raw).map_err(|_| invalid())?;
    if [draft.claims.len(), draft.conflicts.len(), draft.gaps.len()]
        .iter()
        .any(|n| *n > MAX_ITEMS)
        || draft.claims.is_empty() && draft.conflicts.is_empty() && draft.gaps.is_empty()
    {
        return Err(invalid());
    }
    Ok(draft)
}

fn render(
    draft: ResearchReportDraft,
    evidence: &BTreeMap<String, (ResearchEvidenceRef, String)>,
) -> Result<String, RetrievalError> {
    let mut report = String::new();
    let mut sources = Vec::new();
    let mut claim_ids = BTreeSet::new();
    if !draft.claims.is_empty() {
        report.push_str("## Findings\n\n");
        for claim in &draft.claims {
            if claim.claim_id.trim().is_empty()
                || claim.claim_id.len() > 64
                || !claim_ids.insert(claim.claim_id.as_str())
            {
                return Err(invalid());
            }
            write_item(
                &mut report,
                &claim.text,
                &claim.citations,
                evidence,
                false,
                &mut sources,
            )?;
        }
    }
    if !draft.conflicts.is_empty() {
        report.push_str("\n## Conflicting evidence\n\n");
        for conflict in &draft.conflicts {
            write_item(
                &mut report,
                &conflict.text,
                &conflict.citations,
                evidence,
                true,
                &mut sources,
            )?;
        }
    }
    if !draft.gaps.is_empty() {
        report.push_str("\n## Evidence gaps\n\n");
        for gap in draft.gaps {
            report.push_str(&format!("- {}\n", checked_text(&gap)?));
        }
    }
    if !sources.is_empty() {
        report.push_str("\n## Sources\n\n");
        for (index, (reference, quote)) in sources.into_iter().enumerate() {
            report.push_str(&format!(
                "{}. <{}> · {} · SHA-256 `{}`\n   “{}”\n",
                index + 1,
                reference.url,
                reference.fetched_at,
                reference.content_digest,
                escaped(quote)
            ));
        }
    }
    Ok(report.trim().to_owned())
}

fn write_item<'a>(
    report: &mut String,
    text: &str,
    citations: &'a [Citation],
    evidence: &'a BTreeMap<String, (ResearchEvidenceRef, String)>,
    conflict: bool,
    sources: &mut Vec<(&'a ResearchEvidenceRef, &'a str)>,
) -> Result<(), RetrievalError> {
    if !(1..=MAX_CITATIONS).contains(&citations.len()) {
        return Err(invalid());
    }
    report.push_str(&format!("- {}", checked_text(text)?));
    let mut urls = BTreeSet::new();
    for citation in citations {
        let (reference, content) = evidence.get(&citation.evidence_id).ok_or_else(invalid)?;
        let quote = content
            .get(citation.start_byte..citation.end_byte)
            .ok_or_else(invalid)?;
        if quote.is_empty() || quote.len() > MAX_QUOTE_BYTES || quote != citation.quote {
            return Err(invalid());
        }
        urls.insert(reference.url.as_str());
        sources.push((reference, quote));
        report.push_str(&format!(" [{}]", sources.len()));
    }
    if conflict && urls.len() < 2 {
        return Err(invalid());
    }
    report.push('\n');
    Ok(())
}

fn checked_text(text: &str) -> Result<String, RetrievalError> {
    if text.trim().is_empty() || text.len() > MAX_TEXT_BYTES {
        return Err(invalid());
    }
    Ok(escaped(text))
}

fn escaped(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for ch in text.chars() {
        if ch.is_control() {
            escaped.push(' ');
            continue;
        }
        if matches!(
            ch,
            '\\' | '`' | '*' | '_' | '[' | ']' | '<' | '>' | '&' | '~' | '|'
        ) {
            escaped.push('\\');
        }
        escaped.push(ch);
    }
    escaped
}

#[cfg(feature = "web-test-fixture")]
pub(crate) fn verify_for_fixture(
    raw: &str,
    sources: &[(&str, &str, &str)],
) -> Result<String, RetrievalError> {
    let evidence = sources
        .iter()
        .map(|(id, url, content)| {
            let reference = ResearchEvidenceRef {
                evidence_id: (*id).into(),
                tool_call_id: "fixture".into(),
                url: (*url).into(),
                fetched_at: "2026-12-11T00:00:00Z".into(),
                content_scope: WebCitationKind::ExtractedPage,
                offset_bytes: 0,
                returned_bytes: content.len(),
                content_digest: digest(content),
                source_digest: digest(content),
                snapshot_id: "fixture".into(),
                fetch_origin: "fixture".into(),
            };
            (
                reference.evidence_id.clone(),
                (reference, (*content).to_owned()),
            )
        })
        .collect();
    render(parse_draft(raw)?, &evidence)
}
