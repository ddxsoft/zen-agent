//! Persistent document delivery contracts, separate from the parent content state.
use super::{
    OutputGenerationUsage, ReportDocument, ReportProjectionIdentity, ReportSource, ValidatedReport,
};
use crate::mobile_access::{parse_json_strict, AccessError, AccessResult, OwnerKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use time::OffsetDateTime;
use uuid::Uuid;

pub const DOCUMENT_BUNDLE_MAX: u64 = 16 * 1024 * 1024;
pub const DOCUMENT_STORAGE_MAX: u64 = 256 * 1024 * 1024;
pub const DOCUMENT_EXECUTION_VIEW_MAX: u64 = 32 * 1024 * 1024;
pub const DOCUMENT_EXECUTION_POLICY: &str = "v0.22.2-document-delivery-v1";
pub fn document_resource_limits() -> crate::ResourceLimits {
    crate::ResourceLimits::new(
        1000,
        512 * 1024 * 1024,
        64,
        32 * 1024 * 1024,
        1024 * 1024,
        32 * 1024 * 1024,
        DOCUMENT_BUNDLE_MAX,
        30_000,
        65_536,
        65_536,
    )
    .expect("fixed document budgets satisfy hard limits")
}
pub fn document_sha256(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
pub fn document_digest_valid(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentExportCommand {
    pub client_export_id: String,
    pub format: String,
    pub layout_id: String,
}
impl DocumentExportCommand {
    pub fn validate(&self) -> AccessResult<()> {
        if Uuid::parse_str(&self.client_export_id)
            .map(|id| id.to_string())
            .as_deref()
            != Ok(self.client_export_id.as_str())
            || self.format != "pdf"
            || self.layout_id != "report-a4-v1"
        {
            return Err(AccessError::invalid_input());
        }
        Ok(())
    }
    pub fn intent_digest(&self, output_id: &str) -> AccessResult<String> {
        self.validate()?;
        Ok(document_sha256(serde_json::json!({"output_id":output_id,"format":self.format,"layout_id":self.layout_id}).to_string().as_bytes()))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentExportPhase {
    Queued,
    AwaitingApproval,
    Exporting,
    Rendering,
    Ready,
    Failed,
    Cancelled,
    Interrupted,
}
impl DocumentExportPhase {
    pub fn terminal(self) -> bool {
        matches!(
            self,
            Self::Ready | Self::Failed | Self::Cancelled | Self::Interrupted
        )
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentStageStatus {
    Pending,
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Interrupted,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DocumentBlobKind {
    Pdf,
    PagePng,
}
impl DocumentBlobKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::PagePng => "page_png",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentEngineIdentity {
    pub image_digest: String,
    pub worker_sha256: String,
    pub template_sha256: String,
    pub font_regular_sha256: String,
    pub font_bold_sha256: String,
    pub typst_version: String,
    pub poppler_version: String,
}
impl DocumentEngineIdentity {
    pub fn validate(&self) -> AccessResult<()> {
        if !self
            .image_digest
            .strip_prefix("sha256:")
            .is_some_and(document_digest_valid)
            || [
                &self.worker_sha256,
                &self.template_sha256,
                &self.font_regular_sha256,
                &self.font_bold_sha256,
            ]
            .iter()
            .any(|s| !document_digest_valid(s))
            || self.typst_version != "0.15.1"
            || self.poppler_version != "26.07.0"
        {
            return Err(AccessError::new("invalid_document_engine", 422, false));
        }
        Ok(())
    }
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentEngineInput {
    pub export_id: String,
    pub report_json: String,
    pub sources_json: String,
    pub frozen_context_sha256: String,
    pub projection: ReportProjectionIdentity,
    pub engine: DocumentEngineIdentity,
    pub layout_id: String,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
}
impl DocumentEngineInput {
    pub fn new(
        export_id: String,
        report: &ValidatedReport,
        frozen_context_sha256: String,
        projection: ReportProjectionIdentity,
        engine: DocumentEngineIdentity,
        created_at: OffsetDateTime,
    ) -> AccessResult<Self> {
        let input = Self {
            export_id,
            report_json: serde_json::to_string(report.report())
                .map_err(|_| AccessError::invalid_result())?,
            sources_json: serde_json::to_string(report.sources())
                .map_err(|_| AccessError::invalid_result())?,
            frozen_context_sha256,
            projection,
            engine,
            layout_id: "report-a4-v1".into(),
            created_at,
        };
        input.validate()?;
        Ok(input)
    }
    pub fn validate(&self) -> AccessResult<()> {
        self.engine.validate()?;
        if self.export_id.len() != 36
            || Uuid::parse_str(&self.export_id).is_err()
            || !document_digest_valid(&self.frozen_context_sha256)
            || self.layout_id != "report-a4-v1"
            || self.projection.revision != "zen-report-v1"
            || self.projection.report_pointer != "/draft"
            || !document_digest_valid(&self.projection.schema_sha256)
            || self.created_at.unix_timestamp() < 0
            || serde_json::to_vec(self)
                .map_err(|_| AccessError::invalid_result())?
                .len()
                > 65536
        {
            return Err(AccessError::invalid_input());
        }
        let report = ReportDocument::from_json(parse_json_strict(&self.report_json)?)?;
        let sources: Vec<ReportSource> =
            serde_json::from_value(parse_json_strict(&self.sources_json)?)
                .map_err(|_| AccessError::invalid_result())?;
        let mut evidence = HashSet::new();
        let mut artifacts = HashSet::new();
        if !(2..=4).contains(&sources.len())
            || sources.iter().any(|s| {
                s.frozen_context_sha256 != self.frozen_context_sha256
                    || Uuid::parse_str(&s.artifact_id).is_err()
                    || s.artifact_id.len() != 36
                    || s.evidence_id.len() != 36
                    || Uuid::parse_str(&s.evidence_id).is_err()
                    || !artifacts.insert(&s.artifact_id)
                    || !evidence.insert(s.evidence_id.as_str())
                    || s.role.trim().is_empty()
                    || s.role.len() > 128
                    || s.locator
                        != format!(
                            "artifact:{}#context-sha256:{}",
                            s.artifact_id, self.frozen_context_sha256
                        )
            })
            || report
                .sections
                .iter()
                .flat_map(|s| &s.paragraphs)
                .flat_map(|p| &p.evidence_ids)
                .any(|id| !evidence.contains(id.as_str()))
        {
            return Err(AccessError::new("invalid_document_reference", 422, false));
        }
        Ok(())
    }
    pub fn digest(&self) -> AccessResult<String> {
        self.validate()?;
        Ok(document_sha256(
            &serde_json::to_vec(self).map_err(|_| AccessError::invalid_result())?,
        ))
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentApproval {
    pub request_id: String,
    pub plan_digest: String,
    #[serde(with = "time::serde::rfc3339")]
    pub expires_at: OffsetDateTime,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentExportRecord {
    pub export_id: String,
    pub owner: OwnerKey,
    pub output_id: String,
    pub command: DocumentExportCommand,
    pub intent_digest: String,
    pub execution_input_digest: String,
    pub input: DocumentEngineInput,
    pub record_revision: u64,
    pub phase: DocumentExportPhase,
    pub generation_usage: Option<OutputGenerationUsage>,
    pub export_status: DocumentStageStatus,
    pub render_status: DocumentStageStatus,
    pub pdf_sha256: Option<String>,
    pub page_count: Option<u16>,
    pub manifest: Option<DocumentWorkerManifest>,
    pub reserved_bytes: u64,
    pub cancel_requested: bool,
    pub execution_blocked: bool,
    pub execution_epoch: Uuid,
    pub approval: Option<DocumentApproval>,
    pub error_code: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DocumentExportView {
    pub export_id: String,
    pub output_id: String,
    pub client_export_id: String,
    pub record_revision: u64,
    pub phase: DocumentExportPhase,
    pub generation_usage: Option<OutputGenerationUsage>,
    pub export_status: DocumentStageStatus,
    pub render_status: DocumentStageStatus,
    pub pdf_sha256: Option<String>,
    pub page_count: Option<u16>,
    pub engine: DocumentEngineIdentity,
    pub approval: Option<DocumentApproval>,
    pub cancel_requested: bool,
    pub execution_blocked: bool,
    pub error_code: Option<String>,
    #[serde(with = "time::serde::rfc3339")]
    pub created_at: OffsetDateTime,
    #[serde(with = "time::serde::rfc3339")]
    pub updated_at: OffsetDateTime,
}
impl From<&DocumentExportRecord> for DocumentExportView {
    fn from(r: &DocumentExportRecord) -> Self {
        Self {
            export_id: r.export_id.clone(),
            output_id: r.output_id.clone(),
            client_export_id: r.command.client_export_id.clone(),
            record_revision: r.record_revision,
            phase: r.phase,
            generation_usage: r.generation_usage.clone(),
            export_status: r.export_status,
            render_status: r.render_status,
            pdf_sha256: r.pdf_sha256.clone(),
            page_count: r.page_count,
            engine: r.input.engine.clone(),
            approval: r.approval.clone(),
            cancel_requested: r.cancel_requested,
            execution_blocked: r.execution_blocked,
            error_code: r.error_code.clone(),
            created_at: r.created_at,
            updated_at: r.updated_at,
        }
    }
}
#[derive(Debug, Clone)]
pub enum DocumentExportClaim {
    Created(DocumentExportRecord),
    Replay(DocumentExportRecord),
}
#[derive(Debug, Clone)]
pub struct DocumentExportUpdate {
    pub phase: DocumentExportPhase,
    pub execution_epoch: Uuid,
    pub cancel_requested: bool,
    pub execution_blocked: bool,
    pub approval: Option<DocumentApproval>,
    pub error_code: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentManifestFile {
    pub name: String,
    pub mime: String,
    pub bytes: u64,
    pub sha256: String,
    pub width: Option<u32>,
    pub height: Option<u32>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentWorkerManifest {
    pub schema_version: String,
    pub export_id: String,
    pub input_sha256: String,
    pub engine: DocumentEngineIdentity,
    pub export_status: DocumentStageStatus,
    pub render_status: DocumentStageStatus,
    pub error_code: Option<String>,
    pub page_count: u16,
    pub files: Vec<DocumentManifestFile>,
}
#[derive(Debug, Clone)]
pub struct DocumentBundle {
    pub manifest: DocumentWorkerManifest,
    pub pdf: Vec<u8>,
    pub pages: Vec<Vec<u8>>,
}
impl DocumentBundle {
    pub fn validate(&self, input: &DocumentEngineInput) -> AccessResult<u64> {
        let invalid = || AccessError::new("invalid_document_bundle", 502, false);
        let m = &self.manifest;
        let manifest_bytes = serde_json::to_vec(m).map_err(|_| invalid())?.len() as u64;
        if m.schema_version != "zen-document-bundle-v1"
            || m.export_status != DocumentStageStatus::Succeeded
            || m.render_status != DocumentStageStatus::Succeeded
            || m.error_code.is_some()
            || m.export_id != input.export_id
            || m.input_sha256 != input.digest()?
            || m.engine != input.engine
            || !(1..=20).contains(&m.page_count)
            || self.pages.len() != usize::from(m.page_count)
            || m.files.len() != self.pages.len() + 1
            || manifest_bytes > 65536
            || self.pdf.len() > 8 * 1024 * 1024
            || !self.pdf.starts_with(b"%PDF-")
            || !self.pdf.windows(5).any(|w| w == b"%%EOF")
        {
            return Err(invalid());
        }
        let mut total = manifest_bytes;
        for (index, (file, bytes)) in m
            .files
            .iter()
            .zip(std::iter::once(&self.pdf).chain(self.pages.iter()))
            .enumerate()
        {
            let (name, mime) = if index == 0 {
                ("report.pdf".into(), "application/pdf")
            } else {
                (format!("page-{index:03}.png"), "image/png")
            };
            if file.name != name
                || file.mime != mime
                || bytes.is_empty()
                || file.bytes != bytes.len() as u64
                || file.sha256 != document_sha256(bytes)
            {
                return Err(invalid());
            }
            if index == 0 {
                if file.width.is_some() || file.height.is_some() {
                    return Err(invalid());
                }
            } else {
                if bytes.len() > 1024 * 1024
                    || bytes.len() < 45
                    || !bytes.starts_with(b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR")
                    || !bytes.ends_with(b"\0\0\0\0IEND\xaeB`\x82")
                {
                    return Err(invalid());
                }
                let width = u32::from_be_bytes(bytes[16..20].try_into().map_err(|_| invalid())?);
                let height = u32::from_be_bytes(bytes[20..24].try_into().map_err(|_| invalid())?);
                if width == 0
                    || height == 0
                    || width.max(height) > 1600
                    || file.width != Some(width)
                    || file.height != Some(height)
                {
                    return Err(invalid());
                }
            }
            total = total.checked_add(file.bytes).ok_or_else(invalid)?;
            if total > DOCUMENT_BUNDLE_MAX {
                return Err(invalid());
            }
        }
        Ok(total)
    }
}
#[derive(Debug, Clone)]
pub enum DocumentEngineOutcome {
    AwaitingApproval(DocumentApproval),
    Completed(DocumentBundle),
    Stopped {
        phase: DocumentExportPhase,
        execution_blocked: bool,
        export_status: DocumentStageStatus,
        render_status: DocumentStageStatus,
        error_code: String,
    },
}
