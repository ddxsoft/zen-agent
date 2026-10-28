use crate::FilesystemWorkspaceOutputBroker;
use async_trait::async_trait;
use zen_agent_domain::{document_delivery::*, mobile_access::*, BrokeredOutputCandidateEvidence};
use zen_agent_ports::document_delivery::DocumentBundleReadPort;

#[async_trait]
impl DocumentBundleReadPort for FilesystemWorkspaceOutputBroker {
    async fn read_sealed(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        expected: &DocumentEngineInput,
    ) -> AccessResult<DocumentBundle> {
        let invalid = || AccessError::new("invalid_document_bundle", 502, false);
        expected.validate()?;
        let mut files = self
            .read_document_files(candidate)
            .await
            .map_err(|_| invalid())?;
        let raw = files.remove("manifest.json").ok_or_else(invalid)?;
        let manifest: DocumentWorkerManifest = serde_json::from_value(parse_json_strict(
            std::str::from_utf8(&raw).map_err(|_| invalid())?,
        )?)
        .map_err(|_| invalid())?;
        if !(1..=20).contains(&manifest.page_count) {
            return Err(invalid());
        }
        let pdf = files.remove("report.pdf").ok_or_else(invalid)?;
        let mut pages = Vec::new();
        for page in 1..=manifest.page_count {
            pages.push(
                files
                    .remove(&format!("page-{page:03}.png"))
                    .ok_or_else(invalid)?,
            );
        }
        if !files.is_empty() {
            return Err(invalid());
        }
        let bundle = DocumentBundle {
            manifest,
            pdf,
            pages,
        };
        bundle.validate(expected)?;
        Ok(bundle)
    }
}
