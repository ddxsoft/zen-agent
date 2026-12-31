use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalRequestId, ApprovalRequestLifecycle, ApprovalRequestRecord,
    ApprovalRequestState, ApprovalScope, ApprovalSource, ApprovalTtlPolicy, BackendKind,
    EnvironmentPolicy, ExecutionEffectKind, ExecutionIdentity, ExecutionOrigin,
    GrantCoverageRequest, GrantScope, GrantScopeInput, McpApprovalBindingDigest,
    McpApprovalConsumeOutcome, MountAccess, MountRule, NetworkMode, RememberedApprovalDecision,
    ResourceBinding, ResourceIdentity, ResourceLimits, RiskClass, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, UserId,
};
use zen_agent_ports::{
    AdvanceExecutionCommand, AdvanceExecutionOutcome, ApprovalAuthorityStorePort, ApprovalDecision,
    ApprovalRequestStorePort, BeginExecutionIntentCommand, BeginExecutionIntentOutcome,
    BreakerMutationOutcome, CreateScopedApprovalOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, EffectAdmissionOutcome, ExecutionAuthority,
    GrantRevocationOutcome, OpenAuditBreakerCommand, RepairAuditBreakerCommand,
    ReusableGrantOutcome, ReusableGrantQuery, RevokeGrantCommand, TransitionScopedRequestCommand,
    TransitionScopedRequestOutcome,
};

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

fn configured_path(database_url: &str) -> Result<PathBuf> {
    Ok(Path::new(
        database_url
            .strip_prefix("sqlite://")
            .ok_or_else(|| anyhow::anyhow!("expected sqlite URL"))?,
    )
    .to_path_buf())
}

async fn authority_pool(database_url: &str) -> Result<SqlitePool> {
    let outcome = migrate_approval_authority_v0200(&configured_path(database_url)?).await?;
    raw_pool(&format!("sqlite://{}", outcome.database_path.display())).await
}

async fn authority_store(database_url: &str) -> Result<SqliteApprovalAuthorityStore> {
    SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured_path(database_url)?, policy())
        .await
}

async fn verify_closed_admission(
    store: &SqliteApprovalAuthorityStore,
    now: time::OffsetDateTime,
) -> Result<()> {
    assert!(matches!(
        store.verify_startup_audit_health(0, now).await?,
        BreakerMutationOutcome::AlreadyApplied(ref snapshot)
            if snapshot.health == zen_agent_domain::AuditBreakerHealth::Closed
                && snapshot.epoch == 0
    ));
    Ok(())
}

