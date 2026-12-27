use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration as StdDuration;

use anyhow::{bail, Result};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use tempfile::TempDir;
use time::format_description::well_known::Rfc3339;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{
    migrate_approval_authority_v0200, SqliteApprovalAuthorityStore, SqliteRuntimeStateStore,
};
use zen_agent_domain::{
    ApprovalMode, ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope,
    ApprovalTtlPolicy, BackendGeneration, BackendKind, BrokeredOutputCandidateEvidence,
    ConsumePolicyToolCommand, EnvironmentPolicy, ExecutionEffectKind, ExecutionIdentity,
    ExecutionOrigin, GrantCoverageRequest, GrantScope, GrantScopeInput, LeaseNonce,
    LeaseOwnerToken, MountAccess, MountRule, NetworkMode, PolicyToolReplayInput, ResourceBinding,
    ResourceIdentity, ResourceLimits, RiskClass, SandboxArtifactIdentity, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, ToolCallId, UserId,
    POLICY_TOOL_ONCE_REASON_CODE, POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION,
    POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, BeginExecutionIntentCommand,
    BeginExecutionIntentOutcome, ConsumePolicyToolOutcome, ConsumePromptOutcome,
    CreateScopedApprovalOutcome, DecideScopedApprovalCommand, DecideScopedApprovalOutcome,
    ExecutionAuthority, GrantRevocationOutcome, PendingBrokeredOutputBinding, ReusableGrantOutcome,
    ReusableGrantQuery, RevokeGrantCommand, TransitionScopedRequestCommand,
    TransitionScopedRequestOutcome,
};

struct TestStore {
    temp: TempDir,
    configured: PathBuf,
    database: PathBuf,
    store: SqliteApprovalAuthorityStore,
}

impl TestStore {
    async fn new() -> Result<Self> {
        let temp = TempDir::new()?;
        let configured = temp.path().join("approval.sqlite3");
        let migration = migrate_approval_authority_v0200(&configured).await?;
        let store =
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()).await?;
        Ok(Self {
            temp,
            configured,
            database: migration.database_path,
            store,
        })
    }

    fn root(&self) -> &Path {
        self.temp.path()
    }

    async fn reopen(&self) -> Result<SqliteApprovalAuthorityStore> {
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&self.configured, ttl_policy()).await
    }

    async fn pool(&self) -> Result<SqlitePool> {
        raw_pool(&self.database).await
    }
}

fn ttl_policy() -> ApprovalTtlPolicy {
    ApprovalTtlPolicy::new(600, 28_800, 86_400).unwrap()
}

fn security_digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

async fn raw_pool(database: &Path) -> Result<SqlitePool> {
    let url = format!("sqlite://{}", database.to_string_lossy().replace('\\', "/"));
    let options = SqliteConnectOptions::from_str(&url)?
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(StdDuration::from_secs(30));
    Ok(SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await?)
}

async fn authority_counts(pool: &SqlitePool) -> Result<(i64, i64, i64)> {
    let requests = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM scoped_approval_requests_v1")
        .fetch_one(pool)
        .await?;
    let bindings = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM policy_tool_bindings")
        .fetch_one(pool)
        .await?;
    let audit = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_audit_events_v1")
        .fetch_one(pool)
        .await?;
    Ok((requests, bindings, audit))
}

async fn request_audit_count(pool: &SqlitePool, request_id: &str, kind: &str) -> Result<i64> {
    Ok(sqlx::query_scalar::<_, i64>(
        "SELECT COUNT(*) FROM approval_audit_events_v1 WHERE request_id=? AND event_kind=?",
    )
    .bind(request_id)
    .bind(kind)
    .fetch_one(pool)
    .await?)
}

fn scoped_request_fixture(
    tool_name: &str,
    risk_classes: BTreeSet<RiskClass>,
    reason_codes: BTreeSet<String>,
    created_at: OffsetDateTime,
    expires_at: OffsetDateTime,
) -> ScopedApprovalRequestRecord {
    let call_identity = uuid::Uuid::new_v4();
    ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: ScopedApprovalRequestId::new(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{call_identity}"),
        tool_call_id: uuid::Uuid::new_v4().to_string(),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: tool_name.to_owned(),
        tool_descriptor_digest: security_digest('a'),
        risk_classes,
        reason_codes,
        summary: zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
            tool_name,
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
        expires_at,
        decision_actor: None,
        decision_note: None,
        created_at,
        updated_at: created_at,
    }
}

fn policy_fixture(
    now: OffsetDateTime,
    root: &Path,
) -> (ScopedApprovalRequestRecord, PolicyToolReplayInput) {
    let request = scoped_request_fixture(
        "native.fs.write",
        [RiskClass::WorkspaceWrite].into_iter().collect(),
        [POLICY_TOOL_ONCE_REASON_CODE.to_owned()]
            .into_iter()
            .collect(),
        now,
        now + Duration::minutes(10),
    );
    let binding = PolicyToolReplayInput {
        workspace_id: "workspace-1".to_owned(),
        authorization_root: root.to_path_buf(),
        working_directory: root.join("workspace"),
        sandbox_profile_name: "restricted".to_owned(),
        estimated_tool_units: 1,
        completion_mode: "tool_prompt".to_owned(),
        input_json: r#"{"content":"approved","path":"note.txt"}"#.to_owned(),
        provider_tool_call_id: Some(request.tool_call_id.clone()),
        web_binding_json: None,
        mcp_binding_json: None,
        policy_decision: None,
        mcp_approval_binding_digest: None,
        mcp_grant_binding_digest: None,
        mcp_mutation_scope: None,
        mcp_network_scope: None,
        mcp_risk_class: None,
        mcp_grant_expires_at: None,
        sealed_binding: None,
        continuation: None,
    };
    (request, binding)
}

