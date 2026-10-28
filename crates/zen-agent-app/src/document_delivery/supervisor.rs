//! Service-owned work, independent of the request that accepted it.
use crate::mobile_access::identity::AccessIdentity;
use futures::FutureExt;
use std::{
    collections::BTreeMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{Notify, Semaphore};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::{document_delivery::*, mobile_access::*};
use zen_agent_ports::document_delivery::*;
struct Work {
    principal: AuthenticatedPrincipal,
    id: String,
    cancel: CancellationToken,
}
pub struct DocumentDeliverySupervisor {
    pub(crate) engine: Arc<dyn DocumentEnginePort>,
    store: Arc<dyn DocumentExportStorePort>,
    identity: Arc<AccessIdentity>,
    pub(crate) admission: tokio::sync::Mutex<()>,
    closed: AtomicBool,
    blocked: AtomicBool,
    workers: Arc<Semaphore>,
    work: Mutex<BTreeMap<String, Arc<Work>>>,
    changed: Notify,
}
impl DocumentDeliverySupervisor {
    pub(crate) fn new(
        store: Arc<dyn DocumentExportStorePort>,
        identity: Arc<AccessIdentity>,
        engine: Arc<dyn DocumentEnginePort>,
    ) -> Self {
        Self {
            engine,
            store,
            identity,
            admission: tokio::sync::Mutex::new(()),
            closed: AtomicBool::new(false),
            blocked: AtomicBool::new(false),
            workers: Arc::new(Semaphore::new(1)),
            work: Mutex::new(BTreeMap::new()),
            changed: Notify::new(),
        }
    }
    pub fn available_worker_slots(&self) -> usize {
        if self.blocked.load(Ordering::Acquire) {
            0
        } else {
            self.workers.available_permits()
        }
    }
    pub(crate) fn admitting(&self) -> bool {
        !self.closed.load(Ordering::Acquire) && !self.blocked.load(Ordering::Acquire)
    }
    pub(crate) fn retain_failed_accept(&self, principal: AuthenticatedPrincipal, id: String) {
        self.blocked.store(true, Ordering::Release);
        if let Ok(mut work) = self.work.lock() {
            work.insert(
                id.clone(),
                Arc::new(Work {
                    principal,
                    id,
                    cancel: CancellationToken::new(),
                }),
            );
        }
    }
    pub(crate) fn accept_owned(
        self: &Arc<Self>,
        principal: AuthenticatedPrincipal,
        record: DocumentExportRecord,
    ) -> AccessResult<()> {
        let mut work = self.work.lock().map_err(|_| AccessError::unavailable())?;
        if !self.admitting() {
            return Err(AccessError::unavailable());
        }
        if work.contains_key(&record.export_id) {
            return Ok(());
        }
        if work.len() >= 4 {
            return Err(AccessError::new("export_quota_exceeded", 409, false));
        }
        let owned = Arc::new(Work {
            principal,
            id: record.export_id.clone(),
            cancel: CancellationToken::new(),
        });
        work.insert(owned.id.clone(), owned.clone());
        let this = self.clone();
        tokio::spawn(async move {
            let result = std::panic::AssertUnwindSafe(this.run(&owned, &record.input))
                .catch_unwind()
                .await;
            let blocked = match result {
                Ok(Ok(blocked)) => blocked,
                _ => {
                    this.blocked.store(true, Ordering::Release);
                    let _ = this
                        .finish(
                            &owned,
                            DocumentExportPhase::Interrupted,
                            true,
                            None,
                            "document_execution_uncertain",
                        )
                        .await;
                    true
                }
            };
            if blocked {
                this.blocked.store(true, Ordering::Release);
            } else if let Ok(mut work) = this.work.lock() {
                work.remove(&owned.id);
            }
            this.changed.notify_waiters();
        });
        Ok(())
    }
    pub(crate) fn cancel(&self, id: &str) {
        if let Ok(work) = self.work.lock() {
            if let Some(work) = work.get(id) {
                work.cancel.cancel();
            }
        }
    }
    pub fn request_stop(&self) {
        self.closed.store(true, Ordering::Release);
        if let Ok(work) = self.work.lock() {
            for work in work.values() {
                work.cancel.cancel();
            }
        }
    }
    pub fn block_execution(&self) {
        self.blocked.store(true, Ordering::Release);
    }
    pub async fn drain(&self, deadline: tokio::time::Instant) -> bool {
        loop {
            let notified = self.changed.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self
                .work
                .lock()
                .map(|work| work.is_empty())
                .unwrap_or(false)
            {
                return true;
            }
            if tokio::time::timeout_at(deadline, notified).await.is_err() {
                return false;
            }
        }
    }
    pub async fn wait_idle(&self, duration: Duration) -> bool {
        self.drain(tokio::time::Instant::now() + duration).await
    }
    async fn run(&self, work: &Work, input: &DocumentEngineInput) -> AccessResult<bool> {
        loop {
            if work.cancel.is_cancelled() || self.identity.check(&work.principal).await.is_err() {
                let blocked = self.engine.cancel_pending(input).await.is_err();
                return self
                    .finish(
                        work,
                        DocumentExportPhase::Cancelled,
                        blocked,
                        None,
                        "export_cancelled",
                    )
                    .await;
            }
            let permit = tokio::select! {permit=self.workers.clone().acquire_owned()=>permit.map_err(|_|AccessError::unavailable())?,_=work.cancel.cancelled()=>continue};
            if self.blocked.load(Ordering::Acquire) {
                drop(permit);
                return self
                    .finish(
                        work,
                        DocumentExportPhase::Interrupted,
                        true,
                        None,
                        "document_execution_uncertain",
                    )
                    .await;
            }
            if work.cancel.is_cancelled() {
                drop(permit);
                continue;
            }
            let result = self
                .engine
                .execute(input.clone(), work.cancel.clone())
                .await;
            match result {
                Ok(DocumentEngineOutcome::AwaitingApproval(approval)) => {
                    drop(permit);
                    let saved =
                        update_record(self.store.as_ref(), &work.principal.owner, &work.id, |r| {
                            let mut u = change(r, DocumentExportPhase::AwaitingApproval, false);
                            u.approval = Some(approval.clone());
                            u
                        })
                        .await;
                    if saved.is_err() {
                        let blocked = self.engine.cancel_pending(input).await.is_err();
                        return self
                            .finish(
                                work,
                                DocumentExportPhase::Failed,
                                blocked,
                                None,
                                "document_approval_invalid",
                            )
                            .await;
                    }
                    tokio::select! {_=tokio::time::sleep(Duration::from_millis(200))=>{},_=work.cancel.cancelled()=>{}}
                }
                Ok(DocumentEngineOutcome::Completed(bundle)) => {
                    bundle.validate(input)?;
                    if work.cancel.is_cancelled()
                        || self.identity.check(&work.principal).await.is_err()
                    {
                        return self
                            .finish(
                                work,
                                DocumentExportPhase::Cancelled,
                                false,
                                Some((
                                    DocumentStageStatus::Succeeded,
                                    DocumentStageStatus::Succeeded,
                                )),
                                "export_cancelled",
                            )
                            .await;
                    }
                    let record = self
                        .store
                        .get(&work.principal.owner, &work.id)
                        .await?
                        .ok_or_else(AccessError::not_found)?;
                    if record.phase.terminal() {
                        return Ok(record.execution_blocked);
                    }
                    if matches!(
                        record.phase,
                        DocumentExportPhase::Queued | DocumentExportPhase::AwaitingApproval
                    ) {
                        update_record(self.store.as_ref(), &work.principal.owner, &work.id, |r| {
                            change(r, DocumentExportPhase::Exporting, true)
                        })
                        .await?;
                    }
                    let record =
                        update_record(self.store.as_ref(), &work.principal.owner, &work.id, |r| {
                            change(r, DocumentExportPhase::Rendering, true)
                        })
                        .await?;
                    if record.cancel_requested
                        || work.cancel.is_cancelled()
                        || self.identity.check(&work.principal).await.is_err()
                    {
                        return self
                            .finish(
                                work,
                                DocumentExportPhase::Cancelled,
                                false,
                                Some((
                                    DocumentStageStatus::Succeeded,
                                    DocumentStageStatus::Succeeded,
                                )),
                                "export_cancelled",
                            )
                            .await;
                    }
                    match self
                        .store
                        .commit_ready(
                            &work.principal.owner,
                            &work.id,
                            record.record_revision,
                            &bundle,
                        )
                        .await
                    {
                        Ok(_) => {
                            drop(permit);
                            return Ok(false);
                        }
                        Err(_) => {
                            return self
                                .finish(
                                    work,
                                    if work.cancel.is_cancelled() {
                                        DocumentExportPhase::Cancelled
                                    } else {
                                        DocumentExportPhase::Failed
                                    },
                                    false,
                                    None,
                                    "document_storage_failed",
                                )
                                .await
                        }
                    }
                }
                Ok(DocumentEngineOutcome::Stopped {
                    phase,
                    execution_blocked,
                    export_status,
                    render_status,
                    error_code,
                }) => {
                    if execution_blocked {
                        self.blocked.store(true, Ordering::Release);
                        permit.forget();
                    }
                    let phase = if execution_blocked {
                        DocumentExportPhase::Interrupted
                    } else if work.cancel.is_cancelled() {
                        DocumentExportPhase::Cancelled
                    } else {
                        phase
                    };
                    return self
                        .finish(
                            work,
                            phase,
                            execution_blocked,
                            Some((export_status, render_status)),
                            &error_code,
                        )
                        .await;
                }
                Err(error) => {
                    let blocked = self.engine.cancel_pending(input).await.is_err();
                    return self
                        .finish(
                            work,
                            if blocked {
                                DocumentExportPhase::Interrupted
                            } else {
                                DocumentExportPhase::Failed
                            },
                            blocked,
                            None,
                            if error.code == "setup_needed" {
                                "setup_needed"
                            } else {
                                "document_execution_failed"
                            },
                        )
                        .await;
                }
            }
        }
    }
    async fn finish(
        &self,
        work: &Work,
        phase: DocumentExportPhase,
        blocked: bool,
        stages: Option<(DocumentStageStatus, DocumentStageStatus)>,
        code: &str,
    ) -> AccessResult<bool> {
        if blocked {
            self.blocked.store(true, Ordering::Release);
        }
        let result = update_record(self.store.as_ref(), &work.principal.owner, &work.id, |r| {
            let phase = if blocked {
                DocumentExportPhase::Interrupted
            } else if r.cancel_requested {
                DocumentExportPhase::Cancelled
            } else {
                phase
            };
            let mut u = change(r, phase, blocked);
            u.cancel_requested |= phase == DocumentExportPhase::Cancelled;
            u.stage_result = stages;
            u.error_code = Some(code.into());
            u
        })
        .await?;
        Ok(result.execution_blocked)
    }
}
pub(crate) fn change(
    r: &DocumentExportRecord,
    phase: DocumentExportPhase,
    blocked: bool,
) -> DocumentExportUpdate {
    DocumentExportUpdate {
        stage_result: None,
        phase,
        execution_epoch: r.execution_epoch,
        cancel_requested: r.cancel_requested,
        execution_blocked: blocked,
        approval: None,
        error_code: None,
    }
}
pub(crate) async fn update_record(
    store: &dyn DocumentExportStorePort,
    owner: &OwnerKey,
    id: &str,
    make: impl Fn(&DocumentExportRecord) -> DocumentExportUpdate,
) -> AccessResult<DocumentExportRecord> {
    for _ in 0..8 {
        let r = store
            .get(owner, id)
            .await?
            .ok_or_else(AccessError::not_found)?;
        if r.phase.terminal() {
            return Ok(r);
        }
        match store
            .transition(owner, id, r.record_revision, &make(&r))
            .await
        {
            Ok(r) => return Ok(r),
            Err(e) if e.status == 409 => continue,
            Err(e) => return Err(e),
        }
    }
    Err(AccessError::conflict())
}
