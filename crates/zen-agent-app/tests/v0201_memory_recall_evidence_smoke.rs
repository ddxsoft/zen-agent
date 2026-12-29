use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    RecallRolloutMode, RecallRolloutPolicy,
};
use zen_agent_ports::ChatModelPort;

#[derive(Clone)]
struct Answer;

async fn runtime_pool(url: &str) -> Result<sqlx::SqlitePool> {
    let path = std::path::Path::new(url.strip_prefix("sqlite://").expect("SQLite fixture"));
    let layout = zen_agent_adapters::migrate_approval_authority_v0200(path).await?;
    let options = sqlx::sqlite::SqliteConnectOptions::new().filename(layout.database_path);
    Ok(sqlx::sqlite::SqlitePoolOptions::new().connect_with(options).await?)
}

#[async_trait]
impl ChatModelPort for Answer {
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        Ok(ChatCompletionResult {
            outcome: ChatCompletionOutcome::FinalAssistantMessage {
                assistant_message: ModelMessage::assistant("done"),
            },
        })
    }
}

#[tokio::test]
async fn user_only_store_is_not_reported_empty() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url("sqlite::memory:")
        .with_workspace_root(dir.path().to_path_buf())
        .build_with_chat_model(Answer)
        .await?;
    let session = app.session().start_session().await?;
    app.memory()
        .remember_user_memory("preference".into(), "use concise answers".into())
        .await?;
    app.session()
        .submit_prompt(session.session_id.clone(), "unrelated".into())
        .await?;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let event = events
        .iter()
        .find(|e| e.event_kind == "ContextSignalEmitted")
        .unwrap();
    let payload: serde_json::Value = serde_json::from_str(&event.payload_json)?;
    assert_eq!(
        payload["context_control_evidence_v2"]["recall"]["execution_status"],
        "no_lexical_match"
    );
    Ok(())
}

#[tokio::test]
async fn actual_recall_evidence_covers_all_rollout_paths() -> Result<()> {
    for (mode, allocation, kill, path, reason) in [
        (
            RecallRolloutMode::Legacy,
            0,
            false,
            "legacy",
            "legacy_configured",
        ),
        (
            RecallRolloutMode::Shadow,
            0,
            false,
            "legacy",
            "shadow_configured",
        ),
        (
            RecallRolloutMode::Canary,
            10_000,
            false,
            "normalized",
            "canary_selected",
        ),
        (
            RecallRolloutMode::Canary,
            0,
            false,
            "legacy",
            "canary_not_selected",
        ),
        (
            RecallRolloutMode::ReleaseDefault,
            0,
            false,
            "normalized",
            "release_default",
        ),
        (
            RecallRolloutMode::ReleaseDefault,
            0,
            true,
            "legacy",
            "kill_switch",
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
            .with_database_url("sqlite::memory:")
            .with_workspace_root(dir.path().to_path_buf())
            .with_recall_rollout_policy(RecallRolloutPolicy {
                configured_mode: mode,
                canary_basis_points: allocation,
                kill_switch: kill,
            })
            .build_with_chat_model(Answer)
            .await?;
        let session = app.session().start_session().await?;
        app.memory()
            .remember_workspace_memory(
                session.workspace_id.clone(),
                "signal".into(),
                "signal fact".into(),
            )
            .await?;
        app.session()
            .submit_prompt(session.session_id.clone(), "signal".into())
            .await?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        let payload: serde_json::Value = serde_json::from_str(
            &events
                .iter()
                .find(|e| e.event_kind == "ContextSignalEmitted")
                .expect("signal")
                .payload_json,
        )?;
        let recall = &payload["context_control_evidence_v2"]["recall"];
        assert_eq!(recall["configured_mode"], serde_json::to_value(mode)?);
        assert_eq!(recall["production_path"], path);
        assert_eq!(recall["runtime_reason"], reason);
        assert_eq!(recall["origin"], "actual_execution");
        assert_eq!(recall["section_schema_revision"], 2);
        assert_eq!(
            recall["score_revision"],
            if path == "normalized" { 3 } else { 1 }
        );
        assert_eq!(recall["fusion_counts_observed"], path == "normalized");
        if path == "legacy" {
            assert_eq!(recall["raw_hit_count"], 0);
        }
        if mode == RecallRolloutMode::Shadow {
            assert!(recall["shadow"].is_object());
            assert!(serde_json::to_vec(&recall["shadow"])?.len() <= 1024);
        }
        assert!(serde_json::to_vec(recall)?.len() <= 2048);
        assert!(!recall.to_string().contains("signal fact"));
    }
    Ok(())
}

#[derive(Clone, Default)]
struct Capture(std::sync::Arc<std::sync::Mutex<Vec<ChatCompletionRequest>>>);
#[async_trait]
impl ChatModelPort for Capture {
    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        self.0.lock().unwrap().push(request.clone());
        Answer.complete(request).await
    }
}

