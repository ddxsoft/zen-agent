#![allow(dead_code)]
#[path = "../../../zen-agent-adapters/tests/support/document_bundle.rs"]
mod bytes;
#[path = "document_delivery.rs"]
mod content;
use async_trait::async_trait;
pub use content::outputs;
use std::{
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        Arc,
    },
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zen_agent_app::document_delivery::service::DocumentDeliveryService;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::document_delivery::*;
pub struct Engine {
    pub starts: AtomicUsize,
    pub approved: AtomicBool,
    pub release: AtomicBool,
    pub ignore_stop: bool,
    pub uncertain: bool,
    pub render_fail: bool,
    pub missing: AtomicBool,
}
#[async_trait]
impl DocumentEnginePort for Engine {
    fn identity(&self) -> AccessResult<DocumentEngineIdentity> {
        if self.missing.load(Ordering::SeqCst) {
            Err(AccessError::new("setup_needed", 503, false))
        } else {
            Ok(bytes::identity())
        }
    }
    async fn execute(
        &self,
        input: DocumentEngineInput,
        cancel: CancellationToken,
    ) -> AccessResult<DocumentEngineOutcome> {
        if cancel.is_cancelled() {
            return Ok(stopped(false, true, false));
        }
        if !self.approved.load(Ordering::SeqCst) {
            return Ok(DocumentEngineOutcome::AwaitingApproval(DocumentApproval {
                request_id: uuid::Uuid::new_v5(
                    &uuid::Uuid::NAMESPACE_OID,
                    input.export_id.as_bytes(),
                )
                .to_string(),
                plan_digest: "f".repeat(64),
                expires_at: input.created_at + time::Duration::minutes(10),
            }));
        }
        self.starts.fetch_add(1, Ordering::SeqCst);
        while !self.release.load(Ordering::SeqCst) {
            if cancel.is_cancelled() && !self.ignore_stop {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        if self.uncertain || cancel.is_cancelled() || self.render_fail {
            return Ok(stopped(
                self.uncertain,
                cancel.is_cancelled(),
                self.render_fail,
            ));
        }
        Ok(DocumentEngineOutcome::Completed(bytes::bundle(&input)))
    }
}
fn stopped(blocked: bool, cancelled: bool, render: bool) -> DocumentEngineOutcome {
    DocumentEngineOutcome::Stopped {
        phase: if blocked {
            DocumentExportPhase::Interrupted
        } else if cancelled {
            DocumentExportPhase::Cancelled
        } else {
            DocumentExportPhase::Failed
        },
        execution_blocked: blocked,
        export_status: if render {
            DocumentStageStatus::Succeeded
        } else {
            DocumentStageStatus::Failed
        },
        render_status: if render {
            DocumentStageStatus::Failed
        } else {
            DocumentStageStatus::Pending
        },
        error_code: if render {
            "pdf_render_failed"
        } else {
            "execution_stopped"
        }
        .into(),
    }
}
pub struct Fixture {
    pub content: outputs::Fixture,
    pub ready: OutputRecord,
    pub service: DocumentDeliveryService,
    pub engine: Arc<Engine>,
}
impl Fixture {
    pub fn model_calls(&self) -> usize {
        self.content.calls.lock().unwrap().len()
    }
    pub fn web_calls(&self) -> usize {
        0
    }
    pub fn worker_starts(&self) -> usize {
        self.engine.starts.load(Ordering::SeqCst)
    }
    pub fn available_worker_slots(&self) -> usize {
        self.service.supervisor().available_worker_slots()
    }
    pub async fn phase(&self, id: &str, phase: DocumentExportPhase) -> DocumentExportView {
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let r = self.service.get(&self.content.principal, id).await.unwrap();
            if r.phase == phase {
                return r;
            }
            assert!(
                tokio::time::Instant::now() < end,
                "wanted {phase:?}, got {r:?}"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
    pub async fn started(&self, n: usize) {
        let end = tokio::time::Instant::now() + Duration::from_secs(10);
        while self.worker_starts() < n {
            assert!(tokio::time::Instant::now() < end);
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }
}
pub async fn fixture(
    approved: bool,
    slow: bool,
    ignore_stop: bool,
    uncertain: bool,
    render_fail: bool,
) -> Fixture {
    let f = outputs::fixture_with_contracts(content::report_contracts(true), "report", false)
        .await
        .unwrap();
    let accepted = f
        .outputs
        .accept_output(&f.principal, &f.session_id, f.command.clone())
        .await
        .unwrap();
    let ready = outputs::terminal(&f, &accepted.output_id).await;
    assert_eq!(ready.phase, OutputPhase::Ready);
    let engine = Arc::new(Engine {
        starts: AtomicUsize::new(0),
        approved: AtomicBool::new(approved),
        release: AtomicBool::new(!slow),
        ignore_stop,
        uncertain,
        render_fail,
        missing: AtomicBool::new(false),
    });
    let service = DocumentDeliveryService::from_access(
        &f.access,
        f.store.clone(),
        f.store.clone(),
        engine.clone(),
    );
    Fixture {
        content: f,
        ready,
        service,
        engine,
    }
}
pub fn command() -> DocumentExportCommand {
    DocumentExportCommand {
        client_export_id: uuid::Uuid::new_v4().to_string(),
        format: "pdf".into(),
        layout_id: "report-a4-v1".into(),
    }
}
