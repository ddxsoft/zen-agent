use anyhow::{ensure, Result};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};
use tokio::{net::TcpListener, sync::oneshot};
use zen_agent_proto::control::{
    diagnostics_control_client::DiagnosticsControlClient, GetReadinessRequest,
};

async fn exercise(enabled: bool, live: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled,
        artifact_dir: if live {
            PathBuf::from(std::env::var("ZEN_V0223_MODEL_DIR")?)
        } else {
            dir.path().join("missing-model")
        },
        identity_manifest: std::env::current_dir()?
            .join("../../packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 3,
    };
    // Cargo integration targets run from the package directory.
    config.semantic_memory.identity_manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging/embeddings/v0.22.3/model-lock.json");
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let endpoint = format!("http://{}", listener.local_addr()?);
    let (stop_tx, stop_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_config_shutdown(listener, config, async move {
            let _ = stop_rx.await;
        })
        .await
    });
    let result = async {
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            ensure!(
                Instant::now() < deadline,
                "semantic product readiness timed out"
            );
            if let Ok(mut client) = DiagnosticsControlClient::connect(endpoint.clone()).await {
                if let Ok(reply) = client
                    .get_readiness(GetReadinessRequest {
                        session_id: None,
                        prompt_text: String::new(),
                        skill_names: vec![],
                        shell_command: String::new(),
                        path: String::new(),
                    })
                    .await
                {
                    let snapshot = reply.into_inner().snapshot.unwrap();
                    let check = snapshot
                        .checks
                        .iter()
                        .find(|c| c.check_id == "memory.semantic")
                        .expect("semantic readiness");
                    let evidence: serde_json::Value = serde_json::from_str(&check.evidence_json)?;
                    if live && evidence["state"] != "ready" {
                        tokio::time::sleep(Duration::from_millis(50)).await;
                        continue;
                    }
                    assert_eq!(
                        evidence["state"],
                        if !enabled {
                            "disabled"
                        } else if live {
                            "ready"
                        } else {
                            "setup_needed"
                        }
                    );
                    assert!(!check
                        .evidence_json
                        .contains(&dir.path().display().to_string()));
                    assert_eq!(snapshot.side_effects, "none");
                    if live {
                        assert_eq!(evidence["desired_nonce"], 3);
                        assert_eq!(evidence["quality_and_triage_gates"], "retained");
                    }
                    break;
                }
            }
            if server.is_finished() {
                anyhow::bail!("service stopped during startup");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    let _ = stop_tx.send(());
    tokio::time::timeout(Duration::from_secs(10), server).await???;
    result?;
    if enabled && !live {
        assert!(!dir.path().join("missing-model").exists());
    }
    Ok(())
}
#[tokio::test]
async fn semantic_product_legacy_profile_starts_disabled() -> Result<()> {
    exercise(false, false).await
}
#[tokio::test]
async fn semantic_product_missing_model_stays_available_without_download() -> Result<()> {
    exercise(true, false).await
}
#[cfg(feature = "local-embeddings")]
#[tokio::test]
async fn semantic_product_live_builds_and_stops_real_native_worker() -> Result<()> {
    exercise(true, true).await
}

#[test]
fn semantic_product_admissions_require_matching_identity_and_explicit_operator() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let calibration = zen_agent_app::frozen_semantic_calibration()?;
    assert!(
        zen_agent_service::memory_retrieval::read_admissions(dir.path(), &calibration)?.is_empty()
    );
    let mut value = serde_json::json!({"identity_digest":calibration.identity_digest,"calibration_digest":calibration.digest()?,"workspaces":[{"workspace_id":"default","readiness_snapshot_ref":"review-1","enabled_at_unix_secs":0,"enabled_by":"test operator","rollback_contact":"test owner","note":null}]});
    let path = dir.path().join("semantic-memory-admissions.json");
    std::fs::write(&path, serde_json::to_vec(&value)?)?;
    assert_eq!(
        zen_agent_service::memory_retrieval::read_admissions(dir.path(), &calibration)?.len(),
        1
    );
    value["identity_digest"] = serde_json::json!("a".repeat(64));
    std::fs::write(path, serde_json::to_vec(&value)?)?;
    assert!(
        zen_agent_service::memory_retrieval::read_admissions(dir.path(), &calibration).is_err()
    );
    Ok(())
}