fn workspace_session_fixture(
    now: OffsetDateTime,
    root: &Path,
) -> Result<(
    ScopedApprovalRequestRecord,
    PolicyToolReplayInput,
    GrantScope,
    GrantCoverageRequest,
)> {
    workspace_session_fixture_for_session(now, root, SessionId(uuid::Uuid::new_v4()))
}

fn workspace_session_fixture_for_session(
    now: OffsetDateTime,
    root: &Path,
    session_id: SessionId,
) -> Result<(
    ScopedApprovalRequestRecord,
    PolicyToolReplayInput,
    GrantScope,
    GrantCoverageRequest,
)> {
    workspace_session_fixture_with_grant_ttl(now, root, session_id, Duration::hours(1))
}

fn workspace_session_fixture_with_grant_ttl(
    now: OffsetDateTime,
    root: &Path,
    session_id: SessionId,
    grant_ttl: Duration,
) -> Result<(
    ScopedApprovalRequestRecord,
    PolicyToolReplayInput,
    GrantScope,
    GrantCoverageRequest,
)> {
    let (mut request, binding) = policy_fixture(now, root);
    request.session_id = session_id;
    let authorization_root = ResourceBinding::new(
        root.to_string_lossy().replace('\\', "/"),
        ResourceIdentity::linux(1, 1, 1, 1, None)?,
    )?;
    let resources = ResourceLimits::new(
        2000,
        4 * 1024 * 1024 * 1024,
        256,
        512 * 1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        1024 * 1024,
        60_000,
        1024 * 1024,
        1024 * 1024,
    )?;
    request.policy_revision = POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION.to_owned();
    let grant = GrantScope::new(
        GrantScopeInput {
            schema_revision: 1,
            policy_revision: request.policy_revision.clone(),
            scope: ApprovalScope::Session,
            session_id: Some(request.session_id.0.to_string()),
            workspace_id: "workspace-1".to_owned(),
            allowed_tool_family: request.tool_name.clone(),
            allowed_tool_family_digest: request.tool_descriptor_digest.clone(),
            process_operation: None,
            process_executable: None,
            process_contract_digest: None,
            allowed_risk_classes: request.risk_classes.clone(),
            approval_ceiling: ApprovalMode::Approve,
            backend: request.backend,
            backend_trust_revision: "personal-workspace-v1".to_owned(),
            authorization_root: authorization_root.clone(),
            mount_ceiling: vec![],
            network_ceiling: NetworkMode::None,
            environment_ceiling: EnvironmentPolicy::empty(),
            resource_ceiling: resources.clone(),
            brokered_writeback: false,
            normalized_action_digest: None,
            expires_at: now + grant_ttl,
        },
        now,
        &ttl_policy(),
    )?;
    request.candidate_grant_scope_json = Some(grant.to_persistence_json()?);
    request.candidate_grant_scope_digest = Some(grant.grant_scope_digest().clone());
    request.requested_scope = ApprovalScope::Session;
    request.legal_scopes = [ApprovalScope::Once, ApprovalScope::Session]
        .into_iter()
        .collect();
    request.reason_codes = [POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE.to_owned()]
        .into_iter()
        .collect();
    request.summary = ApprovalPresentationV1::from_exact_binding(
        &request.tool_name,
        &request.execution_plan_digest,
        Some(&grant),
    )?;
    let coverage = GrantCoverageRequest {
        presented_grant_scope_digest: grant.grant_scope_digest().clone(),
        schema_revision: 1,
        policy_revision: request.policy_revision.clone(),
        scope: ApprovalScope::Session,
        session_id: Some(request.session_id.0.to_string()),
        workspace_id: "workspace-1".to_owned(),
        allowed_tool_family: request.tool_name.clone(),
        allowed_tool_family_digest: request.tool_descriptor_digest.clone(),
        process_operation: None,
        process_executable: None,
        process_contract_digest: None,
        risk_classes: request.risk_classes.clone(),
        resolved_decision: ApprovalMode::Approve,
        backend: request.backend,
        backend_trust_revision: "personal-workspace-v1".to_owned(),
        authorization_root,
        requested_mounts: vec![],
        network: NetworkMode::None,
        environment: EnvironmentPolicy::empty(),
        resources,
        brokered_writeback: false,
        normalized_action_digest: None,
    };
    Ok((request, binding, grant, coverage))
}

fn output_fixture(
    now: OffsetDateTime,
    root: &Path,
) -> (ScopedApprovalRequestRecord, PendingBrokeredOutputBinding) {
    let created_at = now - Duration::minutes(10);
    let expires_at = now - Duration::minutes(1);
    let request = scoped_request_fixture(
        "brokered.output.apply",
        [RiskClass::WorkspaceWrite].into_iter().collect(),
        ["approval.required".to_owned()].into_iter().collect(),
        created_at,
        expires_at,
    );
    let source_execution_id = ExecutionIdentity::new();
    let candidate = BrokeredOutputCandidateEvidence::new(
        source_execution_id.clone(),
        security_digest('e'),
        SandboxArtifactIdentity::parse(format!("docker-output-v1:{source_execution_id}")).unwrap(),
        security_digest('f'),
        BackendGeneration::new(1).unwrap(),
        10,
        4096,
    )
    .unwrap();
    let binding = PendingBrokeredOutputBinding::new(
        request.request_id.clone(),
        candidate,
        "workspace-1".to_owned(),
        root.to_path_buf(),
        request.session_id.clone(),
        request.task_id.clone(),
        ToolCallId(uuid::Uuid::new_v4()),
        Some("provider-call-1".to_owned()),
        "tool_prompt".to_owned(),
        expires_at,
    )
    .unwrap();
    (request, binding)
}

