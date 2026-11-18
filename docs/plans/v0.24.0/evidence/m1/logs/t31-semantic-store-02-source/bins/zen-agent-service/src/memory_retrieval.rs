//! Local semantic backend preparation. Never downloads artifacts or writes admissions.
use crate::config::ResolvedServiceConfig;
use anyhow::{ensure, Result};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::{RuntimeBuilder, RuntimeSemanticMemoryDeps};
use zen_agent_ports::EmbeddingPort;

pub struct PreparedSemanticMemory {
    pub deps: Option<RuntimeSemanticMemoryDeps>,
    pub setup_needed: bool,
    embedding: Option<Arc<dyn EmbeddingPort>>,
}
impl PreparedSemanticMemory {
    pub fn apply(&self, builder: RuntimeBuilder) -> RuntimeBuilder {
        if let Some(deps) = &self.deps {
            builder.with_semantic_memory_deps(deps.clone())
        } else if self.setup_needed {
            builder.with_semantic_memory_setup_needed()
        } else {
            builder
        }
    }
    pub fn start(&self) -> Option<Arc<SemanticMemorySupervisor>> {
        let deps = self.deps.clone()?;
        let embedding = self.embedding.clone()?;
        let cancel = CancellationToken::new();
        let task_cancel = cancel.clone();
        let task = tokio::spawn(async move { deps.run(task_cancel).await });
        Some(Arc::new(SemanticMemorySupervisor {
            cancel,
            task: Mutex::new(Some(task)),
            embedding,
        }))
    }
}
pub async fn prepare(
    config: ResolvedServiceConfig,
    store: SqliteRuntimeStateStore,
) -> PreparedSemanticMemory {
    if !config.semantic_memory.enabled {
        return PreparedSemanticMemory {
            deps: None,
            setup_needed: false,
            embedding: None,
        };
    }
    match load(config, store).await {
        Ok((deps, embedding)) => PreparedSemanticMemory {
            deps: Some(deps),
            setup_needed: false,
            embedding: Some(embedding),
        },
        Err(_) => {
            tracing::warn!(reason_code = "semantic.setup_needed");
            PreparedSemanticMemory {
                deps: None,
                setup_needed: true,
                embedding: None,
            }
        }
    }
}
#[cfg(feature = "local-embeddings")]
async fn load(
    config: ResolvedServiceConfig,
    store: SqliteRuntimeStateStore,
) -> Result<(RuntimeSemanticMemoryDeps, Arc<dyn EmbeddingPort>)> {
    use zen_agent_app::{frozen_semantic_calibration, SemanticMemoryIndex, SemanticRecallPolicy};
    let settings = &config.semantic_memory;
    settings.validate()?;
    let resolve = |path: &Path| {
        if path.is_absolute() {
            path.to_owned()
        } else {
            config.profile_dir.join(path)
        }
    };
    let (root, manifest) = (
        resolve(&settings.artifact_dir),
        resolve(&settings.identity_manifest),
    );
    let embedding: Arc<dyn EmbeddingPort> = Arc::new(
        tokio::task::spawn_blocking(move || {
            zen_agent_adapters::LocalOnnxEmbedding::load(&root, &manifest)
        })
        .await??,
    );
    let calibration = frozen_semantic_calibration()?;
    ensure!(
        calibration.identity_digest == embedding.identity().fingerprint(),
        "semantic.calibration_identity_mismatch"
    );
    let admissions = read_admissions(&config.profile_dir, &calibration)?;
    let store = Arc::new(store);
    let index = Arc::new(SemanticMemoryIndex::new(
        store.clone(),
        store.clone(),
        embedding.clone(),
        SemanticRecallPolicy {
            enabled: true,
            calibration,
        },
    )?);
    let mut deps = RuntimeSemanticMemoryDeps::new(index, store, settings.rebuild_nonce);
    deps.admissions = admissions;
    Ok((deps, embedding))
}
#[cfg(not(feature = "local-embeddings"))]
async fn load(
    _config: ResolvedServiceConfig,
    _store: SqliteRuntimeStateStore,
) -> Result<(RuntimeSemanticMemoryDeps, Arc<dyn EmbeddingPort>)> {
    anyhow::bail!("semantic.adapter_not_compiled")
}