#[tokio::test]
async fn shadow_preserves_actual_model_messages_and_tools() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut requests = Vec::new();
    for mode in [RecallRolloutMode::Legacy, RecallRolloutMode::Shadow] {
        let model = Capture::default();
        let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
            .with_database_url("sqlite::memory:")
            .with_workspace_root(dir.path().to_path_buf())
            .with_recall_rollout_policy(RecallRolloutPolicy {
                configured_mode: mode,
                canary_basis_points: 0,
                kill_switch: false,
            })
            .build_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        app.memory()
            .remember_workspace_memory(session.workspace_id, "signal".into(), "signal fact".into())
            .await?;
        app.session()
            .submit_prompt(session.session_id, "signal".into())
            .await?;
        let request = model.0.lock().unwrap()[0].clone();
        requests.push((
            serde_json::to_value(request.messages)?,
            serde_json::to_value(request.tools)?,
        ));
    }
    assert_eq!(requests[0], requests[1]);
    Ok(())
}

#[tokio::test]
async fn review_budget_evidence_matches_actual_model_context_on_all_paths() -> Result<()> {
    for (mode, allocation, kill) in [
        (RecallRolloutMode::Legacy, 0, false),
        (RecallRolloutMode::Shadow, 0, false),
        (RecallRolloutMode::Canary, 0, false),
        (RecallRolloutMode::ReleaseDefault, 0, true),
        (RecallRolloutMode::ReleaseDefault, 0, false),
    ] {
        let dir = tempfile::tempdir()?;
        let model = Capture::default();
        let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
            .with_database_url("sqlite::memory:")
            .with_workspace_root(dir.path().to_path_buf())
            .with_recall_rollout_policy(RecallRolloutPolicy {
                configured_mode: mode,
                canary_basis_points: allocation,
                kill_switch: kill,
            })
            .build_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        app.memory()
            .remember_workspace_memory(
                session.workspace_id,
                "signal".into(),
                format!("private_budget_marker {}", "signal ".repeat(2000)),
            )
            .await?;
        app.session()
            .submit_prompt(session.session_id.clone(), "signal".into())
            .await?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        let payload: serde_json::Value = serde_json::from_str(
            &events
                .iter()
                .find(|e| e.event_kind == "ContextSignalEmitted")
                .unwrap()
                .payload_json,
        )?;
        let recall = &payload["context_control_evidence_v2"]["recall"];
        assert_eq!(payload["memory_recall_selected_count"], 0);
        assert_eq!(recall["selected_count"], 0, "{mode:?}");
        assert_eq!(recall["execution_status"], "budget_exhausted", "{mode:?}");
        assert!(
            !serde_json::to_string(&model.0.lock().unwrap()[0].messages)?
                .contains("private_budget_marker")
        );
        assert!(recall["reason_counts"]
            .as_array()
            .unwrap()
            .iter()
            .any(
                |r| r["reason"] == "retrieval_budget_exceeded" && r["count"].as_u64().unwrap() > 0
            ));
        if mode == RecallRolloutMode::Shadow {
            assert_eq!(recall["shadow"]["production_only_count"], 0);
            assert_eq!(
                recall["shadow"]["production_ranking_digest"],
                recall["shadow"]["shadow_ranking_digest"]
            );
        }
    }
    Ok(())
}