async fn install_intent_audit_failure(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TRIGGER fail_intent_audit BEFORE INSERT ON execution_audit_events_v1 \
         WHEN NEW.event_kind='INTENT_RECORDED' BEGIN SELECT RAISE(ABORT, 'test intent audit failure'); END",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn install_terminal_audit_failure(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TRIGGER fail_terminal_audit BEFORE INSERT ON execution_audit_events_v1 \
         WHEN NEW.event_kind IN ('SUCCEEDED','FAILED','ABORTED','START_AMBIGUOUS') \
         BEGIN SELECT RAISE(ABORT, 'test terminal audit failure'); END",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn install_breaker_write_failure(pool: &SqlitePool) -> Result<()> {
    sqlx::query(
        "CREATE TRIGGER fail_breaker_write BEFORE UPDATE ON effect_audit_breaker_v1 \
         WHEN NEW.breaker_state='OPEN' BEGIN SELECT RAISE(ABORT, 'test breaker write failure'); END",
    )
    .execute(pool)
    .await?;
    Ok(())
}

async fn drop_trigger(pool: &SqlitePool, name: &str) -> Result<()> {
    sqlx::query(&format!("DROP TRIGGER {name}"))
        .execute(pool)
        .await?;
    Ok(())
}

#[tokio::test]
async fn breaker_restart_requires_verification_and_epoch_changes_on_open_and_repair() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("breaker-restart.db").display()
    );
    let _pool = authority_pool(&url).await?;
    let first = authority_store(&url).await?;
    verify_closed_admission(&first, time::OffsetDateTime::UNIX_EPOCH).await?;
    let reopened = authority_store(&url).await?;
    assert!(matches!(
        reopened
            .check_effect_admission(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Unknown(_)
    ));
    assert!(matches!(
        reopened
            .verify_startup_audit_health(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        BreakerMutationOutcome::AlreadyApplied(ref snapshot) if snapshot.epoch == 0
    ));
    assert!(matches!(
        reopened
            .check_effect_admission(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Admitted { epoch: 0 }
    ));
    assert!(matches!(
        reopened
            .open_audit_breaker(OpenAuditBreakerCommand {
                execution_id: None,
                attempted_terminal_state: None,
                reason_code: "approval.audit_unavailable".to_owned(),
                expected_epoch: 0,
                now: time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(1),
            })
            .await?,
        BreakerMutationOutcome::Updated(ref snapshot) if snapshot.epoch == 1
    ));
    let after_open = authority_store(&url).await?;
    assert!(matches!(
        after_open
            .check_effect_admission(1, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Unknown(_)
    ));
    assert!(matches!(
        after_open
            .verify_startup_audit_health(1, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        BreakerMutationOutcome::AlreadyApplied(ref snapshot)
            if snapshot.health == zen_agent_domain::AuditBreakerHealth::Open
    ));
    assert!(matches!(
        after_open
            .check_effect_admission(1, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Open(_)
    ));
    assert!(matches!(
        after_open
            .repair_audit_breaker(RepairAuditBreakerCommand {
                expected_epoch: 1,
                actor: "operator-a".to_owned(),
                note: "audit store repaired".to_owned(),
                now: time::OffsetDateTime::UNIX_EPOCH + time::Duration::seconds(2),
            })
            .await?,
        BreakerMutationOutcome::Updated(ref snapshot) if snapshot.epoch == 2
    ));
    assert!(matches!(
        after_open.check_effect_admission(1, time::OffsetDateTime::UNIX_EPOCH).await?,
        EffectAdmissionOutcome::EpochChanged(ref snapshot) if snapshot.epoch == 2
    ));
    Ok(())
}

#[tokio::test]
async fn terminal_audit_failure_opens_one_incident_then_success_resolves_it() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("terminal-audit.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let running = create_running_once(&store).await?;
    let terminal = AdvanceExecutionCommand {
        execution_id: running.execution_id.clone(),
        expected_state: running.state,
        expected_revision: running.state_revision,
        next_state: zen_agent_domain::ExecutionAuditState::Succeeded,
        prepared_evidence: None,
        reason_code: None,
        activation_admission_epoch: None,
        now: running.updated_at + time::Duration::seconds(1),
    };
    install_terminal_audit_failure(&pool).await?;
    assert!(store.advance_execution(terminal.clone()).await.is_err());
    assert!(store.advance_execution(terminal.clone()).await.is_err());
    assert_eq!(
        store
            .get_execution_intent(&running.execution_id)
            .await?
            .unwrap()
            .state,
        zen_agent_domain::ExecutionAuditState::Running
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_breaker_incidents_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT epoch FROM effect_audit_breaker_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
    assert!(matches!(
        store
            .repair_audit_breaker(RepairAuditBreakerCommand {
                expected_epoch: 1,
                actor: "operator-a".to_owned(),
                note: "too early".to_owned(),
                now: running.updated_at + time::Duration::seconds(1),
            })
            .await?,
        BreakerMutationOutcome::UnresolvedIncidents(_)
    ));
    drop_trigger(&pool, "fail_terminal_audit").await?;
    assert!(matches!(
        store.advance_execution(terminal).await?,
        AdvanceExecutionOutcome::Advanced(_)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT incident_state FROM audit_breaker_incidents_v1")
            .fetch_one(&pool)
            .await?,
        "RESOLVED"
    );
    assert!(matches!(
        store.repair_audit_breaker(RepairAuditBreakerCommand {
            expected_epoch: 1,
            actor: "operator-a".to_owned(),
            note: "terminal audit recovered".to_owned(),
            now: running.updated_at + time::Duration::seconds(2),
        }).await?,
        BreakerMutationOutcome::Updated(ref snapshot) if snapshot.epoch == 2
    ));
    Ok(())
}

#[tokio::test]
async fn terminal_audit_breaker_write_failure_keeps_local_latch_open() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("terminal-breaker-fault.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let running = create_running_once(&store).await?;
    install_terminal_audit_failure(&pool).await?;
    install_breaker_write_failure(&pool).await?;
    assert!(store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: running.execution_id.clone(),
            expected_state: running.state,
            expected_revision: running.state_revision,
            next_state: zen_agent_domain::ExecutionAuditState::Failed,
            prepared_evidence: None,
            reason_code: Some("execution.failed".to_owned()),
            activation_admission_epoch: None,
            now: running.updated_at + time::Duration::seconds(1),
        })
        .await
        .is_err());
    assert_eq!(
        store
            .get_execution_intent(&running.execution_id)
            .await?
            .unwrap()
            .state,
        zen_agent_domain::ExecutionAuditState::Running
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_breaker_incidents_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    assert!(matches!(
        store
            .check_effect_admission(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Open(_)
    ));
    drop_trigger(&pool, "fail_breaker_write").await?;
    let reopened = authority_store(&url).await?;
    assert!(matches!(
        reopened
            .verify_startup_audit_health(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        BreakerMutationOutcome::Updated(ref snapshot) if snapshot.epoch == 1
    ));
    Ok(())
}

#[tokio::test]
async fn terminal_audit_failures_for_distinct_executions_create_distinct_incidents() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("terminal-distinct.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let running = [
        create_running_once(&store).await?,
        create_running_once(&store).await?,
    ];
    install_terminal_audit_failure(&pool).await?;
    for record in running {
        assert!(store
            .advance_execution(AdvanceExecutionCommand {
                execution_id: record.execution_id,
                expected_state: record.state,
                expected_revision: record.state_revision,
                next_state: zen_agent_domain::ExecutionAuditState::Failed,
                prepared_evidence: None,
                reason_code: Some("execution.failed".to_owned()),
                activation_admission_epoch: None,
                now: record.updated_at + time::Duration::seconds(1),
            })
            .await
            .is_err());
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM audit_breaker_incidents_v1")
            .fetch_one(&pool)
            .await?,
        2
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT epoch FROM effect_audit_breaker_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
    Ok(())
}

fn policy() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

fn security_digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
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
        tool_descriptor_digest: security_digest('a'),
        risk_classes: [RiskClass::Read].into_iter().collect(),
        reason_codes: ["approval.required".to_owned()].into_iter().collect(),
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            "workspace.read",
            &security_digest('b'),
            None,
        )
        .unwrap(),
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: security_digest('b'),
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

fn reusable_request_fixture(
    now: time::OffsetDateTime,
) -> (ScopedApprovalRequestRecord, GrantScopeInput) {
    let session_identity = uuid::Uuid::new_v4();
    let root = ResourceBinding::new(
        "/workspace",
        ResourceIdentity::snapshot(security_digest('c')).unwrap(),
    )
    .unwrap();
    let input = GrantScopeInput {
        schema_revision: 1,
        policy_revision: "policy-v1".to_owned(),
        scope: ApprovalScope::Session,
        session_id: Some(session_identity.to_string()),
        workspace_id: "workspace-1".to_owned(),
        allowed_tool_family: "workspace.edit".to_owned(),
        allowed_tool_family_digest: security_digest('d'),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        allowed_risk_classes: [RiskClass::Read, RiskClass::WorkspaceWrite]
            .into_iter()
            .collect(),
        approval_ceiling: ApprovalMode::Approve,
        backend: BackendKind::BrokeredInProcess,
        backend_trust_revision: "broker-v1".to_owned(),
        authorization_root: root.clone(),
        mount_ceiling: vec![MountRule::new(
            root,
            "/workspace",
            MountAccess::ReadWrite,
            Some(1024),
            Some(10),
        )
        .unwrap()],
        network_ceiling: NetworkMode::None,
        environment_ceiling: EnvironmentPolicy::empty(),
        resource_ceiling: ResourceLimits::bounded_defaults(),
        brokered_writeback: false,
        normalized_action_digest: None,
        expires_at: now + time::Duration::hours(2),
    };
    let grant = GrantScope::new(input.clone(), now, &policy()).unwrap();
    let mut request = request_fixture(now);
    request.session_id = SessionId(session_identity);
    request.tool_name = "workspace.edit".to_owned();
    request.tool_descriptor_digest = input.allowed_tool_family_digest.clone();
    request.risk_classes = input.allowed_risk_classes.clone();
    request.requested_scope = ApprovalScope::Session;
    request.legal_scopes = [ApprovalScope::Once, ApprovalScope::Session]
        .into_iter()
        .collect();
    request.candidate_grant_scope_digest = Some(grant.grant_scope_digest().clone());
    request.candidate_grant_scope_json = Some(grant.to_persistence_json().unwrap());
    request.summary = zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
        &request.tool_name,
        &request.execution_plan_digest,
        Some(&grant),
    )
    .unwrap();
    (request, input)
}

#[tokio::test]
async fn reusable_request_binding_rejects_read_presentation_for_write_authority() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("request-binding.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (mut request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    request.tool_name = "workspace.read".to_owned();
    request.risk_classes = [RiskClass::Read].into_iter().collect();
    request.summary = zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
        &request.tool_name,
        &request.execution_plan_digest,
        None,
    )?;

    assert!(store.create_scoped_request(request).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scoped_approval_requests_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_audit_events_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

fn coverage(input: &GrantScopeInput, presented: SecurityDigest) -> GrantCoverageRequest {
    GrantCoverageRequest {
        presented_grant_scope_digest: presented,
        schema_revision: input.schema_revision,
        policy_revision: input.policy_revision.clone(),
        scope: input.scope,
        session_id: input.session_id.clone(),
        workspace_id: input.workspace_id.clone(),
        allowed_tool_family: input.allowed_tool_family.clone(),
        allowed_tool_family_digest: input.allowed_tool_family_digest.clone(),
        process_operation: input.process_operation,
        process_executable: input.process_executable.clone(),
        process_contract_digest: input.process_contract_digest.clone(),
        risk_classes: input.allowed_risk_classes.clone(),
        resolved_decision: input.approval_ceiling,
        backend: input.backend,
        backend_trust_revision: input.backend_trust_revision.clone(),
        authorization_root: input.authorization_root.clone(),
        requested_mounts: input.mount_ceiling.clone(),
        network: input.network_ceiling,
        environment: input.environment_ceiling.clone(),
        resources: input.resource_ceiling.clone(),
        brokered_writeback: input.brokered_writeback,
        normalized_action_digest: input.normalized_action_digest.clone(),
    }
}

#[tokio::test]
async fn request_create_is_exactly_idempotent_and_conflicts_on_changed_binding() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("request-create.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let request = request_fixture(time::OffsetDateTime::UNIX_EPOCH);

    let (first, second) = tokio::join!(
        store.create_scoped_request(request.clone()),
        store.create_scoped_request(request.clone())
    );
    let outcomes = [first?, second?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, CreateScopedApprovalOutcome::Created(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, CreateScopedApprovalOutcome::Duplicate(_)))
            .count(),
        1
    );
    let mut changed = request;
    changed.tool_name = "workspace.write".to_owned();
    changed.summary = zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
        &changed.tool_name,
        &changed.execution_plan_digest,
        None,
    )?;
    assert!(matches!(
        store.create_scoped_request(changed).await?,
        CreateScopedApprovalOutcome::Conflict
    ));
    let event_count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM approval_audit_events_v1")
        .fetch_one(&pool)
        .await?;
    assert_eq!(event_count, 1);
    Ok(())
}

#[tokio::test]
async fn request_creation_rejects_illegal_or_substituted_reusable_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("request-scope.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (mut fallback, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    fallback.legal_scopes = [ApprovalScope::Once].into_iter().collect();
    assert!(store.create_scoped_request(fallback).await.is_err());

    let (mut unavailable, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    unavailable.turn_id = "turn-unavailable".to_owned();
    unavailable.tool_call_id = "call-unavailable".to_owned();
    unavailable.legal_scopes = [ApprovalScope::ExactRule].into_iter().collect();
    assert!(store.create_scoped_request(unavailable).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scoped_approval_requests_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn request_terminal_transition_is_cas_idempotent_and_consumption_stays_private() -> Result<()>
{
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("request-transition.db").display()
    );
    let _pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let request = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    let stale = TransitionScopedRequestCommand {
        request_id: request.request_id.clone(),
        expected_state: ApprovalRequestLifecycle::Pending,
        expected_updated_at: request.updated_at,
        next_state: ApprovalRequestLifecycle::Stale,
        reason_code: "approval.policy_changed".to_owned(),
        now: request.created_at + time::Duration::seconds(1),
    };
    assert!(matches!(
        store.transition_scoped_request(stale.clone()).await?,
        TransitionScopedRequestOutcome::Transitioned(_)
    ));
    assert!(matches!(
        store.transition_scoped_request(stale).await?,
        TransitionScopedRequestOutcome::AlreadyApplied(_)
    ));

    let mut approved = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    approved.turn_id = "turn-consume".to_owned();
    approved.tool_call_id = "call-consume".to_owned();
    store.create_scoped_request(approved.clone()).await?;
    let resolved = store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: approved.request_id.clone(),
            expected_updated_at: approved.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: approved.requested_scope,
            actor: "operator-a".to_owned(),
            note: "approved once".to_owned(),
            ttl_policy: policy(),
            now: approved.created_at + time::Duration::seconds(1),
        })
        .await?;
    let DecideScopedApprovalOutcome::Resolved(resolved) = resolved else {
        panic!("once approval must resolve")
    };
    assert!(matches!(
        store
            .transition_scoped_request(TransitionScopedRequestCommand {
                request_id: resolved.request_id,
                expected_state: ApprovalRequestLifecycle::Approved,
                expected_updated_at: resolved.updated_at,
                next_state: ApprovalRequestLifecycle::Consumed,
                reason_code: "approval.consume".to_owned(),
                now: resolved.updated_at + time::Duration::seconds(1),
            })
            .await?,
        TransitionScopedRequestOutcome::IllegalTransition
    ));
    Ok(())
}

#[tokio::test]
async fn request_approve_deny_race_resolves_once_and_expiry_boundary_fails_closed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("request-decision.db").display()
    );
    let _pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let request = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    let approve = DecideScopedApprovalCommand {
        trust_binding: None,
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: request.updated_at,
        decision: ApprovalDecision::Approve,
        selected_scope: request.requested_scope,
        actor: "operator-a".to_owned(),
        note: "approved".to_owned(),
        ttl_policy: policy(),
        now: request.created_at + time::Duration::seconds(1),
    };
    let deny = DecideScopedApprovalCommand {
        trust_binding: None,
        trusted_actor: None,
        decision: ApprovalDecision::Deny,
        actor: "operator-b".to_owned(),
        note: "denied".to_owned(),
        ..approve.clone()
    };
    let (first, second) = tokio::join!(
        store.decide_scoped_request(approve),
        store.decide_scoped_request(deny)
    );
    let outcomes = [first?, second?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, DecideScopedApprovalOutcome::Resolved(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, DecideScopedApprovalOutcome::AlreadyResolved(_)))
            .count(),
        1
    );

    let mut expiring = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    expiring.turn_id = "turn-2".to_owned();
    expiring.tool_call_id = "call-2".to_owned();
    store.create_scoped_request(expiring.clone()).await?;
    let outcome = store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: expiring.request_id,
            expected_updated_at: expiring.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: expiring.requested_scope,
            actor: "operator-a".to_owned(),
            note: "too late".to_owned(),
            ttl_policy: policy(),
            now: expiring.expires_at,
        })
        .await?;
    assert!(matches!(outcome, DecideScopedApprovalOutcome::Expired(_)));
    Ok(())
}

