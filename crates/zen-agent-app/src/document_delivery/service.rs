use super::supervisor::DocumentDeliverySupervisor;
use crate::mobile_access::{identity::AccessIdentity, service::MobileAccessService};
use std::sync::Arc;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::{document_delivery::*, mobile_outputs::OutputStorePort};
#[derive(Clone)]
pub struct DocumentDeliveryService {
    enabled: bool,
    pub(crate) identity: Arc<AccessIdentity>,
    pub(crate) store: Arc<dyn DocumentExportStorePort>,
    pub(crate) outputs: Arc<dyn OutputStorePort>,
    pub(crate) supervisor: Arc<DocumentDeliverySupervisor>,
}
impl DocumentDeliveryService {
    pub fn from_access(
        access: &MobileAccessService,
        store: Arc<dyn DocumentExportStorePort>,
        outputs: Arc<dyn OutputStorePort>,
        engine: Arc<dyn DocumentEnginePort>,
    ) -> Self {
        Self {
            enabled: true,
            identity: access.identity.clone(),
            supervisor: Arc::new(DocumentDeliverySupervisor::new(
                store.clone(),
                access.identity.clone(),
                engine,
            )),
            store,
            outputs,
        }
    }
    async fn ready(&self, p: &AuthenticatedPrincipal, id: &str) -> AccessResult<()> {
        let view = self.get(p, id).await?;
        if view.phase != DocumentExportPhase::Ready {
            return Err(AccessError::conflict());
        }
        Ok(())
    }
    pub fn supervisor(&self) -> &Arc<DocumentDeliverySupervisor> {
        &self.supervisor
    }
    pub fn with_enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }
    /// Local metadata only; discovering support never dispatches a worker.
    pub fn capability(&self) -> serde_json::Value {
        serde_json::json!({"status":if !self.enabled { "disabled" } else if self.supervisor.admitting() && self.supervisor.engine.identity().is_ok() { "enabled" } else { "setup_needed" },"formats":["pdf"],"layouts":["report-a4-v1"],"max_pages":20,"download_concurrency":2,"download_timeout_seconds":30})
    }
    pub async fn accept(
        &self,
        p: &AuthenticatedPrincipal,
        output: &str,
        command: DocumentExportCommand,
    ) -> AccessResult<DocumentExportView> {
        self.identity.check(p).await?;
        let intent = command.intent_digest(output)?;
        let _admission = self.supervisor.admission.lock().await;
        if let Some(record) = self.store.find(&p.owner, &command.client_export_id).await? {
            if record.intent_digest != intent {
                return Err(AccessError::conflict());
            }
            return Ok(DocumentExportView::from(&record));
        }
        if !self.enabled {
            return Err(AccessError::new("setup_needed", 503, false));
        }
        if !self.supervisor.admitting() {
            return Err(AccessError::unavailable());
        }
        let parent = self
            .outputs
            .get_output(&p.owner, output)
            .await?
            .ok_or_else(AccessError::not_found)?;
        let report = super::projection::project_report(&parent)?;
        let engine = self.supervisor.engine.identity()?;
        let input = DocumentEngineInput::new(
            uuid::Uuid::new_v4().to_string(),
            &report,
            parent.frozen.sha256().into(),
            super::projection::report_projection_identity(),
            engine,
            time::OffsetDateTime::now_utc(),
        )?;
        let record = match self
            .store
            .claim(&p.owner, &parent, &command, &input)
            .await?
        {
            DocumentExportClaim::Replay(record) => return Ok(DocumentExportView::from(&record)),
            DocumentExportClaim::Created(record) => record,
        };
        if let Err(error) = self.supervisor.accept_owned(p.clone(), record.clone()) {
            let mut update = super::supervisor::change(&record, DocumentExportPhase::Failed, false);
            update.error_code = Some("document_accept_failed".into());
            let saved = self
                .store
                .transition(&p.owner, &record.export_id, record.record_revision, &update)
                .await;
            if saved.is_err() {
                self.supervisor
                    .retain_failed_accept(p.clone(), record.export_id);
            }
            return Err(error);
        }
        Ok(DocumentExportView::from(&record))
    }
    pub async fn get(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<DocumentExportView> {
        self.identity.check(p).await?;
        self.store
            .get(&p.owner, id)
            .await?
            .as_ref()
            .map(DocumentExportView::from)
            .ok_or_else(AccessError::not_found)
    }
    pub async fn list(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        page: &PageQuery,
    ) -> AccessResult<Page<DocumentExportView>> {
        self.identity.check(p).await?;
        self.store.list(&p.owner, id, page).await
    }
    pub async fn cancel(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<DocumentExportView> {
        self.identity.check(p).await?;
        let record = super::supervisor::update_record(self.store.as_ref(), &p.owner, id, |r| {
            let mut u = super::supervisor::change(r, r.phase, r.execution_blocked);
            u.cancel_requested = true;
            u
        })
        .await?;
        self.supervisor.cancel(id);
        Ok(DocumentExportView::from(&record))
    }
    pub async fn delete(&self, p: &AuthenticatedPrincipal, id: &str) -> AccessResult<()> {
        self.identity.check(p).await?;
        self.store.delete_terminal(&p.owner, id).await
    }
    pub async fn download_pdf(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
    ) -> AccessResult<Vec<u8>> {
        self.identity.check(p).await?;
        self.ready(p, id).await?;
        let bytes = self
            .store
            .blob(&p.owner, id, DocumentBlobKind::Pdf, 0)
            .await?;
        self.identity.check(p).await?;
        Ok(bytes)
    }
    pub async fn preview_page(
        &self,
        p: &AuthenticatedPrincipal,
        id: &str,
        page: u16,
    ) -> AccessResult<Vec<u8>> {
        self.identity.check(p).await?;
        if !(1..=20).contains(&page) {
            return Err(AccessError::not_found());
        }
        self.ready(p, id).await?;
        let bytes = self
            .store
            .blob(&p.owner, id, DocumentBlobKind::PagePng, page)
            .await?;
        self.identity.check(p).await?;
        Ok(bytes)
    }
}
