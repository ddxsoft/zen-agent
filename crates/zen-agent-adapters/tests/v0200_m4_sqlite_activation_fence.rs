use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
use zen_agent_domain::{
    ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, BackendKind, ExecutionAuditState,
    ExecutionIdentity, ExecutionOrigin, PreparedEvidenceRecord, RiskClass, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, ApprovalAuthorityStorePort, ApprovalDecision,
    BeginExecutionIntentCommand, BeginExecutionIntentOutcome, BreakerMutationOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    ExecutionAuthority,
};

fn policy() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn configured_path(database_url: &str) -> Result<PathBuf> {
    Ok(Path::new(
        database_url
            .strip_prefix("sqlite://")
            .ok_or_else(|| anyhow::anyhow!("expected sqlite URL"))?,
    )
    .to_path_buf())
}

async fn raw_pool(database_url: &str) -> Result<SqlitePool> {
    let options = SqliteConnectOptions::from_str(database_url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(30));
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?)
}

async fn setup(database_url: &str) -> Result<(SqlitePool, SqliteApprovalAuthorityStore)> {
    let outcome = migrate_approval_authority_v0200(&configured_path(database_url)?).await?;
    let pool = raw_pool(&format!("sqlite://{}", outcome.database_path.display())).await?;
    let store = SqliteApprovalAuthorityStore::connect_v0200_fenced(
        &configured_path(database_url)?,
        policy(),
    )
    .await?;
    assert!(matches!(
        store
            .verify_startup_audit_health(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        BreakerMutationOutcome::AlreadyApplied(ref snapshot) if snapshot.epoch == 0
    ));
    Ok((pool, store))
}

fn request_fixture(now: time::OffsetDateTime) -> ScopedApprovalRequestRecord {
    let call_identity = uuid::Uuid::new_v4();
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{call_identity}"),
        tool_call_id: format!("call-{call_identity}"),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "workspace.read".to_owned(),
        tool_descriptor_digest: digest('a'),
        risk_classes: [RiskClass::Read].into_iter().collect(),
        reason_codes: ["approval.required".to_owned()].into_iter().collect(),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "workspace.read",
            &digest('b'),
            None,
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: digest('b'),
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + time::Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    }
}

async fn create_prepared_once(
    store: &SqliteApprovalAuthorityStore,
) -> Result<zen_agent_domain::ExecutionIntentRecord> {
    let now = time::OffsetDateTime::UNIX_EPOCH;
    let request = request_fixture(now);
    assert!(matches!(
        store.create_scoped_request(request.clone()).await?,
        CreateScopedApprovalOutcome::Created(_)
    ));
    let approved = match store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id.clone(),
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: request.requested_scope,
            actor: "operator-a".to_owned(),
            note: "approve once".to_owned(),
            ttl_policy: policy(),
            now: now + time::Duration::seconds(1),
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(record) => record,
        _ => anyhow::bail!("request was not approved"),
    };
    let intent = match store
        .begin_execution_intent(BeginExecutionIntentCommand {
            trusted_actor: None,
            authority: ExecutionAuthority::Once {
                request_id: approved.request_id.clone(),
            },
            execution_id: approved.requested_execution_id.clone(),
            effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
            execution_plan_digest: approved.execution_plan_digest.clone(),
            expected_grant_scope_digest: None,
            reusable_coverage: None,
            lease_nonce: zen_agent_domain::LeaseNonce::parse("0123456789abcdef0123456789abcdef")
                .unwrap(),
            owner_token: zen_agent_domain::LeaseOwnerToken::parse(
                "abcdef0123456789abcdef0123456789",
            )
            .unwrap(),
            expected_breaker_epoch: 0,
            ttl_policy: policy(),
            now: approved.updated_at + time::Duration::seconds(1),
        })
        .await?
    {
        BeginExecutionIntentOutcome::Created(record) => record,
        _ => anyhow::bail!("intent was not created"),
    };
    let evidence_digest = SecurityDigest::parse(
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
    )?;
    let evidence = PreparedEvidenceRecord::from_persisted_parts(b"{}".to_vec(), &evidence_digest)?;
    match store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: intent.execution_id.clone(),
            expected_state: ExecutionAuditState::Intent,
            expected_revision: intent.state_revision,
            next_state: ExecutionAuditState::Prepared,
            prepared_evidence: Some(evidence),
            reason_code: None,
            activation_admission_epoch: None,
            now: intent.updated_at + time::Duration::seconds(1),
        })
        .await?
    {
        AdvanceExecutionOutcome::Advanced(record) => Ok(record),
        _ => anyhow::bail!("intent was not prepared"),
    }
}

fn starting_command(
    prepared: &zen_agent_domain::ExecutionIntentRecord,
    epoch: Option<u64>,
) -> AdvanceExecutionCommand {
    AdvanceExecutionCommand {
        execution_id: prepared.execution_id.clone(),
        expected_state: ExecutionAuditState::Prepared,
        expected_revision: prepared.state_revision,
        next_state: ExecutionAuditState::Starting,
        prepared_evidence: None,
        reason_code: None,
        activation_admission_epoch: epoch,
        now: prepared.updated_at + time::Duration::seconds(1),
    }
}