fn reusable_fixture(now: OffsetDateTime) -> (ScopedApprovalRequestRecord, GrantScopeInput) {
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
        expires_at: now + Duration::hours(2),
    };
    let grant = GrantScope::new(input.clone(), now, &ttl_policy()).unwrap();
    let mut request = scoped_request_fixture(
        "workspace.edit",
        [RiskClass::Read, RiskClass::WorkspaceWrite]
            .into_iter()
            .collect(),
        ["approval.required".to_owned()].into_iter().collect(),
        now,
        now + Duration::minutes(10),
    );
    request.session_id = SessionId(session_identity);
    request.tool_descriptor_digest = input.allowed_tool_family_digest.clone();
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

async fn approve(
    store: &SqliteApprovalAuthorityStore,
    request: &ScopedApprovalRequestRecord,
    now: OffsetDateTime,
) -> Result<ScopedApprovalRequestRecord> {
    match store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id.clone(),
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "operator-a".to_owned(),
            note: "only this call".to_owned(),
            ttl_policy: ttl_policy(),
            now,
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(record) => Ok(record),
        other => bail!("approval decision did not resolve: {other:?}"),
    }
}

fn consume_command(
    record: &ScopedApprovalRequestRecord,
    expected_breaker_epoch: u64,
    now: OffsetDateTime,
) -> ConsumePolicyToolCommand {
    ConsumePolicyToolCommand {
        trusted_actor: None,
        request_id: record.request_id.clone(),
        expected_updated_at: record.updated_at,
        expected_breaker_epoch,
        now,
    }
}

async fn observed_state(
    store: &SqliteApprovalAuthorityStore,
    request_id: &ScopedApprovalRequestId,
) -> Result<ScopedApprovalRequestRecord> {
    store
        .get_scoped_request(request_id)
        .await?
        .ok_or_else(|| anyhow::anyhow!("scoped request disappeared"))
}

async fn assert_approved_unchanged(
    store: &SqliteApprovalAuthorityStore,
    approved: &ScopedApprovalRequestRecord,
) -> Result<()> {
    let current = observed_state(store, &approved.request_id).await?;
    assert_eq!(current.state, ApprovalRequestLifecycle::Approved);
    assert_eq!(current.updated_at, approved.updated_at);
    assert_eq!(current.effective_scope, approved.effective_scope);
    assert_eq!(current.decision_actor, approved.decision_actor);
    Ok(())
}

async fn authority_fingerprint(pool: &SqlitePool) -> Result<Vec<String>> {
    let mut fingerprint = Vec::new();
    for (label, query) in [
        (
            "request",
            "SELECT request_id || '|' || lifecycle_state || '|' || COALESCE(effective_scope,'') || '|' || updated_at AS value FROM scoped_approval_requests_v1 ORDER BY request_id",
        ),
        (
            "grant",
            "SELECT grant_id || '|' || grant_state || '|' || use_count || '|' || updated_at AS value FROM approval_grants_v1 ORDER BY grant_id",
        ),
        (
            "intent",
            "SELECT execution_id || '|' || lifecycle_state || '|' || state_revision || '|' || updated_at AS value FROM execution_intents_v1 ORDER BY execution_id",
        ),
        (
            "approval_audit",
            "SELECT request_id || '|' || sequence_no || '|' || event_kind AS value FROM approval_audit_events_v1 ORDER BY request_id, sequence_no",
        ),
        (
            "execution_audit",
            "SELECT execution_id || '|' || sequence_no || '|' || event_kind AS value FROM execution_audit_events_v1 ORDER BY execution_id, sequence_no",
        ),
    ] {
        let rows = sqlx::query(query).fetch_all(pool).await?;
        for row in rows {
            fingerprint.push(format!("{label}:{}", row.get::<String, _>("value")));
        }
    }
    Ok(fingerprint)
}

#[tokio::test]
async fn create_request_and_binding_roll_back_together() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (request, binding) = policy_fixture(now, harness.root());
    let created = harness
        .store
        .create_policy_tool_request(request, binding)
        .await?;
    assert!(matches!(created, CreateScopedApprovalOutcome::Created(_)));
    let pool = harness.pool().await?;
    assert_eq!(authority_counts(&pool).await?, (1, 1, 1));

    sqlx::query(
        "CREATE TRIGGER fail_policy_binding_insert BEFORE INSERT ON policy_tool_bindings \
         BEGIN SELECT RAISE(ABORT, 'forced policy binding failure'); END",
    )
    .execute(&pool)
    .await?;
    let (request, binding) = policy_fixture(now, harness.root());
    let error = harness
        .store
        .create_policy_tool_request(request, binding)
        .await
        .expect_err("binding write failure must abort the create transaction");
    assert!(error.to_string().contains("forced policy binding failure"));
    assert_eq!(authority_counts(&pool).await?, (1, 1, 1));

    sqlx::query("DROP TRIGGER fail_policy_binding_insert")
        .execute(&pool)
        .await?;
    sqlx::query(
        "CREATE TRIGGER fail_policy_audit_insert BEFORE INSERT ON approval_audit_events_v1 \
         WHEN NEW.event_kind='REQUESTED' \
         BEGIN SELECT RAISE(ABORT, 'forced policy audit failure'); END",
    )
    .execute(&pool)
    .await?;
    let (request, binding) = policy_fixture(now, harness.root());
    let error = harness
        .store
        .create_policy_tool_request(request, binding)
        .await
        .expect_err("requested audit write failure must abort the create transaction");
    assert!(error.to_string().contains("forced policy audit failure"));
    assert_eq!(authority_counts(&pool).await?, (1, 1, 1));
    Ok(())
}