#[tokio::test]
async fn grant_lookup_enforces_structured_coverage_shortened_ttl_and_revocation() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("grant-lookup.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (request, input) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id,
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: request.requested_scope,
            actor: "operator-a".to_owned(),
            note: "approve safe edits".to_owned(),
            ttl_policy: policy(),
            now: request.created_at + time::Duration::seconds(1),
        })
        .await?;
    let grant_id = sqlx::query_scalar::<_, String>("SELECT grant_id FROM approval_grants_v1")
        .fetch_one(&pool)
        .await?;
    let scope_digest = sqlx::query_scalar::<_, String>(
        "SELECT grant_scope_digest FROM approval_grants_v1 WHERE grant_id=?",
    )
    .bind(&grant_id)
    .fetch_one(&pool)
    .await?;
    let scope_digest = SecurityDigest::parse(scope_digest)?;
    let query = ReusableGrantQuery {
        grant_scope_digest: scope_digest.clone(),
        coverage: coverage(&input, scope_digest.clone()),
        ttl_policy: policy(),
        now: time::OffsetDateTime::UNIX_EPOCH + time::Duration::minutes(1),
    };
    assert!(matches!(
        store.find_reusable_grant(query.clone()).await?,
        ReusableGrantOutcome::Covered(_)
    ));

    let mut widened = query.clone();
    widened.coverage.risk_classes.insert(RiskClass::Network);
    assert!(matches!(
        store.find_reusable_grant(widened).await?,
        ReusableGrantOutcome::AuthorityWidening
    ));
    let grant_id = zen_agent_domain::ApprovalGrantId::parse(&grant_id)?;
    let revoke = RevokeGrantCommand {
        grant_id,
        expected_updated_at: request.created_at + time::Duration::seconds(1),
        actor: "operator-a".to_owned(),
        note: "no longer needed".to_owned(),
        now: request.created_at + time::Duration::minutes(2),
    };
    assert!(matches!(
        store.revoke_grant(revoke.clone()).await?,
        GrantRevocationOutcome::Revoked(_)
    ));
    assert!(matches!(
        store.revoke_grant(revoke).await?,
        GrantRevocationOutcome::AlreadyRevoked(_)
    ));
    assert!(matches!(
        store.find_reusable_grant(query).await?,
        ReusableGrantOutcome::Revoked
    ));
    Ok(())
}

#[tokio::test]
async fn grant_shortened_ttl_expires_previously_valid_row() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("grant-short-ttl.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (request, input) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id,
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: request.requested_scope,
            actor: "operator-a".to_owned(),
            note: "approve safe edits".to_owned(),
            ttl_policy: policy(),
            now: request.created_at + time::Duration::seconds(1),
        })
        .await?;
    let digest = SecurityDigest::parse(
        sqlx::query_scalar::<_, String>("SELECT grant_scope_digest FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
    )?;
    let shortened = ReusableGrantQuery {
        grant_scope_digest: digest.clone(),
        coverage: coverage(&input, digest),
        ttl_policy: ApprovalTtlPolicy::new(600, 3600, 86_400)?,
        now: request.created_at + time::Duration::minutes(1),
    };
    assert!(matches!(
        store.find_reusable_grant(shortened).await?,
        ReusableGrantOutcome::Expired
    ));
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT grant_state FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        "EXPIRED"
    );
    Ok(())
}

