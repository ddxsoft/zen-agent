use super::{SemanticIndexBuilder, SemanticMemoryIndex};
use anyhow::{ensure, Result};
use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio_util::sync::CancellationToken;
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Default)]
pub struct SemanticDemand {
    state: Mutex<(BTreeSet<String>, BTreeSet<String>)>,
    notify: tokio::sync::Notify,
}
impl SemanticDemand {
    pub fn request(&self, part: &SemanticPartition) -> bool {
        if part.validate().is_err() {
            return false;
        }
        let mut state = self.state.lock().unwrap();
        if state.0.len() >= 256 && !state.0.contains(&part.key) {
            return false;
        }
        state.0.insert(part.key.clone());
        state.1.insert(part.key.clone());
        self.notify.notify_one();
        true
    }
    fn take(&self) -> Option<SemanticPartition> {
        self.state
            .lock()
            .unwrap()
            .1
            .pop_first()
            .map(|key| SemanticPartition { key })
    }
    fn poll_known(&self) {
        let mut state = self.state.lock().unwrap();
        state.1 = state.0.clone();
    }
}
#[derive(Clone)]
pub struct RuntimeSemanticMemoryDeps {
    pub index: Arc<dyn MemoryVectorIndexPort>,
    pub builder: Arc<SemanticIndexBuilder>,
    concrete: Arc<SemanticMemoryIndex>,
    store: Arc<dyn SemanticMemoryStorePort>,
    desired_nonce: u64,
    query_remote: Option<bool>,
    provider_boundary_ref: Option<String>,
    pub admissions: Vec<crate::HybridRecallTriageEvidenceInput>,
}
impl RuntimeSemanticMemoryDeps {
    pub(crate) fn enable_team_budget(&self, ledger: Arc<dyn BudgetLedgerPort>) {
        self.concrete.enable_team_budget(ledger);
    }
    pub fn new(
        index: Arc<SemanticMemoryIndex>,
        store: Arc<dyn SemanticMemoryStorePort>,
        desired_nonce: u64,
    ) -> Self {
        index.set_desired_nonce(desired_nonce);
        Self {
            builder: index.builder(),
            index: index.clone(),
            concrete: index,
            store,
            desired_nonce,
            query_remote: None,
            provider_boundary_ref: None,
            admissions: vec![],
        }
    }
    /// Trusted backend configuration; installation alone cannot assert local transport.
    pub fn with_query_boundary(
        mut self,
        remote: bool,
        provider_boundary_ref: Option<String>,
    ) -> Self {
        self.query_remote = Some(remote);
        self.provider_boundary_ref = provider_boundary_ref;
        self
    }
    pub fn query_context(&self, policy: ContextBudgetPolicy) -> MemoryVectorQueryContext {
        MemoryVectorQueryContext {
            policy,
            remote: self.query_remote.unwrap_or(true),
            provider_boundary_ref: self.provider_boundary_ref.clone(),
        }
    }
    pub(crate) fn query_available(&self) -> bool {
        self.concrete.is_available()
    }
    pub fn request_scope(&self, scope: &MemoryVectorIndexScope) -> Result<bool> {
        let parts = scope.partitions()?;
        let mut accepted = !parts.is_empty();
        for part in parts {
            accepted &= self.concrete.demand().request(&part);
        }
        Ok(accepted)
    }
    pub async fn ensure_partition(
        &self,
        part: &SemanticPartition,
        cancel: CancellationToken,
    ) -> Result<()> {
        if self.store.active(part).await?.is_some_and(|a| {
            a.complete
                && a.build.desired_nonce == self.desired_nonce
                && a.build.identity.fingerprint() == self.concrete.calibration().identity_digest
        }) {
            return Ok(());
        }
        ensure!(
            self.builder
                .rebuild(part, self.desired_nonce, cancel)
                .await?
                == SemanticPublish::Activated,
            "semantic.index_stale"
        );
        Ok(())
    }
    pub async fn run(&self, cancel: CancellationToken) -> Result<()> {
        while self.store.recover_staging().await? == 500 {
            ensure!(!cancel.is_cancelled(), "semantic.cancelled");
        }
        let demand = self.concrete.demand();
        let mut tick = tokio::time::interval(Duration::from_secs(60));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            if cancel.is_cancelled() {
                break;
            }
            for _ in 0..256 {
                let Some(part) = demand.take() else {
                    break;
                };
                if cancel.is_cancelled() {
                    break;
                }
                if let Err(error) = self.ensure_partition(&part, cancel.child_token()).await {
                    if !cancel.is_cancelled() {
                        tracing::warn!(reason_code="semantic.workspace_rebuild_degraded",reason=%safe_reason(&error.to_string()));
                    }
                }
                let _ = self.store.cleanup_inactive().await;
            }
            tokio::select! {_=cancel.cancelled()=>break,_=demand.notify.notified()=>{},_=tick.tick()=>demand.poll_known()}
        }
        Ok(())
    }
    pub async fn snapshot(&self, scope: &MemoryVectorIndexScope) -> Result<serde_json::Value> {
        let expected = &self.concrete.calibration().identity_digest;
        let mut partitions = Vec::new();
        let mut state = "ready";
        let parts = scope.partitions()?;
        if parts.is_empty() {
            return Ok(
                serde_json::json!({"state":"unavailable","reason_code":"semantic.index_scope_unsupported","partitions":[],"side_effects":"none"}),
            );
        }
        for part in parts {
            let active = self.store.active(&part).await?;
            let progress = self.builder.status(&part);
            let phase = if !self.concrete.is_available() {
                "unhealthy"
            } else if progress.as_ref().is_some_and(|s| s.phase == "building") {
                "building"
            } else if progress.as_ref().is_some_and(|s| s.phase == "unhealthy") {
                "unhealthy"
            } else if let Some(active) = &active {
                if active.complete
                    && active.build.identity.fingerprint() == *expected
                    && active.build.desired_nonce == self.desired_nonce
                {
                    "ready"
                } else {
                    "stale"
                }
            } else {
                "building"
            };
            let severity = |value: &str| match value {
                "unhealthy" => 3,
                "stale" => 2,
                "building" => 1,
                _ => 0,
            };
            if severity(phase) > severity(state) {
                state = phase;
            }
            let reason_code = if !self.concrete.is_available() {
                Some("semantic.unhealthy".into())
            } else {
                progress.and_then(|s| s.reason_code)
            };
            partitions.push(serde_json::json!({"partition":part.key,"state":phase,"current_identity":active.as_ref().map(|a|a.build.identity.fingerprint()),"source_watermark":active.as_ref().map(|a|a.source_watermark),"complete":active.as_ref().is_some_and(|a|a.complete),"vector_count":active.as_ref().map_or(0,|a|a.vector_count),"privacy_excluded_count":active.as_ref().map_or(0,|a|a.privacy_excluded_count),"reason_code":reason_code}));
        }
        Ok(
            serde_json::json!({"state":state,"expected_identity":expected,"desired_nonce":self.desired_nonce,"partitions":partitions,"quality_and_triage_gates":"retained","side_effects":"none"}),
        )
    }
}
fn safe_reason(reason: &str) -> &str {
    match reason {
        "semantic.rebuild_backoff"
        | "semantic.source_changed"
        | "semantic.index_capacity_exceeded"
        | "semantic.build_in_progress" => reason,
        _ => "semantic.build_failed",
    }
}
pub fn frozen_semantic_calibration() -> Result<SemanticCalibration> {
    let value: serde_json::Value = serde_json::from_str(include_str!(
        "../../../../../packaging/embeddings/v0.22.3/semantic-calibration.json"
    ))?;
    let calibration: SemanticCalibration = serde_json::from_value(value["calibration"].clone())?;
    ensure!(
        value["calibration_digest"].as_str() == Some(calibration.digest()?.as_str())
            && value["split"] == "dev",
        "semantic.calibration_invalid"
    );
    Ok(calibration)
}