#[tokio::test]
async fn concurrent_consume_returns_binding_to_exactly_one_caller() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (request, binding) = policy_fixture(now, harness.root());
    let expected_input = binding.input_json.clone();
    assert!(matches!(
        harness
            .store
            .create_policy_tool_request(request.clone(), binding)
            .await?,
        CreateScopedApprovalOutcome::Created(_)
    ));
    let approved = approve(&harness.store, &request, now + Duration::seconds(1)).await?;
    let second_store = harness.reopen().await?;
    let command = consume_command(&approved, 0, now + Duration::seconds(2));

    let (first, second) = tokio::join!(
        harness.store.consume_policy_tool_request(command.clone()),
        second_store.consume_policy_tool_request(command)
    );
    let outcomes = [first?, second?];
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, ConsumePolicyToolOutcome::Consumed(_)))
            .count(),
        1
    );
    assert_eq!(
        outcomes
            .iter()
            .filter(|outcome| matches!(outcome, ConsumePolicyToolOutcome::AlreadyConsumed))
            .count(),
        1
    );
    for outcome in &outcomes {
        if let ConsumePolicyToolOutcome::Consumed(input) = outcome {
            assert_eq!(input.input_json, expected_input);
            assert_eq!(input.working_directory, harness.root().join("workspace"));
        }
    }

    let pool = harness.pool().await?;
    let request_id = approved.request_id.to_string();
    assert_eq!(
        request_audit_count(&pool, &request_id, "CONSUMED").await?,
        1
    );
    assert_eq!(
        observed_state(&harness.store, &approved.request_id)
            .await?
            .state,
        ApprovalRequestLifecycle::Consumed
    );
    Ok(())
}

#[tokio::test]
async fn expired_drifted_or_open_gate_never_consumes() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (request, binding) = policy_fixture(now, harness.root());
    harness
        .store
        .create_policy_tool_request(request.clone(), binding)
        .await?;
    let approved = approve(&harness.store, &request, now + Duration::seconds(1)).await?;
    let pool = harness.pool().await?;
    let request_id = approved.request_id.to_string();

    let drifted = ConsumePolicyToolCommand {
        trusted_actor: None,
        expected_updated_at: approved.updated_at - Duration::seconds(1),
        ..consume_command(&approved, 0, now + Duration::seconds(2))
    };
    assert!(matches!(
        harness.store.consume_policy_tool_request(drifted).await?,
        ConsumePolicyToolOutcome::Rejected { .. }
    ));
    assert_approved_unchanged(&harness.store, &approved).await?;

    assert!(matches!(
        harness
            .store
            .consume_policy_tool_request(consume_command(&approved, 1, now + Duration::seconds(2)))
            .await?,
        ConsumePolicyToolOutcome::Rejected { .. }
    ));
    assert_approved_unchanged(&harness.store, &approved).await?;

    harness
        .store
        .open_audit_breaker(zen_agent_ports::OpenAuditBreakerCommand {
            execution_id: None,
            attempted_terminal_state: None,
            reason_code: "approval.audit_unavailable".to_owned(),
            expected_epoch: 0,
            now: now + Duration::seconds(2),
        })
        .await?;
    assert!(matches!(
        harness
            .store
            .consume_policy_tool_request(consume_command(&approved, 0, now + Duration::seconds(3)))
            .await?,
        ConsumePolicyToolOutcome::Rejected { .. }
    ));
    assert_approved_unchanged(&harness.store, &approved).await?;

    assert!(matches!(
        harness
            .store
            .consume_policy_tool_request(consume_command(&approved, 0, approved.expires_at))
            .await?,
        ConsumePolicyToolOutcome::Expired
    ));
    assert_approved_unchanged(&harness.store, &approved).await?;
    assert_eq!(
        request_audit_count(&pool, &request_id, "CONSUMED").await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn consumed_state_survives_restart() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (request, binding) = policy_fixture(now, harness.root());
    let expected_input = binding.input_json.clone();
    harness
        .store
        .create_policy_tool_request(request.clone(), binding)
        .await?;
    let approved = approve(&harness.store, &request, now + Duration::seconds(1)).await?;
    let command = consume_command(&approved, 0, now + Duration::seconds(2));
    assert!(matches!(
        harness
            .store
            .consume_policy_tool_request(command.clone())
            .await?,
        ConsumePolicyToolOutcome::Consumed(_)
    ));
    let root = harness.root().to_path_buf();
    let configured = harness.configured.clone();
    let database = harness.database.clone();
    drop(harness.store);

    let reopened =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()).await?;
    let request_after = observed_state(&reopened, &approved.request_id).await?;
    assert_eq!(request_after.state, ApprovalRequestLifecycle::Consumed);
    let binding_after = reopened
        .get_policy_tool_binding(&approved.request_id)
        .await?
        .expect("binding survives restart");
    assert_eq!(binding_after.input_json, expected_input);
    assert_eq!(binding_after.working_directory, root.join("workspace"));
    assert!(matches!(
        reopened.consume_policy_tool_request(command).await?,
        ConsumePolicyToolOutcome::AlreadyConsumed
    ));

    let pool = raw_pool(&database).await?;
    let timestamp = now.format(&Rfc3339)?;
    sqlx::query(
        "INSERT INTO sessions(session_id, owner_id, workspace_id, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'ACTIVE', ?, ?)",
    )
    .bind(request.session_id.0.to_string())
    .bind(UserId::local_single_user().0.to_string())
    .bind(&timestamp)
    .bind(&timestamp)
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT OR IGNORE INTO tasks(task_id, session_id, workspace_id, input_text, lifecycle_state, created_at, updated_at) VALUES (?, ?, 'workspace-1', 'policy tool approval', 'COMPLETED', ?, ?)",
    )
    .bind(request.task_id.0.to_string())
    .bind(request.session_id.0.to_string())
    .bind(&timestamp)
    .bind(&timestamp)
    .execute(&pool)
    .await?;
    sqlx::query(
        "INSERT INTO tool_calls(tool_call_id, task_id, session_id, tool_name, input_json, lifecycle_state, output_json, created_at, updated_at) VALUES (?, ?, ?, ?, '{}', 'REQUESTED', NULL, ?, ?)",
    )
    .bind(&request.tool_call_id)
    .bind(request.task_id.0.to_string())
    .bind(request.session_id.0.to_string())
    .bind("native.fs.write")
    .bind(now.format(&Rfc3339)?)
    .bind(now.format(&Rfc3339)?)
    .execute(&pool)
    .await?;
    let pending = reopened
        .list_consumed_policy_tool_requests_without_terminal_call(16)
        .await?;
    assert_eq!(pending.len(), 1);
    assert_eq!(pending[0].request_id, approved.request_id);

    sqlx::query("UPDATE tool_calls SET lifecycle_state='SUCCEEDED' WHERE tool_call_id=?")
        .bind(&request.tool_call_id)
        .execute(&pool)
        .await?;
    assert!(reopened
        .list_consumed_policy_tool_requests_without_terminal_call(16)
        .await?
        .is_empty());
    Ok(())
}