/// Optional, operator-authored evidence for the existing triage gate. The four
/// semantic configuration fields remain unchanged; enabling a model is not a review.
pub fn read_admissions(
    profile: &Path,
    calibration: &zen_agent_domain::SemanticCalibration,
) -> Result<Vec<zen_agent_app::HybridRecallTriageEvidenceInput>> {
    let path = profile.join("semantic-memory-admissions.json");
    if !path.exists() {
        return Ok(vec![]);
    }
    let meta = std::fs::symlink_metadata(&path)?;
    ensure!(
        meta.is_file() && !meta.file_type().is_symlink() && meta.len() <= 65536,
        "semantic.admission_invalid"
    );
    let value: serde_json::Value = serde_json::from_slice(&std::fs::read(path)?)?;
    ensure!(
        value.as_object().is_some_and(|o| o.keys().all(|k| [
            "identity_digest",
            "calibration_digest",
            "workspaces"
        ]
        .contains(&k.as_str())))
            && value["identity_digest"].as_str() == Some(calibration.identity_digest.as_str())
            && value["calibration_digest"].as_str() == Some(calibration.digest()?.as_str()),
        "semantic.admission_identity_mismatch"
    );
    let records = value["workspaces"]
        .as_array()
        .ok_or_else(|| anyhow::anyhow!("semantic.admission_invalid"))?;
    ensure!(records.len() <= 256, "semantic.admission_invalid");
    let mut seen = std::collections::BTreeSet::new();
    let mut out = Vec::new();
    for record in records {
        ensure!(
            record.as_object().is_some_and(|o| o.keys().all(|k| [
                "workspace_id",
                "readiness_snapshot_ref",
                "enabled_at_unix_secs",
                "enabled_by",
                "rollback_contact",
                "note"
            ]
            .contains(&k.as_str()))),
            "semantic.admission_invalid"
        );
        let entry: zen_agent_app::HybridRecallTriageEvidenceInput =
            serde_json::from_value(record.clone())?;
        zen_agent_domain::SemanticPartition::workspace(&entry.workspace_id)?;
        ensure!(
            seen.insert(entry.workspace_id.clone())
                && !entry.enabled_by.trim().is_empty()
                && entry.enabled_by.len() <= 256
                && !entry.rollback_contact.trim().is_empty()
                && entry.rollback_contact.len() <= 256
                && entry.note.as_ref().is_none_or(|n| n.chars().count() <= 256)
                && entry
                    .readiness_snapshot_ref
                    .as_ref()
                    .is_none_or(|s| s.len() <= 1024),
            "semantic.admission_invalid"
        );
        out.push(entry);
    }
    Ok(out)
}
pub struct SemanticMemorySupervisor {
    cancel: CancellationToken,
    task: Mutex<Option<tokio::task::JoinHandle<Result<()>>>>,
    embedding: Arc<dyn EmbeddingPort>,
}
impl SemanticMemorySupervisor {
    pub fn stop(&self) {
        self.cancel.cancel();
    }
    pub async fn shutdown(&self) -> Result<()> {
        self.stop();
        let deadline = Instant::now() + Duration::from_secs(5);
        let task = self.task.lock().unwrap().take();
        let join = async {
            if let Some(mut task) = task {
                match tokio::time::timeout_at(tokio::time::Instant::from_std(deadline), &mut task)
                    .await
                {
                    Ok(result) => result??,
                    Err(_) => {
                        task.abort();
                        let _ = task.await;
                        anyhow::bail!("semantic.shutdown_timeout");
                    }
                }
            }
            Ok::<_, anyhow::Error>(())
        };
        let (native, background) = tokio::join!(self.embedding.shutdown(deadline), join);
        native?;
        background
    }
}
impl Drop for SemanticMemorySupervisor {
    fn drop(&mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.lock().unwrap().take() {
            task.abort();
        }
    }
}