#[cfg(feature = "local-embeddings")]
#[tokio::test]
async fn semantic_product_real_recall_retains_gates_and_shares_auto_on_demand_index() -> Result<()>
{
    use tokio_util::sync::CancellationToken;
    use zen_agent_domain::*;
    use zen_agent_ports::{MemoryDepositionStorePort, MemoryStorePort};
    let dir = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(dir.path())?;
    let mut config = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    config.semantic_memory = zen_agent_core::SemanticMemoryConfig {
        enabled: true,
        artifact_dir: PathBuf::from(std::env::var("ZEN_V0223_MODEL_DIR")?),
        identity_manifest: PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../packaging/embeddings/v0.22.3/model-lock.json"),
        rebuild_nonce: 7,
    };
    let url = format!("sqlite://{}", dir.path().join("recall.sqlite").display());
    let store = zen_agent_adapters::SqliteRuntimeStateStore::connect(&url).await?;
    let mut prepared = zen_agent_service::memory_retrieval::prepare(config, store.clone()).await;
    ensure!(prepared.deps.is_some(), "actual local model must load");
    let app = prepared
        .apply(
            zen_agent_app::RuntimeBuilder::sqlite_defaults()
                .with_sqlite_runtime_state_store(store.clone())
                .with_workspace_root(dir.path().to_owned()),
        )
        .build()
        .await?;
    let started = app.session().start_session().await?;
    let workspace = started.workspace_id.clone();
    let prompt = "用户偏好简短回答，先给结论，再补必要解释。";
    let now = time::OffsetDateTime::now_utc();
    let stamp = now.format(&time::format_description::well_known::Rfc3339)?;
    let raw = sqlx::SqlitePool::connect(&url).await?;
    for n in 0..50 {
        let record = MemoryRecord::new_workspace(
            workspace.clone(),
            "test fixture".into(),
            if n == 0 {
                prompt.into()
            } else {
                format!("仓库货物编号 {n}，货架位置为 B 区。")
            },
            now,
        );
        if n == 0 {
            let mut candidate = MemoryDepositionCandidate::new(
                workspace.clone(),
                MemoryScope::Workspace,
                MemoryDepositionKind::Preference,
                MemoryDepositionSource::RuntimeEventRange,
                String::new(),
                "test fixture".into(),
                record.content.clone(),
                "high".into(),
                now,
            )?;
            candidate.state = MemoryDepositionState::Accepted;
            candidate.accepted_memory_id = Some(record.memory_id.clone());
            store
                .admit_memory_deposition(MemoryDepositionAdmission {
                    candidate,
                    accepted_memory: Some(record.clone()),
                })
                .await?;
        } else {
            store.create_memory(record.clone()).await?;
        }
        if n < 5 {
            let mut importance = MemoryImportanceRecord::new_proposal(
                workspace.clone(),
                record.memory_id,
                MemoryImportanceTag::High,
                MemoryImportanceSignal::StableWorkspaceDecision,
                MemoryImportanceSource::OperatorOverride,
                now,
            )?;
            importance.review_state = MemoryImportanceReviewState::Committed;
            store.persist_memory_importance_record(importance).await?;
        }
    }
    // Synthetic quality history and operator evidence exist only in this temporary test profile.
    let quality_session = uuid::Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO sessions(session_id,workspace_id,lifecycle_state,created_at,updated_at) VALUES(?1,?2,'active',?3,?3)")
        .bind(&quality_session).bind(&workspace).bind(&stamp).execute(&raw).await?;
    let payload = serde_json::json!({"tool_name":"memory.recall_on_demand","output_json":serde_json::json!({"state":"ok","adapter_path":"keyword_fallback","selected_count":0,"zero_match_bucket":"below_min_score"}).to_string()}).to_string();
    for n in 1..=100 {
        sqlx::query("INSERT INTO runtime_events(event_id,session_id,sequence_no,event_kind,payload_json,recorded_at) VALUES(?1,?2,?3,'ToolCallCompleted',?4,?5)")
            .bind(uuid::Uuid::new_v4().to_string()).bind(&quality_session).bind(1000+n).bind(&payload).bind(&stamp).execute(&raw).await?;
    }
    assert_eq!(
        app.memory()
            .inspect_memory_quality(&workspace)
            .await?
            .vector_candidate_readiness,
        VectorCandidateReadiness::CandidateReady
    );
    for part in [
        SemanticPartition::parse("USER")?,
        SemanticPartition::workspace(&workspace)?,
    ] {
        prepared
            .deps
            .as_ref()
            .unwrap()
            .ensure_partition(&part, CancellationToken::new())
            .await?;
    }
    app.session()
        .submit_prompt(started.session_id.clone(), prompt.into())
        .await?;
    let blocked = semantic_test_context_signal(&raw, &started.session_id).await?;
    assert_eq!(
        blocked.memory_recall_vector_degraded_reason.as_deref(),
        Some("triage_missing")
    );
    prepared.deps.as_mut().unwrap().admissions.push(
        zen_agent_app::HybridRecallTriageEvidenceInput {
            workspace_id: workspace.clone(),
            readiness_snapshot_ref: Some("temporary-test-review".into()),
            enabled_at_unix_secs: now.unix_timestamp(),
            enabled_by: "test fixture".into(),
            rollback_contact: "test fixture".into(),
            note: None,
        },
    );
    let admitted = prepared
        .apply(
            zen_agent_app::RuntimeBuilder::sqlite_defaults()
                .with_sqlite_runtime_state_store(store.clone())
                .with_workspace_root(dir.path().to_owned()),
        )
        .build()
        .await?;
    let supervisor = prepared.start().unwrap();
    let result = async {
        admitted
            .session()
            .submit_prompt(started.session_id.clone(), prompt.into())
            .await?;
        let auto = semantic_test_context_signal(&raw, &started.session_id).await?;
        assert!(auto.memory_recall_vector_candidate_count.unwrap_or(0) > 0);
        assert!(auto.memory_recall_vector_degraded_reason.is_none());
        let on_demand = admitted
            .memory()
            .recall_memory_on_demand(zen_agent_app::MemoryOnDemandRecallInput {
                workspace_id: workspace,
                session_id: Some(started.session_id),
                query_text: prompt.into(),
                scopes: vec!["WORKSPACE".into()],
                limit: 5,
                min_score: Some(1),
                external_scope: None,
                char_budget: 8192,
            })
            .await?;
        assert!(on_demand.degraded_reason.is_none());
        assert!(
            on_demand
                .top_result_breakdown
                .as_deref()
                .is_some_and(|s| s.contains("vector")),
            "{on_demand:?}"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    supervisor.shutdown().await?;
    result
}

#[cfg(feature = "local-embeddings")]
async fn semantic_test_context_signal(
    pool: &sqlx::SqlitePool,
    session: &str,
) -> Result<zen_agent_domain::ContextSignalEmittedPayload> {
    let payload: String = sqlx::query_scalar("SELECT payload_json FROM runtime_events WHERE session_id=?1 AND event_kind='ContextSignalEmitted' ORDER BY sequence_no DESC LIMIT 1")
        .bind(session).fetch_one(pool).await?;
    Ok(serde_json::from_str(&payload)?)
}
