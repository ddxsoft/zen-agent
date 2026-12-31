use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex,
};

use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    ChatCompletionRequest, ChatCompletionResult, ModelReliabilityPolicy, NormalizedProviderError,
};
use zen_agent_ports::{ChatModelPort, ModelAttemptContext, ModelRouteDescriptor};

#[derive(Clone, Default)]
struct EndpointModel {
    fallback: bool,
    no_fingerprint: bool,
    replaced: Arc<AtomicBool>,
    change_on_validation: Arc<AtomicBool>,
    attempts: Arc<Mutex<Vec<ModelAttemptContext>>>,
}

#[async_trait]
impl ChatModelPort for EndpointModel {
    fn max_context_units(&self) -> Option<u32> {
        Some(100_000)
    }

    fn fallback_routes(&self) -> Vec<ModelRouteDescriptor> {
        if !self.fallback {
            return Vec::new();
        }
        let mut alternate = self.primary_route();
        alternate.route_id = "fallback-0".to_owned();
        vec![alternate]
    }

    fn reliability_policy(&self) -> ModelReliabilityPolicy {
        ModelReliabilityPolicy {
            transient_recovery_enabled: true,
            max_attempts_per_provider: 1,
            max_total_attempts: 2,
            base_delay_ms: 0,
            max_delay_ms: 0,
            client_rebuild_after_failures: None,
            fallback_enabled: self.fallback,
        }
    }

    fn delegated_route_fingerprint(&self, fallback: Option<usize>) -> Result<Option<String>> {
        if self.no_fingerprint {
            return Ok(None);
        }
        // Stable descriptors deliberately conceal changes to the actual endpoint.
        let code = match (fallback, self.replaced.load(Ordering::SeqCst)) {
            (None, false) => "1",
            (None, true) => "2",
            (Some(0), false) => "3",
            (Some(0), true) => "4",
            _ => anyhow::bail!("unexpected fallback index"),
        };
        Ok(Some(code.repeat(64)))
    }

    async fn validate_resume_route(&self) -> Result<()> {
        if self.change_on_validation.swap(false, Ordering::SeqCst) {
            self.replaced.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    async fn complete_attempt(
        &self,
        request: ChatCompletionRequest,
        attempt: &ModelAttemptContext,
    ) -> Result<ChatCompletionResult> {
        self.attempts.lock().unwrap().push(attempt.clone());
        if self.fallback && attempt.fallback_route_index.is_none() {
            return Err(NormalizedProviderError::timeout("primary unavailable").into());
        }
        self.complete(request).await
    }

    async fn complete(&self, request: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        zen_agent_adapters::StubChatModel.complete(request).await
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Change {
    None,
    WhileWaiting,
    AfterPreflight,
    Legacy,
}

async fn exercise(model: EndpointModel, restart: bool, change: Change) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let db = dir.path().join("app.db");
    let migrated = zen_agent_adapters::migrate_approval_authority_v0200(&db).await?;
    let build = || {
        crate::RuntimeBuilder::sqlite_defaults()
            .with_database_url(format!("sqlite://{}", db.display()))
            .with_workspace_root(dir.path().join("workspace"))
            .build_with_chat_model(model.clone())
    };
    let app = build().await?;
    let session = app.session().start_session().await?;
    let pending = app
        .session()
        .submit_prompt(
            session.session_id.clone(),
            "please request approval to echo hello".into(),
        )
        .await?;
    let approval = pending.approval_request_id.expect("waiting for approval");
    let attempts_before_approval = 1 + usize::from(model.fallback);
    assert_eq!(
        model.attempts.lock().unwrap().len(),
        attempts_before_approval
    );
    match change {
        Change::WhileWaiting => model.replaced.store(true, Ordering::SeqCst),
        Change::AfterPreflight => model.change_on_validation.store(true, Ordering::SeqCst),
        Change::Legacy => {
            let pool = sqlx::SqlitePool::connect_with(
                sqlx::sqlite::SqliteConnectOptions::new().filename(&migrated.database_path),
            )
            .await?;
            let result = sqlx::query(
                "UPDATE runtime_events SET payload_json=json_remove(payload_json,'$.approval_resume.route_fingerprint') \
                 WHERE event_kind='ModelCallCompleted'",
            )
            .execute(&pool)
            .await?;
            assert_eq!(result.rows_affected(), 1);
            pool.close().await;
        }
        Change::None => {}
    }
    let app = if restart {
        drop(app);
        build().await?
    } else {
        app
    };
    let result = app
        .task()
        .respond_approval(approval, "approve".into(), "once".into())
        .await;
    let events = app
        .session()
        .list_runtime_events_after(session.session_id, 0)
        .await?;
    let started = events
        .iter()
        .filter(|event| event.event_kind == "ToolCallStarted")
        .count();
    let attempts = model.attempts.lock().unwrap();
    if change == Change::None || (change == Change::Legacy && model.no_fingerprint) {
        result?;
        assert_eq!(started, 1);
        assert_eq!(attempts.len(), attempts_before_approval + 1);
        for (index, attempt) in attempts.iter().enumerate() {
            let fallback = (model.fallback && index > 0).then_some(0);
            assert_eq!(attempt.fallback_route_index, fallback);
            assert!(
                attempt.approved_route_fingerprint
                    == model.delegated_route_fingerprint(fallback)?
            );
        }
    } else {
        assert!(
            result.is_err(),
            "approval resumed against an unverified endpoint"
        );
        assert_eq!(
            attempts.len(),
            attempts_before_approval,
            "a provider received the replay"
        );
        if change != Change::AfterPreflight {
            assert_eq!(started, 0, "target changed while pending");
            assert!(result
                .unwrap_err()
                .chain()
                .any(|cause| cause.to_string() == "approval.model_route_unavailable"));
        }
    }
    Ok(())
}

#[tokio::test]
async fn approval_rejects_same_name_endpoint_rebinding_before_tool() -> Result<()> {
    exercise(EndpointModel::default(), false, Change::WhileWaiting).await
}

#[tokio::test]
async fn restart_rejects_same_name_endpoint_rebinding_before_tool() -> Result<()> {
    exercise(EndpointModel::default(), true, Change::WhileWaiting).await
}

#[tokio::test]
async fn dispatch_rechecks_endpoint_after_preflight() -> Result<()> {
    exercise(EndpointModel::default(), false, Change::AfterPreflight).await
}

#[tokio::test]
async fn approved_attempt_uses_original_endpoint() -> Result<()> {
    exercise(EndpointModel::default(), true, Change::None).await
}

#[tokio::test]
async fn approved_fallback_keeps_its_own_endpoint() -> Result<()> {
    for change in [Change::None, Change::WhileWaiting] {
        exercise(
            EndpointModel {
                fallback: true,
                ..Default::default()
            },
            true,
            change,
        )
        .await?;
    }
    Ok(())
}

#[tokio::test]
async fn legacy_checkpoint_requires_provable_binding() -> Result<()> {
    exercise(
        EndpointModel {
            no_fingerprint: true,
            ..Default::default()
        },
        true,
        Change::Legacy,
    )
    .await?;
    exercise(EndpointModel::default(), true, Change::Legacy).await
}
