use anyhow::Result;
use async_trait::async_trait;
use futures::StreamExt;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_app::team_tokens::TeamBudgetChatModel;
use zen_agent_domain::*;
use zen_agent_ports::*;

#[derive(Clone, Default)]
struct Provider {
    window: Option<u32>,
    skill_requests: Arc<AtomicUsize>,
    calls: Arc<AtomicUsize>,
    mode: Arc<AtomicUsize>,
}
#[async_trait]
impl ChatModelPort for Provider {
    fn max_context_units(&self) -> Option<u32> {
        self.window
    }

    fn effective_output_limit(
        &self,
        fallback: Option<usize>,
        requested: Option<u32>,
    ) -> Result<Option<u32>> {
        let limit = match fallback {
            None => 32,
            Some(0) => 16,
            Some(_) => anyhow::bail!("unavailable route"),
        };
        Ok(Some(requested.unwrap_or(limit).min(limit)))
    }

    fn supports_bounded_attempts(&self) -> bool {
        true
    }
    async fn complete(&self, _: ChatCompletionRequest) -> Result<ChatCompletionResult> {
        anyhow::bail!("unbounded call must never be used")
    }
    async fn complete_bounded_attempt(
        &self,
        request: ChatCompletionRequest,
        _: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatCompletionWithUsage> {
        assert_eq!(cap, 32);
        self.calls.fetch_add(1, Ordering::SeqCst);
        if request.messages.iter().any(|message| {
            message.role == ModelMessageRole::System
                && message.content.contains(
                    "Prefer approved, budget-safe actions and surface blockers explicitly.",
                )
        }) {
            self.skill_requests.fetch_add(1, Ordering::SeqCst);
        }
        let mode = self.mode.load(Ordering::SeqCst);
        if mode == 2 {
            anyhow::bail!("sent then transport failed");
        }
        Ok(ChatCompletionWithUsage {
            completion: ChatCompletionResult {
                outcome: ChatCompletionOutcome::FinalAssistantMessage {
                    assistant_message: ModelMessage::assistant("ok"),
                },
            },
            usage: if mode == 1 {
                None
            } else {
                Some(NormalizedProviderUsage {
                    input_tokens: Some(10),
                    output_tokens: Some(2),
                    total_tokens: Some(12),
                })
            },
        })
    }
    async fn stream_bounded_attempt(
        &self,
        _: ChatCompletionRequest,
        _: &ModelAttemptContext,
        cap: u32,
    ) -> Result<ChatModelStream> {
        assert_eq!(cap, 32);
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut events = vec![
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: Some(10),
                output_tokens: Some(1),
                total_tokens: Some(11),
            }),
            // OpenAI sends its final usage tail after the choice has finished.
            Ok(ChatModelStreamEvent::MessageEnded {
                finish_reason: Some("stop".into()),
            }),
            Ok(ChatModelStreamEvent::Usage {
                input_tokens: None,
                output_tokens: Some(5),
                total_tokens: None,
            }),
        ];
        if self.mode.load(Ordering::SeqCst) == 4 {
            return Ok(Box::pin(futures::stream::pending()));
        }
        if self.mode.load(Ordering::SeqCst) == 6 {
            events.push(Ok(ChatModelStreamEvent::Usage {
                input_tokens: None,
                output_tokens: None,
                total_tokens: None,
            }));
        }
        Ok(Box::pin(tokio_stream::iter(events)))
    }
}
fn attempt(owner: Option<UserId>, id: &str) -> ModelAttemptContext {
    let route = ModelRouteDescriptor::from_metadata(Provider::default().capability_metadata());
    let mut attempt = ModelAttemptContext::for_route("trusted-turn", id, 1, 1, None, &route);
    attempt.token_owner = owner;
    attempt
}
fn request_reservation(output_tokens: u64) -> Result<u64> {
    let input = request();
    let bytes = serde_json::to_vec(&(&input.messages, &input.tools))?.len() as u64;
    Ok(bytes.div_ceil(3) + 16 * (input.messages.len() as u64 + 1) + output_tokens)
}