#[tokio::test]
async fn generic_transition_cannot_bypass_policy_consume() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (request, binding) = policy_fixture(now, harness.root());
    harness
        .store
        .create_policy_tool_request(request.clone(), binding)
        .await?;
    let approved = approve(&harness.store, &request, now + Duration::seconds(1)).await?;

    let outcome = harness
        .store
        .transition_scoped_request(TransitionScopedRequestCommand {
            request_id: approved.request_id.clone(),
            expected_state: ApprovalRequestLifecycle::Approved,
            expected_updated_at: approved.updated_at,
            next_state: ApprovalRequestLifecycle::Consumed,
            reason_code: "policy_tool_consume".to_owned(),
            now: now + Duration::seconds(2),
        })
        .await?;
    assert!(matches!(
        outcome,
        TransitionScopedRequestOutcome::IllegalTransition
    ));
    assert_approved_unchanged(&harness.store, &approved).await?;
    let pool = harness.pool().await?;
    assert_eq!(
        request_audit_count(&pool, &approved.request_id.to_string(), "CONSUMED").await?,
        0
    );
    assert_eq!(authority_counts(&pool).await?, (1, 1, 2));
    Ok(())
}

#[tokio::test]
async fn policy_and_prompt_expiry_lists_are_scoped_and_bounded() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH + Duration::hours(1);
    let late = now - Duration::minutes(10);
    let near = now - Duration::minutes(1);

    let (expired_policy, binding) = policy_fixture(late, harness.root());
    let mut expired_policy = expired_policy;
    expired_policy.expires_at = near;
    harness
        .store
        .create_policy_tool_request(expired_policy.clone(), binding)
        .await?;
    let (live_policy, live_binding) = policy_fixture(now, harness.root());
    harness
        .store
        .create_policy_tool_request(live_policy, live_binding)
        .await?;
    let (expired_output, output_binding) = output_fixture(now, harness.root());
    harness
        .store
        .create_scoped_output_request(expired_output, output_binding)
        .await?;
    let prompt = scoped_request_fixture(
        "approval.prompt",
        [RiskClass::Read].into_iter().collect(),
        ["approval_prompt".to_owned()].into_iter().collect(),
        late,
        near,
    );
    harness.store.create_scoped_request(prompt.clone()).await?;

    let expired = harness.store.list_expired_scoped_requests(16, now).await?;
    let ids: BTreeSet<String> = expired
        .iter()
        .map(|record| record.request_id.to_string())
        .collect();
    assert!(ids.contains(&expired_policy.request_id.to_string()));
    assert!(ids.contains(&prompt.request_id.to_string()));
    assert_eq!(expired.len(), 2);

    assert!(harness
        .store
        .list_expired_scoped_requests(0, now)
        .await
        .is_err());
    assert!(harness
        .store
        .list_expired_scoped_requests(257, now)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn current_fenced_upgrade_preserves_existing_authority() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH;
    let (process_request, _) = policy_fixture(now, harness.root());
    let mut process_request = process_request;
    process_request.reason_codes = ["approval.required".to_owned()].into_iter().collect();
    harness
        .store
        .create_scoped_request(process_request.clone())
        .await?;
    let approved_process =
        approve(&harness.store, &process_request, now + Duration::seconds(1)).await?;

    let document_request = scoped_request_fixture(
        "document.export",
        [RiskClass::WorkspaceWrite].into_iter().collect(),
        ["approval.required".to_owned()].into_iter().collect(),
        now,
        now + Duration::minutes(10),
    );
    harness
        .store
        .create_scoped_request(document_request)
        .await?;

    let (output_request, output_binding) =
        output_fixture(now + Duration::minutes(20), harness.root());
    harness
        .store
        .create_scoped_output_request(output_request, output_binding)
        .await?;

    let (reusable_request, _) = reusable_fixture(now);
    harness
        .store
        .create_scoped_request(reusable_request.clone())
        .await?;
    let session_approval = match harness
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: reusable_request.request_id.clone(),
            expected_updated_at: reusable_request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "operator-a".to_owned(),
            note: "reuse this session".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(1),
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(record) => record,
        other => bail!("reusable approval did not resolve: {other:?}"),
    };
    assert_eq!(
        session_approval.effective_scope,
        Some(ApprovalScope::Session)
    );

    harness
        .store
        .verify_startup_audit_health(0, now + Duration::seconds(2))
        .await?;
    let intent = harness
        .store
        .begin_execution_intent(BeginExecutionIntentCommand {
            trusted_actor: None,
            authority: ExecutionAuthority::Once {
                request_id: approved_process.request_id.clone(),
            },
            execution_id: approved_process.requested_execution_id.clone(),
            effect_kind: ExecutionEffectKind::SandboxProcess,
            execution_plan_digest: approved_process.execution_plan_digest.clone(),
            expected_grant_scope_digest: None,
            reusable_coverage: None,
            lease_nonce: LeaseNonce::parse("a".repeat(32)).unwrap(),
            owner_token: LeaseOwnerToken::parse("b".repeat(32)).unwrap(),
            expected_breaker_epoch: 0,
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(2),
        })
        .await?;
    assert!(matches!(intent, BeginExecutionIntentOutcome::Created(_)));
    let configured = harness.configured.clone();
    let database = harness.database.clone();
    drop(harness.store);

    let pool = raw_pool(&database).await?;
    let before = authority_fingerprint(&pool).await?;
    let counts_before: (i64, i64, i64) = (
        sqlx::query_scalar("SELECT COUNT(*) FROM scoped_approval_requests_v1")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
    );
    sqlx::query("DROP TABLE policy_tool_bindings")
        .execute(&pool)
        .await?;
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='policy_tool_bindings'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(table_exists, 0);
    pool.close().await;

    let reopened =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl_policy()).await?;
    let pool = raw_pool(&database).await?;
    let table_exists: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='policy_tool_bindings'",
    )
    .fetch_one(&pool)
    .await?;
    assert_eq!(table_exists, 1);
    let counts_after: (i64, i64, i64) = (
        sqlx::query_scalar("SELECT COUNT(*) FROM scoped_approval_requests_v1")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        sqlx::query_scalar("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
    );
    assert_eq!(counts_before, counts_after);
    assert_eq!(counts_after.0, 4);
    assert_eq!(counts_after.1, 1);
    assert_eq!(counts_after.2, 1);
    assert_eq!(authority_fingerprint(&pool).await?, before);
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM policy_tool_bindings")
            .fetch_one(&pool)
            .await?,
        0
    );
    assert!(SqliteRuntimeStateStore::connect(&format!(
        "sqlite://{}",
        configured.to_string_lossy().replace('\\', "/")
    ))
    .await
    .is_err());
    drop(reopened);
    Ok(())
}

