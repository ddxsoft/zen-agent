//! Shared production history lifecycle. Authority stays private to the active turn.
use crate::history::{
    access::HistoryAccessService, references::HistoryReferenceStore,
    service::HistoryEvidenceService,
};
use crate::session::cancellation::TurnExecutionContext;
use anyhow::{ensure, Result};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone)]
pub struct RuntimeHistoryDeps(Arc<HistoryRuntime>);
struct HistoryRuntime {
    store: Arc<dyn HistoryStorePort>,
    nonce: u64,
    enabled: AtomicBool,
    ready: AtomicBool,
    running: AtomicBool,
    stop: CancellationToken,
    references: HistoryReferenceStore,
}
fn cursor_query_mismatch() -> serde_json::Value {
    serde_json::json!({
        "state":"unavailable",
        "reason_code":"history.cursor_query_mismatch",
        "content_kind":"history_evidence",
        "retryable":true,
        "message":"The search cursor is bound to its original query, filters and limit. Retry with all those arguments unchanged, or start a new search without a cursor. This result contains no historical evidence and does not mean there are no matches."
    })
}
impl RuntimeHistoryDeps {
    pub fn new(
        store: Arc<dyn HistoryStorePort>,
        config: zen_agent_core::HistoryEvidenceConfig,
    ) -> Self {
        Self(Arc::new(HistoryRuntime {
            store,
            nonce: config.reindex_nonce,
            enabled: AtomicBool::new(config.enabled),
            ready: AtomicBool::new(false),
            running: AtomicBool::new(false),
            stop: CancellationToken::new(),
            references: Default::default(),
        }))
    }
    /// Hides tools, cancels requests and physically revokes all outstanding handles.
    pub fn disable(&self) {
        self.0.enabled.store(false, Ordering::Release);
        self.0.ready.store(false, Ordering::Release);
        self.0.stop.cancel();
        self.0.references.clear();
    }
    pub fn is_ready(&self) -> bool {
        self.0.enabled.load(Ordering::Acquire) && self.0.ready.load(Ordering::Acquire)
    }
    pub fn revoke_session(&self, session: &SessionId) {
        self.0.references.revoke_session(session);
    }
    /// Validate server-issued anchors against the current lease. A saved
    /// reference is never itself a grant and must not be resolved or reissued.
    pub(crate) async fn authorize_replay(
        &self,
        sessions: Arc<dyn SessionStorePort>,
        turn: &TurnExecutionContext,
        name: &str,
        output: &serde_json::Value,
    ) -> Result<()> {
        let denied = || anyhow::anyhow!("history.access_denied");
        if output["reason_code"] == "history.cursor_query_mismatch"
            && *output == cursor_query_mismatch()
        {
            return Ok(());
        }
        let (visible, blocked, limit) = match name {
            "native.history.search" => ("hits", "blocked_sources", 20),
            "native.history.read" => ("messages", "unavailable_sources", 21),
            _ => return Err(denied()),
        };
        ensure!(
            output["content_kind"] == "history_evidence",
            "history.access_denied"
        );
        let rows = output[visible].as_array().ok_or_else(denied)?;
        let rejected = output[blocked].as_array().ok_or_else(denied)?;
        ensure!(
            rows.len() + rejected.len() <= limit,
            "history.access_denied"
        );
        let mut anchors = Vec::with_capacity(rows.len() + rejected.len());
        for row in rows.iter().chain(rejected) {
            let anchor = &row["anchor"];
            anchors.push(HistoryAnchor {
                session_id: serde_json::from_value(anchor["session_id"].clone())?,
                event_id: serde_json::from_value(anchor["event_id"].clone())?,
                sequence_no: anchor["sequence_no"].as_i64().ok_or_else(denied)?,
                source_digest: anchor["source_digest"]
                    .as_str()
                    .ok_or_else(denied)?
                    .to_owned(),
            });
        }
        tokio::time::timeout(std::time::Duration::from_secs(2), async {
            ensure!(self.is_ready(), "history.index_building");
            let grant = turn.history_grant().ok_or_else(denied)?;
            grant.ensure_context(turn)?;
            let access = HistoryAccessService::new(sessions);
            let scope = access.resolve(grant).await?;
            if name == "native.history.read" {
                self.0.store.verify_read_anchors(&scope, &anchors).await?;
            } else {
                self.0.store.verify_anchors(&scope, &anchors).await?;
            }
            ensure!(
                self.is_ready() && scope == access.resolve(grant).await?,
                "history.authorization_changed"
            );
            grant.ensure_active()
        })
        .await?
    }
    /// One supervisor owns this future; shutdown must cancel it and await its end.
    pub async fn run(&self, cancel: CancellationToken) -> Result<()> {
        ensure!(
            self.0
                .running
                .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                .is_ok(),
            "history.projector_already_running"
        );
        struct Running<'a>(&'a RuntimeHistoryDeps);
        impl Drop for Running<'_> {
            fn drop(&mut self) {
                self.0.disable();
                self.0 .0.running.store(false, Ordering::Release);
            }
        }
        let _running = Running(self);
        while self.0.enabled.load(Ordering::Acquire) {
            let step = async {
                self.0.store.request_reindex(self.0.nonce).await?;
                let progress = self.0.store.project_page(100).await?;
                self.0
                    .ready
                    .store(self.0.store.index_ready().await?, Ordering::Release);
                Ok::<_, anyhow::Error>(progress.has_more)
            };
            let result = tokio::select! {biased;
                _=cancel.cancelled()=>break,
                _=self.0.stop.cancelled()=>break,
                r=tokio::time::timeout(std::time::Duration::from_secs(2),step)=>r.unwrap_or_else(|_|Err(anyhow::anyhow!("history.projector_timeout"))),
            };
            let wait = match result {
                Ok(true) => std::time::Duration::from_millis(1),
                Ok(false) => std::time::Duration::from_millis(100),
                Err(_) => {
                    self.0.ready.store(false, Ordering::Release);
                    tracing::warn!(reason_code = "history.projector_unavailable");
                    std::time::Duration::from_secs(1)
                }
            };
            tokio::select! {biased; _=cancel.cancelled()=>break, _=self.0.stop.cancelled()=>break, _=tokio::time::sleep(wait)=>{}}
        }
        Ok(())
    }
    pub(crate) async fn availability(
        &self,
        sessions: Arc<dyn SessionStorePort>,
        turn: Option<&TurnExecutionContext>,
    ) -> ToolAvailability {
        if !self.0.enabled.load(Ordering::Acquire) {
            return ToolAvailability::Disabled;
        }
        let Some(turn) = turn else {
            return ToolAvailability::Unavailable;
        };
        let Some(grant) = turn.history_grant() else {
            return ToolAvailability::Unavailable;
        };
        if grant.ensure_context(turn).is_err() {
            return ToolAvailability::Unavailable;
        }
        let access = HistoryAccessService::new(sessions);
        if !matches!(
            tokio::time::timeout(std::time::Duration::from_secs(2), access.resolve(grant)).await,
            Ok(Ok(_))
        ) {
            return ToolAvailability::Unavailable;
        }
        if self.is_ready() {
            ToolAvailability::Available
        } else {
            ToolAvailability::SetupNeeded
        }
    }
    pub(crate) fn rollback(&self, context: &ToolExecutionContext, output: &str) {
        if let Ok(value) = serde_json::from_str::<serde_json::Value>(output) {
            let ids = value["hits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|h| h["reference"].as_str())
                .chain(value["next_cursor"].as_str())
                .collect::<Vec<_>>();
            self.0.references.revoke_issued(context, &ids);
        }
    }
    pub(crate) async fn execute(
        &self,
        sessions: Arc<dyn SessionStorePort>,
        guard: Arc<dyn PromptGuardPort>,
        request: ToolExecutionRequest,
        turn: Option<&TurnExecutionContext>,
    ) -> ToolExecutionResult {
        let work = async {
            ensure!(self.0.enabled.load(Ordering::Acquire), "history.disabled");
            let turn =
                turn.ok_or_else(|| anyhow::anyhow!("history.trusted_local_ingress_required"))?;
            let grant = turn
                .history_grant()
                .ok_or_else(|| anyhow::anyhow!("history.trusted_local_ingress_required"))?;
            grant.ensure_context(turn)?;
            let bound = grant.guard_context();
            ensure!(
                request.context.workspace_id == bound.workspace_id
                    && request.context.session_id == bound.session_id
                    && request.context.task_id == bound.task_id,
                "history.turn_mismatch"
            );
            ensure!(
                request
                    .context
                    .sandbox_profile
                    .allows(SandboxCapability::FilesystemRead),
                "history.access_denied"
            );
            ensure!(self.is_ready(), "history.index_building");
            grant.track_references(self.0.references.clone())?;
            let service = HistoryEvidenceService::new(sessions, self.0.store.clone(), guard)
                .with_references(self.0.references.clone());
            let mut value = match request.tool_name.as_str() {
                "native.history.search" => serde_json::to_value(
                    service
                        .search(
                            grant,
                            &serde_json::from_str::<HistorySearch>(&request.input_json)
                                .map_err(|_| anyhow::anyhow!("history.invalid_argument"))?,
                        )
                        .await?,
                )?,
                "native.history.read" => serde_json::to_value(
                    service
                        .read(
                            grant,
                            &serde_json::from_str::<HistoryRead>(&request.input_json)
                                .map_err(|_| anyhow::anyhow!("history.invalid_argument"))?,
                        )
                        .await?,
                )?,
                _ => anyhow::bail!("history.unknown_tool"),
            };
            value["content_kind"] = serde_json::json!("history_evidence");
            let output = value.to_string();
            let limit = if request.tool_name == "native.history.search" {
                HISTORY_SEARCH_BYTES
            } else {
                HISTORY_READ_BYTES
            };
            if output.len() > limit || self.0.stop.is_cancelled() || grant.ensure_active().is_err()
            {
                self.rollback(&request.context, &output);
                anyhow::bail!("history.result_revoked");
            }
            Ok::<_, anyhow::Error>(output)
        };
        // Dropping a pending request drops any uncommitted reference lease. No
        // spawned request work can outlive this deadline or the owning turn.
        let cancel = turn
            .map(TurnExecutionContext::cancellation_token)
            .unwrap_or_default();
        let outcome = tokio::select! {biased;
            _=cancel.cancelled()=>Err(anyhow::anyhow!("history.cancelled")),
            _=self.0.stop.cancelled()=>Err(anyhow::anyhow!("history.disabled")),
            r=tokio::time::timeout(std::time::Duration::from_secs(2),work)=>r.unwrap_or_else(|_|Err(anyhow::anyhow!("history.timeout"))),
        };
        match outcome {
            Ok(output) => ToolExecutionResult::succeeded(output),
            // A valid, same-owner Search handle with different query arguments
            // is a correctable model request, not a broken execution. Keep the
            // binding intact and return no evidence from the rejected page.
            Err(error) if error.to_string() == "history.cursor_query_mismatch" => {
                ToolExecutionResult::succeeded(cursor_query_mismatch().to_string())
            }
            Err(error) => {
                let code = error.to_string();
                let code = if (code.starts_with("history.") || code.starts_with("retrieval."))
                    && code.len() <= 96
                    && code
                        .bytes()
                        .all(|c| c.is_ascii_lowercase() || c == b'.' || c == b'_')
                {
                    code.as_str()
                } else {
                    "history.backend_unavailable"
                };
                ToolExecutionResult::failed_with_evidence(code,serde_json::json!({"state":"failed","reason_code":code,"content_kind":"history_evidence"}).to_string())
            }
        }
    }
}