fn request() -> ChatCompletionRequest {
    ChatCompletionRequest {
        messages: vec![ModelMessage::user("hello")],
        tools: vec![],
    }
}

#[tokio::test]
async fn team_model_requires_owner_before_any_provider_send() -> Result<()> {
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store, 32);
    assert!(model
        .complete_attempt_with_usage(request(), &attempt(None, "no-owner"))
        .await
        .is_err());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(model.complete(request()).await.is_err());
    assert!(model.stream(request()).await.is_err());
    Ok(())
}

async fn fixture() -> Result<(Arc<SqliteRuntimeStateStore>, UserId)> {
    let store = Arc::new(SqliteRuntimeStateStore::connect("sqlite::memory:").await?);
    let owner = UserId(uuid::Uuid::new_v4());
    store
        .create_user(&TeamUser {
            user_id: owner,
            display_name: "member".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    Ok((store, owner))
}
async fn usage(store: &SqliteRuntimeStateStore, owner: UserId) -> Result<UserDailyTokenUsage> {
    store
        .user_daily_token_usage(&owner, &time::OffsetDateTime::now_utc().date().to_string())
        .await
}

#[tokio::test]
async fn child_dispatch_guard_runs_after_team_admission_and_can_block_the_send() -> Result<()> {
    let (store, owner) = fixture().await?;
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store.clone(), 32);
    let checks = AtomicUsize::new(0);

    let invalid = model
        .complete_attempt_with_dispatch(
            request(),
            &attempt(Some(owner), "invalid-frozen-cap"),
            ModelDispatch {
                max_output_tokens: Some(8),
                frozen_output_limit: Some(Some(32)),
                ..Default::default()
            },
        )
        .await;
    assert_eq!(
        invalid.unwrap_err().to_string(),
        "team.tokens.invalid_output_cap"
    );
    assert_eq!(usage(&store, owner).await?.reserved_tokens, 0);

    let denied = model
        .complete_authorized_bounded_attempt(
            request(),
            &attempt(None, "unadmitted-child"),
            32,
            Box::pin(async {
                checks.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }),
        )
        .await;
    assert!(denied.is_err());
    assert_eq!(checks.load(Ordering::SeqCst), 0);

    let withdrawn = model
        .complete_authorized_bounded_attempt(
            request(),
            &attempt(Some(owner), "revoked-child"),
            32,
            Box::pin(async {
                assert!(usage(&store, owner).await?.reserved_tokens > 0);
                checks.fetch_add(1, Ordering::SeqCst);
                anyhow::bail!("subagent.stale_lease")
            }),
        )
        .await;
    assert_eq!(withdrawn.unwrap_err().to_string(), "subagent.stale_lease");
    assert_eq!(checks.load(Ordering::SeqCst), 1);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(usage(&store, owner).await?.reserved_tokens, 0);
    Ok(())
}

#[tokio::test]
async fn direct_provider_refuses_stale_limits_before_team_dispatch() -> Result<()> {
    let (store, owner) = fixture().await?;
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store.clone(), 64);
    for streaming in [false, true] {
        let attempt = attempt(Some(owner), if streaming { "stream" } else { "complete" });
        let dispatch = ModelDispatch {
            max_output_tokens: Some(64),
            frozen_output_limit: Some(Some(64)),
            on_dispatch: Some(Box::pin(async { anyhow::bail!("stale limit confirmed") })),
            ..Default::default()
        };
        let error = if streaming {
            model
                .stream_attempt_with_dispatch(request(), &attempt, dispatch)
                .await
                .err()
        } else {
            model
                .complete_attempt_with_dispatch(request(), &attempt, dispatch)
                .await
                .err()
        };
        assert_eq!(
            error.unwrap().to_string(),
            "subagent.model_route_unavailable"
        );
        assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
        assert_eq!(usage(&store, owner).await?.reserved_tokens, 0);
    }
    Ok(())
}