#[tokio::test]
async fn bindingless_prompt_consume_shares_once_transaction_without_replay_input() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH + Duration::hours(2);
    let prompt = scoped_request_fixture(
        "approval.prompt",
        [RiskClass::Read].into_iter().collect(),
        ["approval_prompt".to_owned()].into_iter().collect(),
        now,
        now + Duration::minutes(10),
    );
    harness.store.create_scoped_request(prompt.clone()).await?;
    let approved = approve(&harness.store, &prompt, now + Duration::seconds(1)).await?;

    // A bindingless prompt consume returns no replay input and flips state Once.
    let first = harness
        .store
        .consume_prompt_request(consume_command(&approved, 0, now + Duration::seconds(2)))
        .await?;
    assert!(
        matches!(first, ConsumePromptOutcome::Consumed),
        "unexpected prompt consume outcome: {first:?}"
    );
    let consumed = observed_state(&harness.store, &approved.request_id).await?;
    assert_eq!(consumed.state, ApprovalRequestLifecycle::Consumed);
    let pool = harness.pool().await?;
    assert_eq!(
        request_audit_count(&pool, &approved.request_id.to_string(), "CONSUMED").await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM policy_tool_bindings")
            .fetch_one(&pool)
            .await?,
        0
    );

    // Re-consuming is idempotent and never appends a second audit record.
    let second = harness
        .store
        .consume_prompt_request(consume_command(&consumed, 0, now + Duration::seconds(3)))
        .await?;
    assert!(matches!(second, ConsumePromptOutcome::AlreadyConsumed));
    assert_eq!(
        request_audit_count(&pool, &approved.request_id.to_string(), "CONSUMED").await?,
        1
    );

    // The generic transition path still refuses to fabricate CONSUMED, even for
    // a prompt that has not been consumed yet.
    let fresh = scoped_request_fixture(
        "approval.prompt",
        [RiskClass::Read].into_iter().collect(),
        ["approval_prompt".to_owned()].into_iter().collect(),
        now,
        now + Duration::minutes(10),
    );
    harness.store.create_scoped_request(fresh.clone()).await?;
    let approved_fresh = approve(&harness.store, &fresh, now + Duration::seconds(1)).await?;
    let bypass = harness
        .store
        .transition_scoped_request(TransitionScopedRequestCommand {
            request_id: approved_fresh.request_id.clone(),
            expected_state: ApprovalRequestLifecycle::Approved,
            expected_updated_at: approved_fresh.updated_at,
            next_state: ApprovalRequestLifecycle::Consumed,
            reason_code: "bypass".to_owned(),
            now: now + Duration::seconds(4),
        })
        .await?;
    assert!(matches!(
        bypass,
        TransitionScopedRequestOutcome::IllegalTransition
    ));
    assert_approved_unchanged(&harness.store, &approved_fresh).await?;
    Ok(())
}

