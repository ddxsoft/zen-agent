//! Optional fixed document engine; historical Ready files do not require an engine.
use std::{path::Path, sync::Arc};
use zen_agent_adapters::mobile_access::sqlite::SqliteAccessStore;
use zen_agent_app::{
    document_delivery::service::DocumentDeliveryService,
    mobile_access::service::MobileAccessService,
    sandbox_execution::document_export::DocumentWorkloadRegistration,
};
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::document_delivery::*;
fn setup() -> AccessError {
    AccessError::new("setup_needed", 503, false)
}
struct UnavailableEngine;
#[async_trait::async_trait]
impl DocumentEnginePort for UnavailableEngine {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        Err(setup())
    }
    async fn execute(
        &self,
        _: DocumentEngineInput,
        _: tokio_util::sync::CancellationToken,
    ) -> AccessResult<DocumentEngineOutcome> {
        Err(setup())
    }
}
pub fn load_engine_lock(path: &Path, image: &str) -> AccessResult<DocumentEngineIdentity> {
    let bytes = zen_agent_adapters::document_delivery::staging::read_document_engine_lock(path)
        .map_err(|_| setup())?;
    let value = parse_json_strict(std::str::from_utf8(&bytes).map_err(|_| setup())?)
        .map_err(|_| setup())?;
    let obj = value.as_object().ok_or_else(setup)?;
    if value["schema_version"] != "zen-document-engine-lock-v1"
        || value["layout_id"] != "report-a4-v1"
        || obj.keys().any(|k| {
            !["schema_version", "layout_id", "engine", "build", "sources"].contains(&k.as_str())
        })
    {
        return Err(setup());
    }
    let engine: DocumentEngineIdentity =
        serde_json::from_value(value["engine"].clone()).map_err(|_| setup())?;
    engine.validate().map_err(|_| setup())?;
    if engine.image_digest != image {
        return Err(setup());
    }
    Ok(engine)
}
pub async fn recover(
    store: &SqliteAccessStore,
    owner: &OwnerKey,
    app: &zen_agent_app::ZenAgentApp,
) -> AccessResult<bool> {
    store.reconcile(owner).await?;
    let ready = app.document_recovery_ready().await;
    let mut blocked = false;
    for r in store.recovery_records(owner).await? {
        let retired = if let Some(approval) = &r.approval {
            app.retire_document_approval(&approval.request_id)
                .await
                .is_ok()
        } else {
            true
        };
        if r.execution_blocked && ready && retired {
            store
                .transition(
                    owner,
                    &r.export_id,
                    r.record_revision,
                    &DocumentExportUpdate {
                        stage_result: None,
                        phase: DocumentExportPhase::Interrupted,
                        execution_epoch: r.execution_epoch,
                        cancel_requested: r.cancel_requested,
                        execution_blocked: false,
                        approval: None,
                        error_code: Some("export_interrupted".into()),
                    },
                )
                .await?;
        } else if r.execution_blocked || !retired {
            blocked = true;
        }
    }
    if ready
        && !blocked
        && app
            .recover_document_staging_before_admission()
            .await
            .is_err()
    {
        blocked = true;
    }
    Ok(blocked)
}

/// Uses the service's existing deadline. It never grants a new drain interval.
pub async fn stop_documents(
    store: &dyn DocumentExportStorePort,
    owner: &OwnerKey,
    documents: &DocumentDeliveryService,
    deadline: tokio::time::Instant,
) -> AccessResult<bool> {
    documents.supervisor().request_stop();
    let stopped = documents.supervisor().drain(deadline).await;
    if !stopped {
        documents.supervisor().block_execution();
        store.interrupt_document_epoch(owner).await?;
        tracing::warn!(reason_code = "document.shutdown.uncertain");
    }
    Ok(stopped)
}
pub(crate) async fn assemble(
    config: Option<&zen_agent_core::DocumentDeliveryProfileConfig>,
    access: &MobileAccessService,
    store: Arc<SqliteAccessStore>,
    owner: &OwnerKey,
    blocked: bool,
) -> Arc<DocumentDeliveryService> {
    let enabled = config.is_some_and(|c| c.enabled);
    let engine = if let Some(c) = config.filter(|c| c.enabled) {
        match load_engine_lock(&c.engine_lock_file, &c.image_id) {
            Ok(engine) => {
                let bundle = c.engine_lock_file.parent().unwrap().join("workload");
                access
                    .runtime()
                    .document_delivery_docker_engine(
                        owner.clone(),
                        store.clone(),
                        store.clone(),
                        DocumentWorkloadRegistration {
                            bundle_root: bundle,
                            staging_root: std::path::PathBuf::new(),
                            image_platform: "linux/amd64".into(),
                            engine,
                        },
                    )
                    .await
                    .ok()
            }
            Err(_) => None,
        }
    } else {
        None
    };
    let service = Arc::new(
        DocumentDeliveryService::from_access(
            access,
            store.clone(),
            store,
            engine.unwrap_or_else(|| Arc::new(UnavailableEngine)),
        )
        .with_enabled(enabled),
    );
    if blocked {
        service.supervisor().block_execution();
    }
    service
}