#[tokio::test]
async fn dropping_child_authorization_releases_the_unsent_team_reservation() -> Result<()> {
    let (store, owner) = fixture().await?;
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store.clone(), 32);
    let (entered, waiting) = tokio::sync::oneshot::channel();
    let execution = tokio::spawn(async move {
        model
            .complete_authorized_bounded_attempt(
                request(),
                &attempt(Some(owner), "cancel-before-send"),
                32,
                Box::pin(async {
                    let _ = entered.send(());
                    std::future::pending::<Result<()>>().await
                }),
            )
            .await
    });
    waiting.await?;
    assert!(usage(&store, owner).await?.reserved_tokens > 0);
    execution.abort();
    assert!(execution.await.unwrap_err().is_cancelled());
    tokio::time::timeout(std::time::Duration::from_secs(3), async {
        while usage(&store, owner).await?.reserved_tokens > 0 {
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        Ok::<_, anyhow::Error>(())
    })
    .await??;
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test]
async fn model_attempts_settle_once_and_unknown_sends_keep_reservations() -> Result<()> {
    let (store, owner) = fixture().await?;
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store.clone(), 64);
    assert_eq!(model.effective_output_limit(None, None)?, Some(32));
    assert_eq!(model.effective_output_limit(Some(0), None)?, Some(16));
    assert_eq!(model.effective_output_limit(None, Some(8))?, Some(8));
    assert!(model.effective_output_limit(Some(1), None).is_err());
    assert!(model.effective_output_limit(None, Some(0)).is_err());
    let first = attempt(Some(owner), "first");
    model.complete_attempt_with_usage(request(), &first).await?;
    assert!(model
        .complete_attempt_with_usage(request(), &first)
        .await
        .is_err());
    model
        .complete_attempt_with_usage(request(), &attempt(Some(owner), "retry:new-attempt"))
        .await?;
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert_eq!(
        (
            usage(&store, owner).await?.settled_tokens,
            usage(&store, owner).await?.reserved_tokens
        ),
        (24, 0)
    );
    provider.mode.store(1, Ordering::SeqCst);
    let unknown = attempt(Some(owner), "unknown-usage");
    model
        .complete_attempt_with_usage(request(), &unknown)
        .await?;
    let before_failure = usage(&store, owner).await?.reserved_tokens;
    assert_eq!(before_failure, request_reservation(32)?);
    provider.mode.store(2, Ordering::SeqCst);
    model
        .complete_attempt_with_usage(request(), &attempt(Some(owner), "failed-send"))
        .await
        .unwrap_err();
    assert_eq!(
        usage(&store, owner).await?.reserved_tokens,
        2 * before_failure
    );
    assert!(store
        .release_user_tokens(&unknown.identity.attempt_id, "pre_send_failed")
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn streaming_usage_settles_final_total_and_drop_keeps_reservation() -> Result<()> {
    let (store, owner) = fixture().await?;
    let provider = Arc::new(Provider::default());
    let model = TeamBudgetChatModel::new(provider.clone(), store.clone(), 64);
    let mut stream = model
        .stream_bounded_attempt(request(), &attempt(Some(owner), "stream"), 64)
        .await?;
    while let Some(event) = stream.next().await {
        event?;
    }
    assert_eq!(
        (
            usage(&store, owner).await?.settled_tokens,
            usage(&store, owner).await?.reserved_tokens
        ),
        (15, 0)
    );
    provider.mode.store(4, Ordering::SeqCst);
    let pending = model
        .stream_attempt(request(), &attempt(Some(owner), "drop-stream"))
        .await?;
    drop(pending);
    let retained = usage(&store, owner).await?.reserved_tokens;
    assert_eq!(retained, request_reservation(32)?);
    provider.mode.store(6, Ordering::SeqCst);
    let mut unknown = model
        .stream_attempt(request(), &attempt(Some(owner), "unknown-final-usage"))
        .await?;
    while let Some(event) = unknown.next().await {
        event?;
    }
    assert_eq!(usage(&store, owner).await?.reserved_tokens, 2 * retained);
    assert_eq!(usage(&store, owner).await?.settled_tokens, 15);
    Ok(())
}

#[tokio::test]
async fn exhausted_quota_prevents_provider_send_in_real_runtime() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let path = temp.path().join("runtime.db");
    let store = SqliteRuntimeStateStore::connect_v0200_fenced(
        &path,
        ApprovalTtlPolicy::new(600, 28800, 86400)?,
    )
    .await?;
    let user = TeamUser {
        user_id: UserId(uuid::Uuid::new_v4()),
        display_name: "owner".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&user).await?;
    let actor = ActorContext::from_verified(&user, ExecutionOrigin::LocalInteractive);
    let workspace = Arc::new(zen_agent_app::workspace::WorkspaceService::new(
        Arc::new(store.clone()),
        temp.path().join("users"),
    )?);
    workspace.ensure_default(&actor).await?;
    let session = workspace.create_session(&actor, None, None).await?;
    // Isolate quota admission from the small-window skill budget. The first
    // dispatch must have room for the entire skill alongside Team schemas.
    let provider = Provider {
        window: Some(16_000),
        ..Provider::default()
    };
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_context_budget_policy(ContextBudgetPolicy {
            max_context_units: provider.window,
            ..ContextBudgetPolicy::legacy_default()
        })
        .with_team_enforced(true)
        .with_team_model_max_output_tokens(32)
        .with_team_risk_policy_path(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../packaging/policies/team-risk-policy.toml"),
        )
        .with_database_url(format!("sqlite://{}", path.display()))
        .with_sqlite_runtime_state_store(store.clone())
        .with_workspace_root(temp.path().join("users"))
        .with_session_workspace(workspace)
        .build_with_chat_model(provider.clone())
        .await?;
    let ingress = || {
        zen_agent_app::TrustedIngressContext::local_loopback_control_plane(
            "127.0.0.1:10001".parse().unwrap(),
            Some("127.0.0.1:10002".parse().unwrap()),
        )
        .unwrap()
        .with_actor(actor.clone())
    };
    let submit = |text: &str| zen_agent_app::SubmitPromptInput {
        session_id: session.session_id.0.to_string(),
        turn_id: None,
        skill_names: vec!["skill.safe-execution".to_owned()],
        prompt_text: text.into(),
    };
    let first = app
        .session()
        .submit_prompt_from_ingress(submit("hello"), ingress()?)
        .await?;
    assert_eq!(
        wait_task(&store, &first.task_id).await?,
        TaskLifecycleState::Completed
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(usage(&store, user.user_id).await?.settled_tokens, 12);
    let pool = sqlx::sqlite::SqlitePoolOptions::new()
        .max_connections(1)
        .connect(&format!(
            "sqlite://{}",
            path.join("runtime-v0200.sqlite3").display()
        ))
        .await?;
    sqlx::query("UPDATE team_users SET daily_token_quota=0 WHERE user_id=?")
        .bind(user.user_id.0.to_string())
        .execute(&pool)
        .await?;
    // Existing execution APIs can return a failed task rather than an RPC error.
    let second = app
        .session()
        .submit_prompt_from_ingress(submit("again"), ingress()?)
        .await;
    match second {
        Ok(reply) => assert_eq!(
            wait_task(&store, &reply.task_id).await?,
            TaskLifecycleState::Failed
        ),
        Err(error) => assert!(error.to_string().contains("team.tokens.quota_exceeded")),
    }
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(usage(&store, user.user_id).await?.settled_tokens, 12);
    let denied: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM team_audit_events WHERE reason_code='team.tokens.quota_exceeded'",
    )
    .fetch_one(&pool)
    .await?;
    assert!(denied > 0);
    // The second submission never reached the provider. It must not inflate
    // either the evidence used by approval reconstruction or usage metrics.
    let attached: Vec<String> = sqlx::query_scalar(
        "SELECT json_extract(payload_json, '$.task_id') FROM runtime_events
         WHERE session_id = ? AND event_kind = 'SkillContextAttached'
            AND json_extract(payload_json, '$.skill_name') = 'skill.safe-execution'",
    )
    .bind(session.session_id.0.to_string())
    .fetch_all(&pool)
    .await?;
    assert_eq!(provider.skill_requests.load(Ordering::SeqCst), 1);
    assert_eq!(attached, vec![first.task_id]);
    Ok(())
}