#[tokio::test]
async fn legacy_authority_paths_fail_closed_when_v0200_epoch_is_active() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("legacy-fence.db").display());
    let legacy = SqliteRuntimeStateStore::connect(&url).await?;
    let pool = raw_pool(&url).await?;
    let session_id = SessionId(uuid::Uuid::new_v4());
    let task_id = TaskId(uuid::Uuid::new_v4());
    sqlx::query("INSERT INTO sessions(session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'IDLE', ?, ?)")
        .bind(session_id.0.to_string())
        .bind(UserId::local_single_user().0.to_string())
        .bind("1970-01-01T00:00:00Z")
        .bind("1970-01-01T00:00:00Z")
        .execute(&pool)
        .await?;
    sqlx::query("INSERT INTO tasks(task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'test', 'WAITING_APPROVAL', ?, ?)")
        .bind(task_id.0.to_string())
        .bind(session_id.0.to_string())
        .bind("1970-01-01T00:00:00Z")
        .bind("1970-01-01T00:00:00Z")
        .execute(&pool)
        .await?;
    let approval = ApprovalRequestRecord {
        approval_request_id: ApprovalRequestId(uuid::Uuid::new_v4()),
        task_id: task_id.clone(),
        session_id: session_id.clone(),
        tool_call_id: "legacy-call".to_owned(),
        source: ApprovalSource::ExistingClient,
        expires_at: None,
        requested_action: "legacy action".to_owned(),
        reason: "legacy reason".to_owned(),
        safety_context: None,
        approval_pattern_key: None,
        operator_explanation: None,
        approval_state: ApprovalRequestState::Approved,
        resolution_note: Some("approved".to_owned()),
        created_at: time::OffsetDateTime::UNIX_EPOCH,
        updated_at: time::OffsetDateTime::UNIX_EPOCH,
        resolved_at: Some(time::OffsetDateTime::UNIX_EPOCH),
    };
    legacy.create_approval_request(approval.clone()).await?;
    let remembered = RememberedApprovalDecision {
        remembered_approval_id: uuid::Uuid::new_v4().to_string(),
        profile_id: "local".to_owned(),
        pattern_key: "legacy-pattern".to_owned(),
        decision: "APPROVED".to_owned(),
        note: "legacy approval".to_owned(),
        created_at: time::OffsetDateTime::UNIX_EPOCH,
    };
    legacy
        .remember_approval_decision(remembered.clone())
        .await?;

    drop(legacy);
    pool.close().await;
    let outcome = migrate_approval_authority_v0200(&configured_path(&url)?).await?;
    let legacy =
        SqliteRuntimeStateStore::connect(&format!("sqlite://{}", outcome.database_path.display()))
            .await?;

    assert_eq!(
        legacy
            .get_approval_request(&approval.approval_request_id)
            .await?
            .map(|record| record.approval_request_id),
        Some(approval.approval_request_id.clone())
    );
    assert_eq!(
        legacy
            .get_latest_approval_for_task(&task_id)
            .await?
            .map(|record| record.approval_request_id),
        Some(approval.approval_request_id.clone())
    );
    assert_eq!(
        legacy
            .get_latest_approval_for_session(&session_id)
            .await?
            .map(|record| record.approval_request_id),
        Some(approval.approval_request_id.clone())
    );
    assert!(legacy
        .list_expired_pending_approvals(time::OffsetDateTime::UNIX_EPOCH, 10)
        .await?
        .is_empty());
    assert!(legacy
        .list_fail_closed_denied_approvals_needing_completion(10)
        .await?
        .is_empty());
    assert!(legacy
        .find_remembered_approval_decision("local", "legacy-pattern")
        .await?
        .is_empty());
    assert!(legacy
        .list_remembered_approval_decisions("local")
        .await?
        .is_empty());
    assert!(
        !legacy
            .revoke_remembered_approval_decision("local", &remembered.remembered_approval_id)
            .await?
    );
    let binding = McpApprovalBindingDigest::parse(format!("sha256:{}", "e".repeat(64)))?;
    assert_eq!(
        legacy
            .consume_mcp_approval_if_pending(
                &approval.approval_request_id,
                &binding,
                time::OffsetDateTime::UNIX_EPOCH,
            )
            .await?,
        McpApprovalConsumeOutcome::NotEligible
    );
    for error in [
        legacy
            .create_approval_request(approval.clone())
            .await
            .unwrap_err(),
        legacy
            .update_approval_request(approval.clone())
            .await
            .unwrap_err(),
        legacy
            .resolve_pending_approval(
                &approval.approval_request_id,
                ApprovalRequestState::Denied,
                "deny",
                time::OffsetDateTime::UNIX_EPOCH,
            )
            .await
            .unwrap_err(),
        legacy
            .remember_approval_decision(remembered)
            .await
            .unwrap_err(),
    ] {
        assert_eq!(error.to_string(), "approval.legacy_authority_inactive");
    }
    Ok(())
}

#[tokio::test]
async fn legacy_metadata_footprints_never_reactivate_legacy_authority() -> Result<()> {
    for (case, metadata_sql) in [
        (
            "empty",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER, schema_revision INTEGER, runtime_epoch TEXT, migration_state TEXT)",
        ),
        (
            "future_schema",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER, schema_revision INTEGER, runtime_epoch TEXT, migration_state TEXT); INSERT INTO approval_authority_metadata_v1 VALUES (1, 2, 'v0.20.0-m3', 'ACTIVE')",
        ),
        (
            "unknown_epoch",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER, schema_revision INTEGER, runtime_epoch TEXT, migration_state TEXT); INSERT INTO approval_authority_metadata_v1 VALUES (1, 1, 'v0.20.0-unknown', 'ACTIVE')",
        ),
        (
            "partial",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER, schema_revision INTEGER, runtime_epoch TEXT, migration_state TEXT); INSERT INTO approval_authority_metadata_v1 VALUES (1, 1, 'v0.20.0-m3', 'PARTIAL')",
        ),
        (
            "missing_columns",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER)",
        ),
        (
            "duplicate_invalid",
            "CREATE TABLE approval_authority_metadata_v1(singleton INTEGER, schema_revision INTEGER, runtime_epoch TEXT, migration_state TEXT); INSERT INTO approval_authority_metadata_v1 VALUES (1, 2, 'future-a', 'PARTIAL'); INSERT INTO approval_authority_metadata_v1 VALUES (1, 3, 'future-b', 'PARTIAL')",
        ),
    ] {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path().join(format!("legacy-metadata-{case}.db")).display()
        );
        let legacy = SqliteRuntimeStateStore::connect(&url).await?;
        let pool = raw_pool(&url).await?;
        let session_id = SessionId(uuid::Uuid::new_v4());
        let task_id = TaskId(uuid::Uuid::new_v4());
        sqlx::query("INSERT INTO sessions(session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'IDLE', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z')")
            .bind(session_id.0.to_string())
            .bind(UserId::local_single_user().0.to_string())
            .execute(&pool)
            .await?;
        sqlx::query("INSERT INTO tasks(task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'test', 'WAITING_APPROVAL', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z')")
            .bind(task_id.0.to_string())
            .bind(session_id.0.to_string())
            .execute(&pool)
            .await?;
        let approval = ApprovalRequestRecord {
            approval_request_id: ApprovalRequestId(uuid::Uuid::new_v4()),
            task_id,
            session_id,
            tool_call_id: "legacy-call".to_owned(),
            source: ApprovalSource::ExistingClient,
            expires_at: None,
            requested_action: "legacy mutation".to_owned(),
            reason: "legacy reason".to_owned(),
            safety_context: None,
            approval_pattern_key: None,
            operator_explanation: None,
            approval_state: ApprovalRequestState::Approved,
            resolution_note: Some("approved".to_owned()),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
            updated_at: time::OffsetDateTime::UNIX_EPOCH,
            resolved_at: Some(time::OffsetDateTime::UNIX_EPOCH),
        };
        legacy.create_approval_request(approval.clone()).await?;
        let remembered = RememberedApprovalDecision {
            remembered_approval_id: uuid::Uuid::new_v4().to_string(),
            profile_id: "local".to_owned(),
            pattern_key: "legacy-pattern".to_owned(),
            decision: "APPROVED".to_owned(),
            note: "legacy approval".to_owned(),
            created_at: time::OffsetDateTime::UNIX_EPOCH,
        };
        legacy.remember_approval_decision(remembered).await?;
        let binding = McpApprovalBindingDigest::parse(format!("sha256:{}", "e".repeat(64)))?;
        sqlx::query("UPDATE approval_requests SET mcp_mutation=1, mcp_approval_binding_digest=?, mcp_approval_expires_at='2100-01-01T00:00:00Z' WHERE approval_request_id=?")
            .bind(binding.as_str())
            .bind(approval.approval_request_id.0.to_string())
            .execute(&pool)
            .await?;
        for statement in metadata_sql.split(';').map(str::trim).filter(|sql| !sql.is_empty()) {
            sqlx::query(statement).execute(&pool).await?;
        }

        if let Ok(rows) = legacy
            .find_remembered_approval_decision("local", "legacy-pattern")
            .await
        {
            assert!(rows.is_empty(), "remembered authority active for {case}");
        }
        if let Ok(outcome) = legacy
            .consume_mcp_approval_if_pending(
                &approval.approval_request_id,
                &binding,
                time::OffsetDateTime::UNIX_EPOCH,
            )
            .await
        {
            assert_eq!(
                outcome,
                McpApprovalConsumeOutcome::NotEligible,
                "MCP authority active for {case}"
            );
        }
    }
    Ok(())
}

async fn approve_once(
    store: &SqliteApprovalAuthorityStore,
    now: time::OffsetDateTime,
) -> Result<ScopedApprovalRequestRecord> {
    let request = request_fixture(now);
    store.create_scoped_request(request.clone()).await?;
    let outcome = store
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
        .await?;
    let DecideScopedApprovalOutcome::Resolved(record) = outcome else {
        anyhow::bail!("once request was not approved")
    };
    Ok(record)
}