#[tokio::test]
async fn prompt_consume_refuses_binding_backed_or_expired_or_open_gate_requests() -> Result<()> {
    let harness = TestStore::new().await?;
    let now = OffsetDateTime::UNIX_EPOCH + Duration::hours(2);

    // A policy request has a binding; the prompt consume path must not bypass it.
    let (policy, binding) = policy_fixture(now, harness.root());
    harness
        .store
        .create_policy_tool_request(policy.clone(), binding)
        .await?;
    let approved_policy = approve(&harness.store, &policy, now + Duration::seconds(1)).await?;
    let bypass = harness
        .store
        .consume_prompt_request(consume_command(
            &approved_policy,
            0,
            now + Duration::seconds(2),
        ))
        .await?;
    assert!(matches!(
        bypass,
        ConsumePromptOutcome::Rejected { reason_code }
            if reason_code == "approval.prompt.binding_present"
    ));
    assert_approved_unchanged(&harness.store, &approved_policy).await?;

    // Expired prompts never consume.
    let expired = scoped_request_fixture(
        "approval.prompt",
        [RiskClass::Read].into_iter().collect(),
        ["approval_prompt".to_owned()].into_iter().collect(),
        now - Duration::minutes(5),
        now + Duration::minutes(1),
    );
    harness.store.create_scoped_request(expired.clone()).await?;
    let approved_expired = approve(&harness.store, &expired, now - Duration::minutes(4)).await?;
    let expired_outcome = harness
        .store
        .consume_prompt_request(consume_command(
            &approved_expired,
            0,
            now + Duration::minutes(2),
        ))
        .await?;
    assert!(matches!(expired_outcome, ConsumePromptOutcome::Expired));
    assert_approved_unchanged(&harness.store, &approved_expired).await?;

    // A stale breaker epoch fails closed without consuming.
    let live = scoped_request_fixture(
        "approval.prompt",
        [RiskClass::Read].into_iter().collect(),
        ["approval_prompt".to_owned()].into_iter().collect(),
        now,
        now + Duration::minutes(10),
    );
    harness.store.create_scoped_request(live.clone()).await?;
    let approved_live = approve(&harness.store, &live, now + Duration::seconds(1)).await?;
    let gate_closed = harness
        .store
        .consume_prompt_request(consume_command(
            &approved_live,
            7,
            now + Duration::seconds(2),
        ))
        .await?;
    assert!(matches!(
        gate_closed,
        ConsumePromptOutcome::Rejected { reason_code }
            if reason_code == "approval.consume.audit_unavailable"
    ));
    assert_approved_unchanged(&harness.store, &approved_live).await?;
    Ok(())
}

#[tokio::test]
async fn policy_tool_store_accepts_workspace_session_candidate_and_finds_grant() -> Result<()> {
    let store = TestStore::new().await?;
    let now = OffsetDateTime::now_utc();
    let (request, binding, grant, coverage) = workspace_session_fixture(now, store.root())?;

    let created = store
        .store
        .create_policy_tool_workspace_session_request(request, binding)
        .await?;
    let request = match created {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("workspace session request conflict"),
    };

    let decided = store
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id.clone(),
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "phase1".to_owned(),
            note: "phase1 workspace session grant".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(1),
        })
        .await?;
    assert!(
        matches!(decided, DecideScopedApprovalOutcome::Resolved(_)),
        "unexpected decision outcome: {decided:?}"
    );

    let found = store
        .store
        .find_reusable_grant(ReusableGrantQuery {
            grant_scope_digest: grant.grant_scope_digest().clone(),
            coverage,
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(2),
        })
        .await?;
    assert!(
        matches!(found, ReusableGrantOutcome::Covered(_)),
        "unexpected reusable grant outcome: {found:?}"
    );
    Ok(())
}

#[tokio::test]
async fn policy_tool_store_once_path_rejects_workspace_session_candidate() -> Result<()> {
    let store = TestStore::new().await?;
    let now = OffsetDateTime::now_utc();
    let (request, binding, _grant, _coverage) = workspace_session_fixture(now, store.root())?;

    let error = store
        .store
        .create_policy_tool_request(request, binding)
        .await
        .expect_err("the once path must reject a reusable candidate");
    assert!(
        error
            .to_string()
            .contains("requires the policy_tool_once reason code"),
        "unexpected error: {error}"
    );

    // The generic scoped-request path still requires a process/replay binding, so
    // it cannot be reused as-is for an in-process filesystem write.
    let (request, _binding, _grant, _coverage) = workspace_session_fixture(now, store.root())?;
    let error = store
        .store
        .create_scoped_request(request)
        .await
        .expect_err("generic scoped request must require a replay binding");
    assert!(
        error.to_string().contains("atomic replay-input binding"),
        "unexpected error: {error}"
    );
    Ok(())
}

#[tokio::test]
async fn workspace_session_grant_authorizes_second_request_without_approval() -> Result<()> {
    let store = TestStore::new().await?;
    let now = OffsetDateTime::now_utc();
    let (first_request, first_binding, _grant, _coverage) =
        workspace_session_fixture(now, store.root())?;
    let first = match store
        .store
        .create_policy_tool_workspace_session_request(first_request, first_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("first workspace request conflict"),
    };
    let decided = store
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: first.request_id.clone(),
            expected_updated_at: first.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "phase2".to_owned(),
            note: "phase2 workspace session grant".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(1),
        })
        .await?;
    assert!(matches!(decided, DecideScopedApprovalOutcome::Resolved(_)));

    let (second_request, second_binding, grant, coverage) = workspace_session_fixture_for_session(
        now + Duration::seconds(2),
        store.root(),
        first.session_id.clone(),
    )?;
    let second = match store
        .store
        .create_policy_tool_workspace_session_request(second_request, second_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("second workspace request conflict"),
    };

    let authorized = store
        .store
        .authorize_policy_tool_workspace_session_from_grant(
            &second.request_id,
            now + Duration::seconds(3),
        )
        .await?;
    assert!(
        authorized.is_some(),
        "second request should reuse the grant"
    );
    let consumed = store
        .store
        .get_scoped_request(&second.request_id)
        .await?
        .expect("second request");
    assert_eq!(consumed.state, ApprovalRequestLifecycle::Consumed);
    assert_eq!(consumed.effective_scope, Some(ApprovalScope::Session));

    let found = store
        .store
        .find_reusable_grant(ReusableGrantQuery {
            grant_scope_digest: grant.grant_scope_digest().clone(),
            coverage,
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(4),
        })
        .await?;
    match found {
        ReusableGrantOutcome::Covered(grant) => assert_eq!(grant.use_count, 1),
        other => bail!("unexpected reusable grant outcome: {other:?}"),
    }
    Ok(())
}