#[tokio::test]
async fn review_shadow_evidence_write_failure_preserves_model_and_core_signal() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut requests = Vec::new();
    for fail_shadow in [false, true] {
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join(format!("shadow-{fail_shadow}.sqlite"))
                .to_string_lossy()
                .replace('\\', "/")
        );
        let model = Capture::default();
        let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
            .with_database_url(url.clone())
            .with_workspace_root(dir.path().to_path_buf())
            .with_recall_rollout_policy(RecallRolloutPolicy {
                configured_mode: RecallRolloutMode::Shadow,
                canary_basis_points: 0,
                kill_switch: false,
            })
            .build_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        app.memory()
            .remember_workspace_memory(session.workspace_id, "signal".into(), "signal fact".into())
            .await?;
        let raw = runtime_pool(&url).await?;
        if fail_shadow {
            sqlx::query("CREATE TRIGGER fail_shadow_evidence BEFORE INSERT ON runtime_events WHEN NEW.event_kind = 'MemoryRecallShadowCompared' BEGIN SELECT RAISE(ABORT,'synthetic shadow write failure'); END").execute(&raw).await?;
        }
        app.session()
            .submit_prompt(session.session_id.clone(), "signal".into())
            .await?;
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        assert_eq!(
            events
                .iter()
                .filter(|e| e.event_kind == "MemoryRecallShadowCompared")
                .count(),
            usize::from(!fail_shadow)
        );
        let payload: serde_json::Value = serde_json::from_str(
            &events
                .iter()
                .find(|e| e.event_kind == "ContextSignalEmitted")
                .unwrap()
                .payload_json,
        )?;
        assert_eq!(
            payload["context_control_evidence_v2"]["recall"]["shadow"]["failure"],
            if fail_shadow {
                serde_json::json!("evidence_write_failed")
            } else {
                serde_json::Value::Null
            }
        );
        assert_eq!(
            payload["context_control_evidence_v2"]["recall"]["execution_status"],
            "selected"
        );
        assert!(events
            .windows(2)
            .all(|w| w[1].sequence_no == w[0].sequence_no + 1));
        let request = model.0.lock().unwrap()[0].clone();
        requests.push((
            serde_json::to_value(request.messages)?,
            serde_json::to_value(request.tools)?,
        ));
    }
    assert_eq!(requests[0], requests[1]);
    Ok(())
}

#[tokio::test]
async fn review_core_context_journal_failure_still_stops_model_call() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path()
            .join("core.sqlite")
            .to_string_lossy()
            .replace('\\', "/")
    );
    let model = Capture::default();
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(url.clone())
        .with_workspace_root(dir.path().to_path_buf())
        .with_recall_rollout_policy(RecallRolloutPolicy {
            configured_mode: RecallRolloutMode::Shadow,
            canary_basis_points: 0,
            kill_switch: false,
        })
        .build_with_chat_model(model.clone())
        .await?;
    let session = app.session().start_session().await?;
    let raw = runtime_pool(&url).await?;
    sqlx::query("CREATE TRIGGER fail_core_signal BEFORE INSERT ON runtime_events WHEN NEW.event_kind = 'ContextSignalEmitted' BEGIN SELECT RAISE(ABORT,'synthetic core journal failure'); END").execute(&raw).await?;
    assert!(app
        .session()
        .submit_prompt(session.session_id, "signal".into())
        .await
        .is_err());
    assert!(model.0.lock().unwrap().is_empty());
    Ok(())
}