async fn starting_event_count(pool: &SqlitePool, execution_id: &ExecutionIdentity) -> Result<i64> {
    Ok(sqlx::query_scalar(
        "SELECT COUNT(*) FROM execution_audit_events_v1 WHERE execution_id=? AND event_kind='STARTING_RECORDED'",
    )
    .bind(execution_id.to_string())
    .fetch_one(pool)
    .await?)
}

#[tokio::test]
async fn starting_requires_closed_matching_breaker_epoch() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("matching.db").display());
    let (pool, store) = setup(&url).await?;
    let prepared = create_prepared_once(&store).await?;

    assert!(matches!(
        store
            .advance_execution(starting_command(&prepared, None))
            .await?,
        AdvanceExecutionOutcome::IllegalTransition
    ));
    assert!(matches!(
        store
            .advance_execution(starting_command(&prepared, Some(1)))
            .await?,
        AdvanceExecutionOutcome::Conflict
    ));
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        0
    );

    sqlx::query(
        "UPDATE effect_audit_breaker_v1 SET breaker_state='OPEN', epoch=1 WHERE singleton=1",
    )
    .execute(&pool)
    .await?;
    assert!(matches!(
        store
            .advance_execution(starting_command(&prepared, Some(1)))
            .await?,
        AdvanceExecutionOutcome::Conflict
    ));
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        0
    );

    sqlx::query("DELETE FROM effect_audit_breaker_v1 WHERE singleton=1")
        .execute(&pool)
        .await?;
    assert!(matches!(
        store
            .advance_execution(starting_command(&prepared, Some(1)))
            .await?,
        AdvanceExecutionOutcome::Conflict
    ));
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        0
    );

    sqlx::query("INSERT INTO effect_audit_breaker_v1(singleton, breaker_state, epoch, reason_code, updated_at) VALUES (1, 'CLOSED', 0, NULL, '1970-01-01T00:00:00Z')")
        .execute(&pool)
        .await?;
    assert!(matches!(
        store
            .advance_execution(starting_command(&prepared, Some(0)))
            .await?,
        AdvanceExecutionOutcome::Advanced(_)
    ));
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn concurrent_breaker_open_beats_stale_starting_without_activation_authority() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("concurrent.db").display());
    let (pool, store) = setup(&url).await?;
    let prepared = create_prepared_once(&store).await?;

    let mut blocker = pool.acquire().await?;
    sqlx::query("BEGIN IMMEDIATE")
        .execute(&mut *blocker)
        .await?;
    sqlx::query("UPDATE effect_audit_breaker_v1 SET breaker_state='OPEN', epoch=1, reason_code='test.concurrent_open' WHERE singleton=1")
        .execute(&mut *blocker)
        .await?;
    let contender = tokio::spawn({
        let store = store.clone();
        let command = starting_command(&prepared, Some(0));
        async move { store.advance_execution(command).await }
    });
    tokio::task::yield_now().await;
    sqlx::query("COMMIT").execute(&mut *blocker).await?;
    drop(blocker);

    assert!(matches!(
        contender.await??,
        AdvanceExecutionOutcome::Conflict
    ));
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        0
    );
    let reloaded = store
        .get_execution_intent(&prepared.execution_id)
        .await?
        .unwrap();
    assert_eq!(reloaded.state, ExecutionAuditState::Prepared);
    assert_eq!(reloaded.state_revision, prepared.state_revision);
    Ok(())
}

#[tokio::test]
async fn starting_retry_is_idempotent_only_for_the_original_epoch_and_timestamp() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("retry.db").display());
    let (pool, store) = setup(&url).await?;
    let prepared = create_prepared_once(&store).await?;
    let command = starting_command(&prepared, Some(0));

    let started = match store.advance_execution(command.clone()).await? {
        AdvanceExecutionOutcome::Advanced(record) => record,
        _ => anyhow::bail!("STARTING did not advance"),
    };
    assert!(matches!(
        store.advance_execution(command.clone()).await?,
        AdvanceExecutionOutcome::AlreadyApplied(_)
    ));
    let mut changed_epoch = command.clone();
    changed_epoch.activation_admission_epoch = Some(1);
    assert!(matches!(
        store.advance_execution(changed_epoch).await?,
        AdvanceExecutionOutcome::Conflict
    ));
    let mut changed_timestamp = command;
    changed_timestamp.now += time::Duration::seconds(1);
    assert!(matches!(
        store.advance_execution(changed_timestamp).await?,
        AdvanceExecutionOutcome::Conflict
    ));
    let reloaded = store
        .get_execution_intent(&prepared.execution_id)
        .await?
        .unwrap();
    assert_eq!(reloaded.state_revision, started.state_revision);
    assert_eq!(
        starting_event_count(&pool, &prepared.execution_id).await?,
        1
    );
    Ok(())
}
