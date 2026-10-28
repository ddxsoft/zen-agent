//! Fixed report content contracts. These values carry no process authority.
use crate::mobile_access::{
    parse_json_strict, AccessError, AccessResult, OutputPhase, OutputRecord, ValidatedOutput,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashSet;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportDocument {
    pub schema_version: String,
    pub title: String,
    pub sections: Vec<ReportSection>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportSection {
    pub heading: String,
    pub paragraphs: Vec<ReportParagraph>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportParagraph {
    pub text: String,
    pub evidence_ids: Vec<String>,
}
impl ReportDocument {
    pub fn from_json(value: Value) -> AccessResult<Self> {
        let invalid = || AccessError::new("invalid_report_document", 422, false);
        let raw = serde_json::to_string(&value).map_err(|_| invalid())?;
        // The existing generation budget includes JSON string escaping.
        if serde_json::to_vec(&raw).map_err(|_| invalid())?.len() > 16384 {
            return Err(invalid());
        }
        let report: Self = serde_json::from_value(value).map_err(|_| invalid())?;
        let text_ok = |text: &str, limit| !text.trim().is_empty() && text.len() <= limit;
        if report.schema_version != "zen-report-v1"
            || !text_ok(&report.title, 256)
            || !(1..=20).contains(&report.sections.len())
            || report
                .sections
                .iter()
                .map(|s| s.paragraphs.len())
                .sum::<usize>()
                > 100
        {
            return Err(invalid());
        }
        for section in &report.sections {
            if !text_ok(&section.heading, 256) || !(1..=20).contains(&section.paragraphs.len()) {
                return Err(invalid());
            }
            for paragraph in &section.paragraphs {
                let mut seen = HashSet::new();
                if !text_ok(&paragraph.text, 4096)
                    || !(1..=4).contains(&paragraph.evidence_ids.len())
                    || paragraph.evidence_ids.iter().any(|id| {
                        id.len() != 36 || Uuid::parse_str(id).is_err() || !seen.insert(id)
                    })
                {
                    return Err(invalid());
                }
            }
        }
        Ok(report)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReportProjectionIdentity {
    pub revision: String,
    pub report_pointer: String,
    pub schema_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReportSource {
    pub artifact_id: String,
    pub evidence_id: String,
    pub role: String,
    pub frozen_context_sha256: String,
    pub locator: String,
    pub knowledge_reference: Option<crate::KnowledgeReference>,
}

/// Only checked projection of an immutable Ready output can construct this value.
#[derive(Debug, Clone, Serialize)]
pub struct ValidatedReport {
    report: ReportDocument,
    sources: Vec<ReportSource>,
}
impl ValidatedReport {
    pub fn from_ready_output(
        output: &OutputRecord,
        expected: &ReportProjectionIdentity,
    ) -> AccessResult<Self> {
        let unavailable = || AccessError::new("document_not_exportable", 422, false);
        if output.phase != OutputPhase::Ready {
            return Err(unavailable());
        }
        let document = output.document.as_ref().ok_or_else(unavailable)?;
        let identity: ReportProjectionIdentity =
            serde_json::from_value(document["provenance"]["report_projection"].clone())
                .map_err(|_| unavailable())?;
        if identity != *expected {
            return Err(unavailable());
        }
        let draft: ReportDocument = serde_json::from_value(document["draft"].clone())
            .map_err(|_| AccessError::new("invalid_report_document", 422, false))?;
        let context = parse_json_strict(output.frozen.json())?;
        let frozen = context["sources"]
            .as_array()
            .filter(|sources| (2..=4).contains(&sources.len()))
            .ok_or_else(AccessError::invalid_result)?;
        let selected = output
            .command
            .artifact_refs
            .iter()
            .map(|r| r.artifact_id.as_str())
            .collect::<HashSet<_>>();
        let mut artifacts = HashSet::new();
        let mut evidence = HashSet::new();
        let mut sources = Vec::new();
        for source in frozen {
            let artifact = source["artifact_id"]
                .as_str()
                .ok_or_else(AccessError::invalid_result)?;
            let id = source["evidence_id"]
                .as_str()
                .ok_or_else(AccessError::invalid_result)?;
            let role = source["role"]
                .as_str()
                .ok_or_else(AccessError::invalid_result)?;
            if !selected.contains(artifact)
                || !artifacts.insert(artifact)
                || !evidence.insert(id)
                || id.len() != 36
                || Uuid::parse_str(id).is_err()
                || role.trim().is_empty()
                || role.len() > 128
            {
                return Err(AccessError::invalid_result());
            }
            // Only a separately frozen typed reference is trusted. Arbitrary payload keys
            // are never interpreted as citations, URLs, titles, or page locators.
            let knowledge_reference = source
                .get("knowledge_reference")
                .filter(|v| !v.is_null())
                .map(|v| {
                    serde_json::from_value(v.clone()).map_err(|_| AccessError::invalid_result())
                })
                .transpose()?;
            sources.push(ReportSource {
                artifact_id: artifact.into(),
                evidence_id: id.into(),
                role: role.into(),
                frozen_context_sha256: output.frozen.sha256().into(),
                locator: format!(
                    "artifact:{artifact}#context-sha256:{}",
                    output.frozen.sha256()
                ),
                knowledge_reference,
            });
        }
        if artifacts.len() != selected.len() {
            return Err(AccessError::invalid_result());
        }
        for paragraph in draft.sections.iter().flat_map(|s| &s.paragraphs) {
            let mut seen = HashSet::new();
            if !(1..=4).contains(&paragraph.evidence_ids.len())
                || paragraph
                    .evidence_ids
                    .iter()
                    .any(|id| !evidence.contains(id.as_str()) || !seen.insert(id))
            {
                return Err(AccessError::new("invalid_document_reference", 422, false));
            }
        }
        let report = ReportDocument::from_json(document["draft"].clone())?;
        let generation = output
            .generation_result
            .clone()
            .ok_or_else(AccessError::invalid_result)?;
        let validation = output
            .validation_result
            .clone()
            .ok_or_else(AccessError::invalid_result)?;
        let provenance = &document["provenance"];
        if provenance["preset_id"] != output.preset_id
            || provenance["preset_revision"] != output.preset_revision
            || provenance["preset_digest"] != output.preset_digest
            || provenance["context_sha256"] != output.frozen.sha256()
            || provenance["document_sha256"] != generation.sha256()
        {
            return Err(AccessError::invalid_result());
        }
        ValidatedOutput::new(&output.frozen, generation, validation, document.clone())?;
        Ok(Self { report, sources })
    }
    pub fn report(&self) -> &ReportDocument {
        &self.report
    }
    pub fn sources(&self) -> &[ReportSource] {
        &self.sources
    }
}