#[tokio::test]
async fn review_legacy_store_failure_keeps_actual_runtime_evidence() -> Result<()> {
    for (mode, kill) in [
        (RecallRolloutMode::Legacy, false),
        (RecallRolloutMode::Shadow, false),
        (RecallRolloutMode::Canary, false),
        (RecallRolloutMode::ReleaseDefault, true),
    ] {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join("failed-read.sqlite")
                .to_string_lossy()
                .replace('\\', "/")
        );
        let model = Capture::default();
        let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
            .with_database_url(url.clone())
            .with_workspace_root(dir.path().to_path_buf())
            .with_recall_rollout_policy(RecallRolloutPolicy {
                configured_mode: mode,
                canary_basis_points: 0,
                kill_switch: kill,
            })
            .build_with_chat_model(model.clone())
            .await?;
        let session = app.session().start_session().await?;
        let raw = runtime_pool(&url).await?;
        sqlx::query("ALTER TABLE memories RENAME TO inaccessible_memories")
            .execute(&raw)
            .await?;
        app.session()
            .submit_prompt(session.session_id.clone(), "signal".into())
            .await?;
        assert_eq!(model.0.lock().unwrap().len(), 1);
        let events = app
            .session()
            .list_runtime_events_after(session.session_id, 0)
            .await?;
        let payload: serde_json::Value = serde_json::from_str(
            &events
                .iter()
                .find(|e| e.event_kind == "ContextSignalEmitted")
                .unwrap()
                .payload_json,
        )?;
        let recall = &payload["context_control_evidence_v2"]["recall"];
        assert_eq!(payload["memory_recall_selected_count"], 0);
        assert_eq!(recall["configured_mode"], serde_json::to_value(mode)?);
        assert_eq!(recall["production_path"], "legacy");
        assert_eq!(recall["origin"], "actual_execution");
        assert_eq!(recall["execution_status"], "authoritative_store_failed");
        assert_eq!(recall["fusion_counts_observed"], false);
        assert_eq!(recall["vector_gate"], "not_evaluated");
        assert_eq!(payload["memory_recall_vector_policy_state"], "disabled");
    }
    Ok(())
}

#[tokio::test]
async fn review_zero_match_evidence_is_consistent_across_legacy_production_modes() -> Result<()> {
    for (mode, kill) in [
        (RecallRolloutMode::Legacy, false),
        (RecallRolloutMode::Shadow, false),
        (RecallRolloutMode::Canary, false),
        (RecallRolloutMode::ReleaseDefault, true),
    ] {
        for (memory, prompt, expected) in [
            (false, "!?", "empty_query"),
            (false, "signal", "store_empty"),
            (true, "unrelated", "no_lexical_match"),
        ] {
            let dir = tempfile::tempdir()?;
            let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
                .with_database_url("sqlite::memory:")
                .with_workspace_root(dir.path().to_path_buf())
                .with_recall_rollout_policy(RecallRolloutPolicy {
                    configured_mode: mode,
                    canary_basis_points: 0,
                    kill_switch: kill,
                })
                .build_with_chat_model(Answer)
                .await?;
            let session = app.session().start_session().await?;
            if memory {
                app.memory()
                    .remember_user_memory("signal".into(), "signal fact".into())
                    .await?;
            }
            app.session()
                .submit_prompt(session.session_id.clone(), prompt.into())
                .await?;
            let events = app
                .session()
                .list_runtime_events_after(session.session_id, 0)
                .await?;
            let payload: serde_json::Value = serde_json::from_str(
                &events
                    .iter()
                    .find(|e| e.event_kind == "ContextSignalEmitted")
                    .unwrap()
                    .payload_json,
            )?;
            assert_eq!(
                payload["context_control_evidence_v2"]["recall"]["execution_status"], expected,
                "{mode:?}: {prompt}"
            );
        }
    }
    Ok(())
}
