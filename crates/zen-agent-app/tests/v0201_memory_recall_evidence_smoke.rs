use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionOutcome, ChatCompletionRequest, ChatCompletionResult, ModelMessage,
    RecallRolloutMode, RecallRolloutPolicy,
};
use zen_agent_ports::ChatModelPort;

#[derive(Clone)]
struct Answer;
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