#[tokio::test]
async fn revoked_workspace_session_grant_requires_new_approval() -> Result<()> {
    let store = TestStore::new().await?;
    let now = OffsetDateTime::now_utc();
    let (first_request, first_binding, grant, coverage) =
        workspace_session_fixture(now, store.root())?;
    let first = match store
        .store
        .create_policy_tool_workspace_session_request(first_request, first_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("first workspace request conflict"),
    };
    store
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: first.request_id.clone(),
            expected_updated_at: first.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "phase2".to_owned(),
            note: "phase2 workspace session grant".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(1),
        })
        .await?;

    let live = store
        .store
        .find_reusable_grant(ReusableGrantQuery {
            grant_scope_digest: grant.grant_scope_digest().clone(),
            coverage,
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(2),
        })
        .await?;
    let live_grant = match live {
        ReusableGrantOutcome::Covered(grant) => grant,
        other => bail!("unexpected reusable grant outcome: {other:?}"),
    };
    let revoked_grant_id = live_grant.grant_id.to_string();
    let revoked = store
        .store
        .revoke_grant(RevokeGrantCommand {
            grant_id: live_grant.grant_id,
            expected_updated_at: live_grant.updated_at,
            actor: "phase2".to_owned(),
            note: "phase2 revoke".to_owned(),
            now: now + Duration::seconds(3),
        })
        .await?;
    assert!(matches!(revoked, GrantRevocationOutcome::Revoked(_)));

    let (third_request, third_binding, _grant, _coverage) = workspace_session_fixture_for_session(
        now + Duration::seconds(4),
        store.root(),
        first.session_id.clone(),
    )?;
    let third = match store
        .store
        .create_policy_tool_workspace_session_request(third_request, third_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("third workspace request conflict"),
    };
    let authorized = store
        .store
        .authorize_policy_tool_workspace_session_from_grant(
            &third.request_id,
            now + Duration::seconds(5),
        )
        .await?;
    assert!(authorized.is_none(), "revoked grant must not authorize");
    let pending = store
        .store
        .get_scoped_request(&third.request_id)
        .await?
        .expect("third request");
    assert_eq!(pending.state, ApprovalRequestLifecycle::Pending);

    let decided = store
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: pending.request_id.clone(),
            expected_updated_at: pending.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "phase2".to_owned(),
            note: "explicit workspace regrant".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(6),
        })
        .await?;
    assert!(matches!(decided, DecideScopedApprovalOutcome::Resolved(_)));
    let pool = store.pool().await?;
    let old: (String, String) = sqlx::query_as(
        "SELECT grant_id, grant_state FROM approval_grants_v1 WHERE source_request_id = ?",
    )
    .bind(first.request_id.to_string())
    .fetch_one(&pool)
    .await?;
    let new: (String, String) = sqlx::query_as(
        "SELECT grant_id, grant_state FROM approval_grants_v1 WHERE source_request_id = ?",
    )
    .bind(pending.request_id.to_string())
    .fetch_one(&pool)
    .await?;
    assert_eq!(old, (revoked_grant_id, "REVOKED".to_owned()));
    assert_eq!(new.1, "ACTIVE");
    assert_ne!(new.0, old.0);
    assert_eq!(
        request_audit_count(&pool, &first.request_id.to_string(), "GRANT_REVOKED").await?,
        1
    );
    Ok(())
}

#[tokio::test]
async fn expired_workspace_session_grant_requires_new_approval() -> Result<()> {
    let store = TestStore::new().await?;
    let now = OffsetDateTime::now_utc();
    let session_id = SessionId(uuid::Uuid::new_v4());
    let (first_request, first_binding, _grant, _coverage) =
        workspace_session_fixture_with_grant_ttl(
            now,
            store.root(),
            session_id.clone(),
            Duration::seconds(2),
        )?;
    let first = match store
        .store
        .create_policy_tool_workspace_session_request(first_request, first_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("first workspace request conflict"),
    };
    store
        .store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: first.request_id.clone(),
            expected_updated_at: first.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Session,
            actor: "phase4".to_owned(),
            note: "phase4 short grant".to_owned(),
            ttl_policy: ttl_policy(),
            now: now + Duration::seconds(1),
        })
        .await?;

    let (second_request, second_binding, _grant, _coverage) =
        workspace_session_fixture_with_grant_ttl(
            now + Duration::seconds(3),
            store.root(),
            session_id,
            Duration::hours(1),
        )?;
    let second = match store
        .store
        .create_policy_tool_workspace_session_request(second_request, second_binding)
        .await?
    {
        CreateScopedApprovalOutcome::Created(record)
        | CreateScopedApprovalOutcome::Duplicate(record) => record,
        CreateScopedApprovalOutcome::Conflict => bail!("second workspace request conflict"),
    };
    let authorized = store
        .store
        .authorize_policy_tool_workspace_session_from_grant(
            &second.request_id,
            now + Duration::seconds(3),
        )
        .await?;
    assert!(authorized.is_none(), "expired grant must not authorize");
    let pending = store
        .store
        .get_scoped_request(&second.request_id)
        .await?
        .expect("second request");
    assert_eq!(pending.state, ApprovalRequestLifecycle::Pending);
    Ok(())
}