async fn approve_reusable(
    store: &SqliteApprovalAuthorityStore,
    pool: &SqlitePool,
) -> Result<(
    ScopedApprovalRequestRecord,
    zen_agent_domain::ApprovalGrantId,
    SecurityDigest,
)> {
    let (request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    let approved = match store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id,
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: request.requested_scope,
            actor: "operator-a".to_owned(),
            note: "approve reusable".to_owned(),
            ttl_policy: policy(),
            now: request.created_at + time::Duration::seconds(1),
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(record) => record,
        _ => anyhow::bail!("reusable request was not approved"),
    };
    let row = sqlx::query(
        "SELECT grant_id, grant_scope_digest FROM approval_grants_v1 WHERE source_request_id=?",
    )
    .bind(approved.request_id.to_string())
    .fetch_one(pool)
    .await?;
    Ok((
        approved,
        zen_agent_domain::ApprovalGrantId::parse(row.get::<&str, _>("grant_id"))?,
        SecurityDigest::parse(row.get::<String, _>("grant_scope_digest"))?,
    ))
}

fn begin_once_command(
    request: &ScopedApprovalRequestRecord,
    plan_digest: SecurityDigest,
) -> BeginExecutionIntentCommand {
    BeginExecutionIntentCommand {
        trusted_actor: None,
        authority: ExecutionAuthority::Once {
            request_id: request.request_id.clone(),
        },
        execution_id: request.requested_execution_id.clone(),
        effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
        execution_plan_digest: plan_digest,
        expected_grant_scope_digest: None,
        reusable_coverage: None,
        lease_nonce: zen_agent_domain::LeaseNonce::parse("0123456789abcdef0123456789abcdef")
            .unwrap(),
        owner_token: zen_agent_domain::LeaseOwnerToken::parse("abcdef0123456789abcdef0123456789")
            .unwrap(),
        expected_breaker_epoch: 0,
        ttl_policy: policy(),
        now: request.updated_at + time::Duration::seconds(1),
    }
}

fn begin_reusable_command(
    request: &ScopedApprovalRequestRecord,
    grant_id: zen_agent_domain::ApprovalGrantId,
    grant_digest: SecurityDigest,
    execution_id: ExecutionIdentity,
    nonce: &str,
) -> BeginExecutionIntentCommand {
    BeginExecutionIntentCommand {
        trusted_actor: None,
        authority: ExecutionAuthority::Reusable {
            request_id: request.request_id.clone(),
            grant_id,
        },
        execution_id,
        effect_kind: zen_agent_domain::ExecutionEffectKind::SandboxProcess,
        execution_plan_digest: request.execution_plan_digest.clone(),
        expected_grant_scope_digest: Some(grant_digest.clone()),
        reusable_coverage: Some({
            let (_, mut input) = reusable_request_fixture(request.created_at);
            input.session_id = Some(request.session_id.0.to_string());
            coverage(&input, grant_digest)
        }),
        lease_nonce: zen_agent_domain::LeaseNonce::parse(nonce).unwrap(),
        owner_token: zen_agent_domain::LeaseOwnerToken::parse("22222222222222222222222222222222")
            .unwrap(),
        expected_breaker_epoch: 0,
        ttl_policy: policy(),
        now: request.updated_at + time::Duration::seconds(1),
    }
}

async fn create_running_once(
    store: &SqliteApprovalAuthorityStore,
) -> Result<zen_agent_domain::ExecutionIntentRecord> {
    let approved = approve_once(store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let intent = match store
        .begin_execution_intent(begin_once_command(
            &approved,
            approved.execution_plan_digest.clone(),
        ))
        .await?
    {
        BeginExecutionIntentOutcome::Created(record) => record,
        _ => anyhow::bail!("intent was not created"),
    };
    let digest = SecurityDigest::parse(
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
    )?;
    let evidence =
        zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(b"{}".to_vec(), &digest)?;
    let prepared = advance_record(
        store,
        &intent,
        zen_agent_domain::ExecutionAuditState::Prepared,
        Some(evidence),
    )
    .await?;
    let starting = advance_record(
        store,
        &prepared,
        zen_agent_domain::ExecutionAuditState::Starting,
        None,
    )
    .await?;
    advance_record(
        store,
        &starting,
        zen_agent_domain::ExecutionAuditState::Running,
        None,
    )
    .await
}

async fn create_prepared_once(
    store: &SqliteApprovalAuthorityStore,
) -> Result<zen_agent_domain::ExecutionIntentRecord> {
    let approved = approve_once(store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let intent = match store
        .begin_execution_intent(begin_once_command(
            &approved,
            approved.execution_plan_digest.clone(),
        ))
        .await?
    {
        BeginExecutionIntentOutcome::Created(record) => record,
        _ => anyhow::bail!("intent was not created"),
    };
    let digest = SecurityDigest::parse(
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
    )?;
    let evidence =
        zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(b"{}".to_vec(), &digest)?;
    advance_record(
        store,
        &intent,
        zen_agent_domain::ExecutionAuditState::Prepared,
        Some(evidence),
    )
    .await
}

async fn advance_record(
    store: &SqliteApprovalAuthorityStore,
    current: &zen_agent_domain::ExecutionIntentRecord,
    next: zen_agent_domain::ExecutionAuditState,
    prepared_evidence: Option<zen_agent_domain::PreparedEvidenceRecord>,
) -> Result<zen_agent_domain::ExecutionIntentRecord> {
    match store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: current.execution_id.clone(),
            expected_state: current.state,
            expected_revision: current.state_revision,
            next_state: next,
            prepared_evidence,
            reason_code: None,
            activation_admission_epoch: (next == zen_agent_domain::ExecutionAuditState::Starting)
                .then_some(0),
            now: current.updated_at + time::Duration::seconds(1),
        })
        .await?
    {
        AdvanceExecutionOutcome::Advanced(record) => Ok(record),
        _ => anyhow::bail!("execution did not advance"),
    }
}

#[tokio::test]
async fn startup_rejects_every_corrupt_execution_audit_prefix() -> Result<()> {
    for corruption in [
        "missing_intent",
        "missing_prepared",
        "sequence_gap",
        "extra_event",
        "illegal_transition",
        "revision_ahead",
        "timestamp_regression",
        "missing_evidence",
        "early_activation",
    ] {
        let dir = tempfile::tempdir()?;
        let url = format!(
            "sqlite://{}",
            dir.path()
                .join(format!("startup-{corruption}.db"))
                .display()
        );
        let pool = authority_pool(&url).await?;
        let store = authority_store(&url).await?;
        verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
        let prepared = create_prepared_once(&store).await?;

        match corruption {
            "missing_intent" => {
                sqlx::query(
                    "DELETE FROM execution_audit_events_v1 WHERE execution_id=? AND sequence_no=0",
                )
                .bind(prepared.execution_id.to_string())
                .execute(&pool)
                .await?;
            }
            "missing_prepared" => {
                sqlx::query(
                    "DELETE FROM execution_audit_events_v1 WHERE execution_id=? AND sequence_no=1",
                )
                .bind(prepared.execution_id.to_string())
                .execute(&pool)
                .await?;
            }
            "sequence_gap" => {
                sqlx::query("UPDATE execution_audit_events_v1 SET sequence_no=2 WHERE execution_id=? AND sequence_no=1")
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
            }
            "extra_event" => {
                sqlx::query("INSERT INTO execution_audit_events_v1(audit_event_id, execution_id, sequence_no, event_kind, redacted_payload_json, recorded_at) VALUES (?, ?, 2, 'STARTING_RECORDED', '{}', '1970-01-01T00:00:04Z')")
                    .bind(uuid::Uuid::new_v4().to_string())
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
            }
            "illegal_transition" => {
                sqlx::query("UPDATE execution_audit_events_v1 SET event_kind='SUCCEEDED' WHERE execution_id=? AND sequence_no=1")
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
            }
            "revision_ahead" => {
                sqlx::query(
                    "UPDATE execution_intents_v1 SET state_revision=2 WHERE execution_id=?",
                )
                .bind(prepared.execution_id.to_string())
                .execute(&pool)
                .await?;
            }
            "timestamp_regression" => {
                sqlx::query("UPDATE execution_audit_events_v1 SET recorded_at='1970-01-01T00:00:00Z' WHERE execution_id=? AND sequence_no=1")
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
            }
            "missing_evidence" => {
                sqlx::query("PRAGMA ignore_check_constraints=ON")
                    .execute(&pool)
                    .await?;
                sqlx::query("UPDATE execution_intents_v1 SET prepared_evidence_bytes=NULL, prepared_evidence_digest=NULL WHERE execution_id=?")
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
                sqlx::query("PRAGMA ignore_check_constraints=OFF")
                    .execute(&pool)
                    .await?;
            }
            "early_activation" => {
                sqlx::query("PRAGMA ignore_check_constraints=ON")
                    .execute(&pool)
                    .await?;
                sqlx::query("UPDATE execution_intents_v1 SET activation_attempted_at='1970-01-01T00:00:04Z' WHERE execution_id=?")
                    .bind(prepared.execution_id.to_string())
                    .execute(&pool)
                    .await?;
                sqlx::query("PRAGMA ignore_check_constraints=OFF")
                    .execute(&pool)
                    .await?;
            }
            _ => unreachable!(),
        }

        let reopened = authority_store(&url).await?;
        assert!(
            matches!(
                reopened
                    .verify_startup_audit_health(0, time::OffsetDateTime::UNIX_EPOCH)
                    .await?,
                BreakerMutationOutcome::Updated(ref snapshot)
                    | BreakerMutationOutcome::AlreadyApplied(ref snapshot)
                    if snapshot.health == zen_agent_domain::AuditBreakerHealth::Open
            ),
            "startup admitted corruption: {corruption}"
        );
        assert!(!matches!(
            reopened
                .check_effect_admission(1, time::OffsetDateTime::UNIX_EPOCH)
                .await?,
            EffectAdmissionOutcome::Admitted { .. }
        ));
        assert!(matches!(
            reopened
                .repair_audit_breaker(RepairAuditBreakerCommand {
                    expected_epoch: 1,
                    actor: "operator-a".to_owned(),
                    note: "must not close corrupt history".to_owned(),
                    now: time::OffsetDateTime::UNIX_EPOCH,
                })
                .await?,
            BreakerMutationOutcome::Conflict(_)
        ));
    }
    Ok(())
}