async fn wait_task(store: &SqliteRuntimeStateStore, id: &str) -> Result<TaskLifecycleState> {
    let id = TaskId(uuid::Uuid::parse_str(id)?);
    tokio::time::timeout(std::time::Duration::from_secs(10), async {
        loop {
            let task = store.get_task(&id).await?.unwrap();
            if matches!(
                task.lifecycle_state,
                TaskLifecycleState::Completed
                    | TaskLifecycleState::Failed
                    | TaskLifecycleState::Canceled
            ) {
                return Ok(task.lifecycle_state);
            }
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await?
}

struct Embedding {
    identity: EmbeddingIdentity,
    calls: AtomicUsize,
    metered: bool,
}
#[async_trait]
impl EmbeddingPort for Embedding {
    fn identity(&self) -> &EmbeddingIdentity {
        &self.identity
    }
    fn metered_input_token_limit(&self) -> Option<u32> {
        self.metered.then_some(512)
    }
    fn chunk_passage(&self, _: &str) -> Result<Vec<EmbeddingChunk>> {
        anyhow::bail!("not used")
    }
    async fn embed(
        &self,
        _: EmbeddingRequest,
        _: std::time::Instant,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<EmbeddingBatch> {
        anyhow::bail!("unmetered inference must never run")
    }
    async fn embed_with_usage(
        &self,
        input: EmbeddingRequest,
        _: std::time::Instant,
        _: tokio_util::sync::CancellationToken,
    ) -> Result<(EmbeddingBatch, Option<u64>)> {
        assert_eq!(input.purpose, EmbeddingPurpose::Query);
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok((
            EmbeddingBatch {
                identity: self.identity.clone(),
                vectors: vec![vec![0.0; 384]],
            },
            Some(8),
        ))
    }
    async fn shutdown(&self, _: std::time::Instant) -> Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn user_embedding_is_charged_and_unmetered_embedding_is_denied() -> Result<()> {
    let (store, owner) = fixture().await?;
    let mut embedding = Embedding {
        identity: EmbeddingIdentity {
            model_id: "fixture".into(),
            model_revision: "a".repeat(40),
            weights_sha256: "b".repeat(64),
            tokenizer_sha256: "c".repeat(64),
            dimensions: 384,
            preprocessing_revision: 1,
            chunk_revision: 1,
            pooling_revision: 1,
            runtime_revision: "fixture".into(),
        },
        calls: AtomicUsize::new(0),
        metered: true,
    };
    let deadline = || std::time::Instant::now() + std::time::Duration::from_secs(2);
    let input = || EmbeddingRequest {
        purpose: EmbeddingPurpose::Query,
        texts: vec!["hello".into()],
    };
    zen_agent_app::team_tokens::embed_user_request(
        store.as_ref(),
        &embedding,
        owner,
        input(),
        deadline(),
        tokio_util::sync::CancellationToken::new(),
    )
    .await?;
    assert_eq!(
        (
            usage(&store, owner).await?.settled_tokens,
            usage(&store, owner).await?.reserved_tokens
        ),
        (8, 0)
    );
    embedding.metered = false;
    assert!(zen_agent_app::team_tokens::embed_user_request(
        store.as_ref(),
        &embedding,
        owner,
        input(),
        deadline(),
        tokio_util::sync::CancellationToken::new()
    )
    .await
    .is_err());
    assert_eq!(embedding.calls.load(Ordering::SeqCst), 1);
    Ok(())
}
