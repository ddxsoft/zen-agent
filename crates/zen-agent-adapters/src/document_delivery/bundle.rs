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
        match self.read_sealed_result(candidate, expected).await? {
            DocumentSealedOutcome::Completed(bundle) => Ok(bundle),
            DocumentSealedOutcome::Failed { error_code, .. } => {
                Err(AccessError::new(error_code, 422, false))
            }
        }
    }
    async fn read_sealed_result(
        &self,
        candidate: &BrokeredOutputCandidateEvidence,
        expected: &DocumentEngineInput,
    ) -> AccessResult<DocumentSealedOutcome> {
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
        if manifest.page_count > 20 || manifest.files.len() > 21 {
            return Err(invalid());
        }
        let pdf = files.remove("report.pdf");
        let mut pages = Vec::new();
        for page in 1..manifest.files.len() {
            pages.push(
                files
                    .remove(&format!("page-{page:03}.png"))
                    .ok_or_else(invalid)?,
            );
        }
        if !files.is_empty() {
            return Err(invalid());
        }
        DocumentSealedOutcome::new(expected, manifest, pdf, pages)
    }
}