#[tokio::test]
async fn intent_once_is_atomic_idempotent_and_rolls_back_before_audit_fault() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("intent-once.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let approved = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let command = begin_once_command(&approved, approved.execution_plan_digest.clone());
    assert!(matches!(
        store.begin_execution_intent(command.clone()).await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    assert!(matches!(
        store.begin_execution_intent(command.clone()).await?,
        BeginExecutionIntentOutcome::Duplicate(_)
    ));
    let mut changed = command;
    changed.execution_plan_digest = security_digest('f');
    assert!(matches!(
        store.begin_execution_intent(changed).await?,
        BeginExecutionIntentOutcome::DigestMismatch
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_audit_events_v1")
            .fetch_one(&pool)
            .await?,
        1
    );

    let second = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    install_intent_audit_failure(&pool).await?;
    let fault = begin_once_command(&second, second.execution_plan_digest.clone());
    assert!(store.begin_execution_intent(fault).await.is_err());
    assert_eq!(
        store
            .get_scoped_request(&second.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Approved
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn m5_effect_kind_round_trips_and_upgrades_existing_dev_rows() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("effect-kind.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let approved = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let command = begin_once_command(&approved, approved.execution_plan_digest.clone());
    let execution_id = command.execution_id.clone();
    assert!(matches!(
        store.begin_execution_intent(command).await?,
        BeginExecutionIntentOutcome::Created(ref record)
            if record.effect_kind == ExecutionEffectKind::SandboxProcess
    ));

    drop(store);
    pool.close().await;
    let outcome = migrate_approval_authority_v0200(&configured_path(&url)?).await?;
    let old_pool = raw_pool(&format!("sqlite://{}", outcome.database_path.display())).await?;
    sqlx::query("ALTER TABLE execution_intents_v1 DROP COLUMN effect_kind")
        .execute(&old_pool)
        .await?;
    old_pool.close().await;
    let upgraded = authority_store(&url).await?;
    assert_eq!(
        upgraded
            .get_execution_intent(&execution_id)
            .await?
            .unwrap()
            .effect_kind,
        ExecutionEffectKind::SandboxProcess,
        "pre-M5 dev rows migrate explicitly to the process effect kind",
    );
    verify_closed_admission(&upgraded, time::OffsetDateTime::UNIX_EPOCH).await?;
    let output_approval = approve_once(&upgraded, time::OffsetDateTime::UNIX_EPOCH).await?;
    let mut output = begin_once_command(
        &output_approval,
        output_approval.execution_plan_digest.clone(),
    );
    output.effect_kind = ExecutionEffectKind::BrokeredOutputApply;
    let output_execution_id = output.execution_id.clone();
    assert!(matches!(
        upgraded.begin_execution_intent(output).await?,
        BeginExecutionIntentOutcome::Created(ref record)
            if record.effect_kind == ExecutionEffectKind::BrokeredOutputApply
    ));
    assert_eq!(
        upgraded
            .get_execution_intent(&output_execution_id)
            .await?
            .unwrap()
            .effect_kind,
        ExecutionEffectKind::BrokeredOutputApply
    );
    Ok(())
}

#[tokio::test]
async fn intent_reusable_counts_only_distinct_execution_identities() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("intent-reusable.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (approved, grant_id, grant_digest) = approve_reusable(&store, &pool).await?;
    let command = begin_reusable_command(
        &approved,
        grant_id.clone(),
        grant_digest.clone(),
        ExecutionIdentity::new(),
        "11111111111111111111111111111111",
    );
    let first_execution_id = command.execution_id.clone();
    assert!(matches!(
        store.begin_execution_intent(command.clone()).await?,
        BeginExecutionIntentOutcome::AdmissionDenied(ref snapshot)
            if snapshot.health == zen_agent_domain::AuditBreakerHealth::Unknown
    ));
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    assert!(matches!(
        store.begin_execution_intent(command.clone()).await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    assert!(matches!(
        store.begin_execution_intent(command).await?,
        BeginExecutionIntentOutcome::Duplicate(_)
    ));
    let mut second = begin_reusable_command(
        &approved,
        grant_id,
        grant_digest,
        ExecutionIdentity::new(),
        "33333333333333333333333333333333",
    );
    second.execution_plan_digest = security_digest('9');
    let second_execution_id = second.execution_id.clone();
    assert!(matches!(
        store.begin_execution_intent(second).await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT use_count FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        2
    );
    let mut expected = vec![first_execution_id, second_execution_id];
    expected.sort_by_key(ToString::to_string);
    let actual = store
        .list_recovery_candidates(256)
        .await?
        .into_iter()
        .map(|record| record.execution_id)
        .collect::<Vec<_>>();
    assert_eq!(actual, expected);
    Ok(())
}

#[tokio::test]
async fn intent_rechecks_revocation_and_expiry_before_insert() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!(
        "sqlite://{}",
        dir.path().join("intent-recheck.db").display()
    );
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let (approved, grant_id, grant_digest) = approve_reusable(&store, &pool).await?;
    store
        .revoke_grant(RevokeGrantCommand {
            grant_id: grant_id.clone(),
            expected_updated_at: approved.updated_at,
            actor: "operator-a".to_owned(),
            note: "revoke before use".to_owned(),
            now: approved.updated_at + time::Duration::seconds(1),
        })
        .await?;
    let revoked = begin_reusable_command(
        &approved,
        grant_id,
        grant_digest,
        ExecutionIdentity::new(),
        "44444444444444444444444444444444",
    );
    assert!(matches!(
        store.begin_execution_intent(revoked).await?,
        BeginExecutionIntentOutcome::Revoked
    ));

    let (approved, grant_id, grant_digest) = approve_reusable(&store, &pool).await?;
    let mut expired = begin_reusable_command(
        &approved,
        grant_id,
        grant_digest,
        ExecutionIdentity::new(),
        "55555555555555555555555555555555",
    );
    expired.now = approved.created_at + time::Duration::hours(3);
    assert!(matches!(
        store.begin_execution_intent(expired).await?,
        BeginExecutionIntentOutcome::Expired
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn lifecycle_persists_prepared_starting_running_terminal_and_recovery_state() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("lifecycle.db").display());
    let _pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let approved = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let intent = match store
        .begin_execution_intent(begin_once_command(
            &approved,
            approved.execution_plan_digest.clone(),
        ))
        .await?
    {
        BeginExecutionIntentOutcome::Created(intent) => intent,
        _ => anyhow::bail!("intent was not created"),
    };
    let evidence_digest = SecurityDigest::parse(
        "sha256:44136fa355b3678a1146ad16f7e8649e94fb4fc21fe77e8310c060f61caaff8a",
    )?;
    let evidence = zen_agent_domain::PreparedEvidenceRecord::from_persisted_parts(
        b"{}".to_vec(),
        &evidence_digest,
    )?;
    let prepared = match store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: intent.execution_id.clone(),
            expected_state: zen_agent_domain::ExecutionAuditState::Intent,
            expected_revision: intent.state_revision,
            next_state: zen_agent_domain::ExecutionAuditState::Prepared,
            prepared_evidence: Some(evidence),
            reason_code: None,
            activation_admission_epoch: None,
            now: intent.updated_at + time::Duration::seconds(1),
        })
        .await?
    {
        AdvanceExecutionOutcome::Advanced(record) => record,
        _ => anyhow::bail!("intent was not prepared"),
    };
    let starting_command = AdvanceExecutionCommand {
        execution_id: prepared.execution_id.clone(),
        expected_state: zen_agent_domain::ExecutionAuditState::Prepared,
        expected_revision: prepared.state_revision,
        next_state: zen_agent_domain::ExecutionAuditState::Starting,
        prepared_evidence: None,
        reason_code: None,
        activation_admission_epoch: Some(0),
        now: prepared.updated_at + time::Duration::seconds(1),
    };
    let starting = match store.advance_execution(starting_command.clone()).await? {
        AdvanceExecutionOutcome::Advanced(record) => record,
        _ => anyhow::bail!("prepared intent was not marked starting"),
    };
    assert_eq!(starting.activation_attempted_at, Some(starting_command.now));
    assert!(matches!(
        store.advance_execution(starting_command).await?,
        AdvanceExecutionOutcome::AlreadyApplied(_)
    ));
    let recovery = store.list_recovery_candidates(256).await?;
    assert_eq!(recovery.len(), 1);
    assert_eq!(recovery[0].execution_id, starting.execution_id);
    assert!(store.list_recovery_candidates(0).await.is_err());

    let running = match store
        .advance_execution(AdvanceExecutionCommand {
            execution_id: starting.execution_id.clone(),
            expected_state: zen_agent_domain::ExecutionAuditState::Starting,
            expected_revision: starting.state_revision,
            next_state: zen_agent_domain::ExecutionAuditState::Running,
            prepared_evidence: None,
            reason_code: None,
            activation_admission_epoch: None,
            now: starting.updated_at + time::Duration::seconds(1),
        })
        .await?
    {
        AdvanceExecutionOutcome::Advanced(record) => record,
        _ => anyhow::bail!("starting intent was not marked running"),
    };
    let terminal_command = AdvanceExecutionCommand {
        execution_id: running.execution_id.clone(),
        expected_state: zen_agent_domain::ExecutionAuditState::Running,
        expected_revision: running.state_revision,
        next_state: zen_agent_domain::ExecutionAuditState::Succeeded,
        prepared_evidence: None,
        reason_code: None,
        activation_admission_epoch: None,
        now: running.updated_at + time::Duration::seconds(1),
    };
    let succeeded = match store.advance_execution(terminal_command.clone()).await? {
        AdvanceExecutionOutcome::Advanced(record) => record,
        _ => anyhow::bail!("running intent was not completed"),
    };
    assert!(matches!(
        store.advance_execution(terminal_command).await?,
        AdvanceExecutionOutcome::AlreadyApplied(_)
    ));
    assert!(matches!(
        store
            .advance_execution(AdvanceExecutionCommand {
                execution_id: succeeded.execution_id,
                expected_state: zen_agent_domain::ExecutionAuditState::Succeeded,
                expected_revision: succeeded.state_revision,
                next_state: zen_agent_domain::ExecutionAuditState::Failed,
                prepared_evidence: None,
                reason_code: Some("execution.late_failure".to_owned()),
                activation_admission_epoch: None,
                now: succeeded.updated_at + time::Duration::seconds(1),
            })
            .await?,
        AdvanceExecutionOutcome::IllegalTransition
    ));
    assert!(store.list_recovery_candidates(256).await?.is_empty());
    Ok(())
}

#[tokio::test]
async fn schema_is_separate_fenced_and_uses_exact_tables_and_pragmas() -> Result<()> {
    let legacy_dir = tempfile::tempdir()?;
    let legacy_url = format!("sqlite://{}", legacy_dir.path().join("legacy.db").display());
    let _legacy = SqliteRuntimeStateStore::connect(&legacy_url).await?;
    let legacy_pool = raw_pool(&legacy_url).await?;
    let absent: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='approval_authority_metadata_v1'",
    )
    .fetch_one(&legacy_pool)
    .await?;
    assert_eq!(absent, 0, "legacy connect must not install v0.20 authority");

    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("authority.db").display());
    let pool = authority_pool(&url).await?;
    let _store = authority_store(&url).await?;

    let table_rows = sqlx::query(
        "SELECT name FROM sqlite_master WHERE type='table' AND name LIKE '%_v1' ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    let tables = table_rows
        .iter()
        .map(|row| row.get::<String, _>("name"))
        .collect::<Vec<_>>();
    assert_eq!(
        tables,
        vec![
            "approval_audit_events_v1",
            "approval_authority_metadata_v1",
            "approval_grants_v1",
            "audit_breaker_incidents_v1",
            "effect_audit_breaker_v1",
            "execution_audit_events_v1",
            "execution_intents_v1",
            "legacy_remembered_approval_audit_v1",
            "pending_output_bindings_v1",
            "program_runs_v1",
            "scoped_approval_requests_v1",
            "scoped_process_continuations_v1",
        ]
    );
    for (table, expected) in [
        (
            "approval_authority_metadata_v1",
            "singleton schema_revision runtime_epoch migration_state upgraded_at",
        ),
        (
            "scoped_approval_requests_v1",
            "request_id requested_execution_id task_id session_id turn_id tool_call_id origin operator_routing_identity tool_name tool_descriptor_digest risk_classes_json reason_codes_json redacted_summary_json backend_kind execution_plan_digest candidate_grant_scope_digest candidate_grant_scope_json requested_scope legal_scopes_json effective_scope policy_revision lifecycle_state expires_at decision_actor decision_note created_at updated_at trust_binding_json approver_route target_project_id owner_id project_id",
        ),
        (
            "approval_grants_v1",
            "grant_id source_request_id grant_scope_digest canonical_scope_json grant_state use_count expires_at revoked_at revocation_actor revocation_note created_at updated_at",
        ),
        (
            "approval_audit_events_v1",
            "audit_event_id request_id sequence_no event_kind redacted_payload_json recorded_at",
        ),
        (
            "execution_intents_v1",
            "execution_id effect_kind request_id grant_id execution_plan_digest grant_scope_digest lifecycle_state state_revision lease_nonce owner_token_secret prepared_evidence_bytes prepared_evidence_digest activation_attempted_at final_reason_code created_at updated_at",
        ),
        (
            "execution_audit_events_v1",
            "audit_event_id execution_id sequence_no event_kind redacted_payload_json recorded_at",
        ),
        (
            "effect_audit_breaker_v1",
            "singleton breaker_state epoch reason_code updated_at",
        ),
        (
            "audit_breaker_incidents_v1",
            "incident_id execution_id attempted_terminal_state reason_code incident_state created_at resolved_at resolution_actor resolution_note",
        ),
        (
            "legacy_remembered_approval_audit_v1",
            "legacy_record_id profile_id source_identity_digest source_decision migration_state source_created_at migrated_at",
        ),
        (
            "pending_output_bindings_v1",
            "request_id workspace_id workspace_root session_id task_id process_tool_call_id provider_tool_call_id completion_mode source_execution_id candidate_digest opaque_locator service_root_authority_digest backend_generation max_entries max_total_bytes evidence_digest expires_at",
        ),
        (
            "program_runs_v1",
            "run_id workspace_id session_id task_id program_id registry_digest subcommand classification argv_json argv_digest intent_id recovery_of state outcome exit_code elapsed_ms link_json handle_id artifact_refs_json started_at finished_at",
        ),
        (
            "scoped_process_continuations_v1",
            "request_id session_id turn_id continuation_json created_at",
        ),
    ] {
        let rows = sqlx::query(&format!("PRAGMA table_info({table})"))
            .fetch_all(&pool)
            .await?;
        let actual = rows
            .iter()
            .map(|row| row.get::<String, _>("name"))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected.split_whitespace().collect::<Vec<_>>(), "{table}");
    }
    assert_eq!(
        sqlx::query_scalar::<_, i64>("PRAGMA foreign_keys")
            .fetch_one(&pool)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("PRAGMA journal_mode")
            .fetch_one(&pool)
            .await?
            .to_ascii_lowercase(),
        "wal"
    );

    let indexes = sqlx::query_scalar::<_, String>(
        "SELECT name FROM sqlite_master WHERE type='index' AND (name LIKE 'ix_%' OR name LIKE 'ux_%') ORDER BY name",
    )
    .fetch_all(&pool)
    .await?;
    for expected in [
        "ix_approval_grants_v1_active_digest_expiry",
        "ix_audit_breaker_incidents_v1_unresolved",
        "ix_execution_intents_v1_recovery",
        "ix_scoped_approval_requests_v1_state_expiry",
        "ux_scoped_approval_requests_v1_call",
    ] {
        assert!(
            indexes.iter().any(|name| name == expected),
            "missing {expected}"
        );
    }
    // These added columns carry authorization bindings, not incidental layout.
    let request_id = "550e8400-e29b-41d4-a716-446655440001";
    insert_request(&pool, request_id).await?;
    let row = sqlx::query("SELECT approver_route,target_project_id,owner_id,project_id FROM scoped_approval_requests_v1 WHERE request_id=?")
        .bind(request_id).fetch_one(&pool).await?;
    assert_eq!(row.get::<String, _>("approver_route"), "self");
    for column in ["target_project_id", "owner_id", "project_id"] {
        assert!(
            row.get::<Option<String>, _>(column).is_none(),
            "unbound {column} must not be guessed"
        );
    }
    for update in [
        "UPDATE scoped_approval_requests_v1 SET approver_route='project_maintainer' WHERE request_id=?",
        "UPDATE scoped_approval_requests_v1 SET target_project_id='550e8400-e29b-41d4-a716-446655440002' WHERE request_id=?",
    ] {
        let error = sqlx::query(update).bind(request_id).execute(&pool).await.unwrap_err();
        assert!(error.to_string().contains("approval.route_immutable"), "{error}");
    }
    Ok(())
}

async fn insert_request(pool: &SqlitePool, request_id: &str) -> Result<()> {
    let summary = zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
        "workspace.read",
        &security_digest('b'),
        None,
    )?;
    sqlx::query(
        r#"INSERT INTO scoped_approval_requests_v1(
            request_id, requested_execution_id, task_id, session_id, turn_id, tool_call_id,
            origin, operator_routing_identity, tool_name, tool_descriptor_digest,
            risk_classes_json, reason_codes_json, redacted_summary_json, backend_kind,
            execution_plan_digest, candidate_grant_scope_digest, candidate_grant_scope_json,
            requested_scope, legal_scopes_json, effective_scope, policy_revision,
            lifecycle_state, expires_at, decision_actor, decision_note, created_at, updated_at
        ) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, NULL, NULL, ?, ?, NULL, ?, ?, ?, NULL, NULL, ?, ?)"#,
    )
    .bind(request_id)
    .bind("550e8400-e29b-41d4-a716-446655440010")
    .bind("550e8400-e29b-41d4-a716-446655440011")
    .bind("550e8400-e29b-41d4-a716-446655440012")
    .bind("turn-1")
    .bind("call-1")
    .bind("LOCAL_INTERACTIVE")
    .bind("local-user")
    .bind("workspace.read")
    .bind(format!("sha256:{}", "a".repeat(64)))
    .bind(r#"["read"]"#)
    .bind(r#"["approval.required"]"#)
    .bind(serde_json::to_string(&summary)?)
    .bind("BROKERED_IN_PROCESS")
    .bind(format!("sha256:{}", "b".repeat(64)))
    .bind("ONCE")
    .bind(r#"["once"]"#)
    .bind("policy-v1")
    .bind("PENDING")
    .bind("1970-01-01T00:10:00Z")
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(pool)
    .await?;
    Ok(())
}

#[tokio::test]
async fn schema_digest_and_prepared_pair_checks_fail_closed() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("checks.db").display());
    let pool = authority_pool(&url).await?;
    let _store = authority_store(&url).await?;

    let bad_digest = sqlx::query(
        "INSERT INTO legacy_remembered_approval_audit_v1(legacy_record_id, source_identity_digest, source_decision, migration_state, source_created_at, migrated_at) VALUES ('legacy-1', 'sha256:abc', 'APPROVED', 'LEGACY_INACTIVE', '1970-01-01T00:00:00Z', '1970-01-01T00:00:00Z')",
    )
    .execute(&pool)
    .await;
    assert!(bad_digest.is_err());

    insert_request(&pool, "550e8400-e29b-41d4-a716-446655440001").await?;
    let mismatched_prepared = sqlx::query(
        r#"INSERT INTO execution_intents_v1(
            execution_id, request_id, execution_plan_digest, lifecycle_state, state_revision,
            lease_nonce, owner_token_secret, prepared_evidence_bytes, prepared_evidence_digest,
            created_at, updated_at
        ) VALUES (?, ?, ?, 'INTENT', 1, ?, ?, X'7B7D', NULL, ?, ?)"#,
    )
    .bind("550e8400-e29b-41d4-a716-446655440020")
    .bind("550e8400-e29b-41d4-a716-446655440001")
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind("0123456789abcdef0123456789abcdef")
    .bind("abcdef0123456789abcdef0123456789")
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(&pool)
    .await;
    assert!(mismatched_prepared.is_err());

    let digest_mismatch = sqlx::query(
        r#"INSERT INTO execution_intents_v1(
            execution_id, request_id, execution_plan_digest, lifecycle_state, state_revision,
            lease_nonce, owner_token_secret, prepared_evidence_bytes, prepared_evidence_digest,
            created_at, updated_at
        ) VALUES (?, ?, ?, 'PREPARED', 1, ?, ?, X'7B7D', ?, ?, ?)"#,
    )
    .bind("550e8400-e29b-41d4-a716-446655440021")
    .bind("550e8400-e29b-41d4-a716-446655440001")
    .bind(format!("sha256:{}", "c".repeat(64)))
    .bind("0123456789abcdef0123456789abcdef")
    .bind("abcdef0123456789abcdef0123456789")
    .bind(format!("sha256:{}", "d".repeat(64)))
    .bind("1970-01-01T00:00:00Z")
    .bind("1970-01-01T00:00:00Z")
    .execute(&pool)
    .await;
    assert!(digest_mismatch.is_ok());
    let store = authority_store(&url).await?;
    assert!(store
        .get_execution_intent(&ExecutionIdentity::parse(
            "550e8400-e29b-41d4-a716-446655440021",
        )?)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn schema_row_mapper_rejects_noncanonical_uuid_unknown_enum_and_time() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("mapper.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    assert!(matches!(
        store
            .check_effect_admission(0, time::OffsetDateTime::UNIX_EPOCH)
            .await?,
        EffectAdmissionOutcome::Unknown(_)
    ));
    let request_id = "550E8400-E29B-41D4-A716-446655440001";
    insert_request(&pool, request_id).await?;
    assert!(ScopedApprovalRequestId::parse(request_id).is_err());
    let positive_id = ScopedApprovalRequestId::parse("550e8400-e29b-41d4-a716-446655440001")?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET request_id=?")
        .bind(positive_id.to_string())
        .execute(&pool)
        .await?;
    assert!(store.get_scoped_request(&positive_id).await?.is_some());

    sqlx::query("PRAGMA ignore_check_constraints=ON")
        .execute(&pool)
        .await?;
    sqlx::query("UPDATE scoped_approval_requests_v1 SET request_id=?, origin='ALIEN'")
        .bind("550e8400-e29b-41d4-a716-446655440001")
        .execute(&pool)
        .await?;
    sqlx::query("PRAGMA ignore_check_constraints=OFF")
        .execute(&pool)
        .await?;
    let canonical_request_id =
        ScopedApprovalRequestId::parse("550e8400-e29b-41d4-a716-446655440001")?;
    assert!(store
        .get_scoped_request(&canonical_request_id)
        .await
        .is_err());

    sqlx::query(
        "UPDATE scoped_approval_requests_v1 SET origin='LOCAL_INTERACTIVE', created_at='yesterday'",
    )
    .execute(&pool)
    .await?;
    assert!(store
        .get_scoped_request(&canonical_request_id)
        .await
        .is_err());

    sqlx::query("UPDATE scoped_approval_requests_v1 SET created_at='1970-01-01T00:00:00Z', risk_classes_json='[bad'")
        .execute(&pool)
        .await?;
    assert!(store
        .get_scoped_request(&canonical_request_id)
        .await
        .is_err());
    Ok(())
}
