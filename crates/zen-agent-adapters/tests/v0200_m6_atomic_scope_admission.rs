use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::time::Duration;

use anyhow::Result;
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::{Row, SqlitePool};
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
use zen_agent_domain::{
    ApprovalMode, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy, BackendKind,
    EnvironmentPolicy, ExecutionIdentity, ExecutionOrigin, GrantCoverageRequest, GrantScope,
    GrantScopeInput, MountAccess, MountRule, NetworkMode, ResourceBinding, ResourceIdentity,
    ResourceLimits, RiskClass, ScopedApprovalRequestId, ScopedApprovalRequestRecord,
    SecurityDigest, SessionId, TaskId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, BeginExecutionIntentCommand,
    BeginExecutionIntentOutcome, BreakerMutationOutcome, DecideScopedApprovalCommand,
    DecideScopedApprovalOutcome, ExecutionAuthority, ReusableGrantOutcome, ReusableGrantQuery,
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
    GrantScopeInput,
)> {
    let (request, input) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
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
        input,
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
        expected_grant_scope_digest: Some(grant_digest),
        reusable_coverage: None,
        lease_nonce: zen_agent_domain::LeaseNonce::parse(nonce).unwrap(),
        owner_token: zen_agent_domain::LeaseOwnerToken::parse("22222222222222222222222222222222")
            .unwrap(),
        expected_breaker_epoch: 0,
        ttl_policy: policy(),
        now: request.updated_at + time::Duration::seconds(1),
    }
}

#[tokio::test]
async fn explicit_once_does_not_silently_issue_requested_session_grant() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("selected.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(request.clone()).await?;
    let outcome = store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id.clone(),
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "operator-a".to_owned(),
            note: "only this invocation".to_owned(),
            ttl_policy: policy(),
            now: request.created_at + time::Duration::seconds(1),
        })
        .await?;
    assert!(
        matches!(outcome, DecideScopedApprovalOutcome::Resolved(ref r)
        if r.effective_scope == Some(ApprovalScope::Once))
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn structured_coverage_is_checked_at_begin_with_no_partial_writes() -> Result<()> {
    for drift in [
        "missing",
        "digest",
        "policy",
        "workspace",
        "backend",
        "root",
        "risk",
        "family",
        "epoch",
        "resources",
        "revoked",
        "expired",
    ] {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("coverage.db").display());
        let pool = authority_pool(&url).await?;
        let store = authority_store(&url).await?;
        verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
        let (approved, grant_id, digest, input) = approve_reusable(&store, &pool).await?;
        let mut c = coverage(&input, digest.clone());
        assert!(matches!(
            store
                .find_reusable_grant(ReusableGrantQuery {
                    grant_scope_digest: digest.clone(),
                    coverage: c.clone(),
                    ttl_policy: policy(),
                    now: approved.updated_at,
                })
                .await?,
            ReusableGrantOutcome::Covered(_)
        ));
        match drift {
            "digest" => c.presented_grant_scope_digest = security_digest('f'),
            "policy" => c.policy_revision = "changed".to_owned(),
            "workspace" => c.workspace_id = "other-workspace".to_owned(),
            "backend" => c.backend_trust_revision = "changed".to_owned(),
            "root" => {
                c.authorization_root = ResourceBinding::new(
                    "/other-root",
                    ResourceIdentity::snapshot(security_digest('f'))?,
                )?
            }
            "risk" => {
                c.risk_classes.insert(RiskClass::Install);
            }
            "family" => c.allowed_tool_family = "other-family".to_owned(),
            "epoch" => {
                sqlx::query("UPDATE approval_authority_metadata_v1 SET migration_state='STAGED'")
                    .execute(&pool)
                    .await?;
            }
            "resources" => {
                let r = &input.resource_ceiling;
                c.resources = ResourceLimits::new(
                    r.cpu_millis(),
                    r.memory_bytes() * 2,
                    r.pids(),
                    r.tmpfs_bytes(),
                    r.writable_layer_bytes(),
                    r.scratch_bytes(),
                    r.output_root_bytes(),
                    r.wall_clock_ms(),
                    r.max_input_bytes(),
                    r.max_output_bytes(),
                )?;
            }
            "revoked" => {
                assert!(matches!(
                    store
                        .revoke_grant(zen_agent_ports::RevokeGrantCommand {
                            grant_id: grant_id.clone(),
                            expected_updated_at: approved.updated_at,
                            actor: "operator-a".to_owned(),
                            note: "revoke after lookup".to_owned(),
                            now: approved.updated_at + time::Duration::seconds(1),
                        })
                        .await?,
                    zen_agent_ports::GrantRevocationOutcome::Revoked(_)
                ));
            }
            _ => {}
        }
        let mut command = begin_reusable_command(
            &approved,
            grant_id,
            digest,
            ExecutionIdentity::new(),
            "33333333333333333333333333333333",
        );
        command.reusable_coverage = if drift == "missing" { None } else { Some(c) };
        if drift == "expired" {
            command.now = input.expires_at;
        }
        assert!(
            !matches!(
                store.begin_execution_intent(command).await?,
                BeginExecutionIntentOutcome::Created(_)
            ),
            "{drift}"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
                .fetch_one(&pool)
                .await?,
            0,
            "{drift}"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_audit_events_v1")
                .fetch_one(&pool)
                .await?,
            0,
            "{drift}"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT SUM(use_count) FROM approval_grants_v1")
                .fetch_one(&pool)
                .await?,
            0,
            "{drift}"
        );
    }
    Ok(())
}

#[test]
fn authority_epoch_is_fenced_to_m6() {
    assert_eq!(
        zen_agent_domain::APPROVAL_AUTHORITY_RUNTIME_EPOCH,
        "v0.20.0-m6"
    );
}

#[test]
fn exact_and_reusable_presentations_are_distinct_and_bound() {
    let (request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    assert_ne!(
        Some(&request.summary.execution_summary),
        request.summary.reusable_scope_summary.as_ref()
    );
    let mut changed = request.clone();
    changed.summary.execution_summary.argument_shape_json = "{}".to_owned();
    assert!(changed.validate(&policy()).is_err());
    let mut changed = request;
    changed.summary.reusable_scope_summary = None;
    assert!(changed.validate(&policy()).is_err());
}

#[test]
fn presentation_enforces_revision_utf8_field_and_serialized_aggregate_ceilings() {
    let (request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    let mut changed = request.summary.clone();
    changed.schema_revision = 2;
    assert!(changed.validate().is_err());
    let mut changed = request.summary.clone();
    let field_limit = zen_agent_domain::MAX_APPROVAL_SUMMARY_FIELD_BYTES;
    changed.execution_summary.safe_action = "x".repeat(field_limit);
    assert!(changed.validate().is_ok());
    changed.execution_summary.safe_action = "汉".repeat(field_limit / "汉".len() + 1);
    assert!(changed.validate().is_err());
    let mut changed = request.summary;
    let escaped = zen_agent_domain::RedactedApprovalSummary::new(
        "\"".repeat(1024),
        "\"".repeat(1024),
        "\"".repeat(1024),
        "\"".repeat(1024),
        "\"".repeat(1024),
        "\"".repeat(1024),
    )
    .unwrap();
    changed.execution_summary = escaped.clone();
    changed.reusable_scope_summary = Some(escaped);
    assert!(changed.validate().is_err());
}

#[tokio::test]
async fn once_default_can_offer_one_candidate_but_not_a_third_scope() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("candidate.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    let (mut request, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    request.requested_scope = ApprovalScope::Once;
    store.create_scoped_request(request.clone()).await?;
    let command = DecideScopedApprovalCommand {
        trust_binding: None,
        trusted_actor: None,
        request_id: request.request_id.clone(),
        expected_updated_at: request.updated_at,
        decision: ApprovalDecision::Approve,
        selected_scope: ApprovalScope::ExactRule,
        actor: "operator-a".to_owned(),
        note: "choose scope".to_owned(),
        ttl_policy: policy(),
        now: request.created_at + time::Duration::seconds(1),
    };
    assert!(matches!(
        store.decide_scoped_request(command.clone()).await?,
        DecideScopedApprovalOutcome::ScopeUnavailable
    ));
    assert_eq!(
        store
            .get_scoped_request(&request.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Pending
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    let mut command = command;
    command.selected_scope = ApprovalScope::Session;
    assert!(
        matches!(store.decide_scoped_request(command).await?, DecideScopedApprovalOutcome::Resolved(ref r) if r.effective_scope == Some(ApprovalScope::Session))
    );
    let (mut third, _) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    third.legal_scopes.insert(ApprovalScope::ExactRule);
    assert!(store.create_scoped_request(third).await.is_err());
    Ok(())
}

#[tokio::test]
async fn once_rejects_reusable_coverage_and_missing_candidate_selection() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("once-coverage.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let pending = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(pending.clone()).await?;
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor: None,
                request_id: pending.request_id.clone(),
                expected_updated_at: pending.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: ApprovalScope::Session,
                actor: "operator-a".to_owned(),
                note: "no candidate".to_owned(),
                ttl_policy: policy(),
                now: pending.created_at,
            })
            .await?,
        DecideScopedApprovalOutcome::ScopeUnavailable
    ));
    let approved = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let (_, input) = reusable_request_fixture(approved.created_at);
    let mut command = begin_once_command(&approved, approved.execution_plan_digest.clone());
    command.reusable_coverage = Some(coverage(&input, security_digest('f')));
    assert!(!matches!(
        store.begin_execution_intent(command).await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    assert_eq!(
        store
            .get_scoped_request(&approved.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Approved
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn covered_concurrent_begin_is_single_use_and_audit_failure_rolls_back() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("concurrent.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let (approved, grant_id, digest, input) = approve_reusable(&store, &pool).await?;
    let mut command = begin_reusable_command(
        &approved,
        grant_id,
        digest.clone(),
        ExecutionIdentity::new(),
        "44444444444444444444444444444444",
    );
    command.reusable_coverage = Some(coverage(&input, digest));
    let (a, b) = tokio::join!(
        store.begin_execution_intent(command.clone()),
        store.begin_execution_intent(command.clone())
    );
    let results = [a?, b?];
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, BeginExecutionIntentOutcome::Created(_)))
            .count(),
        1
    );
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, BeginExecutionIntentOutcome::Duplicate(_)))
            .count(),
        1
    );
    sqlx::query("CREATE TRIGGER fail_m6_intent BEFORE INSERT ON execution_audit_events_v1 BEGIN SELECT RAISE(ABORT, 'm6 audit fault'); END").execute(&pool).await?;
    command.execution_id = ExecutionIdentity::new();
    assert!(store.begin_execution_intent(command).await.is_err());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT SUM(use_count) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        1
    );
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
    Ok(())
}

#[tokio::test]
async fn m3_upgrade_stales_authority_but_preserves_execution_prefix_and_is_idempotent() -> Result<()>
{
    m3_upgrade_case(false).await?;
    m3_upgrade_case(true).await
}

async fn m3_upgrade_case(inject_fault: bool) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("upgrade.db").display());
    let configured = configured_path(&url)?;
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let pending = request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    store.create_scoped_request(pending.clone()).await?;
    let (approved, _, _, _) = approve_reusable(&store, &pool).await?;
    let once = approve_once(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    assert!(matches!(
        store
            .begin_execution_intent(begin_once_command(
                &once,
                once.execution_plan_digest.clone()
            ))
            .await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    for request in [&pending, &approved, &once] {
        sqlx::query(
            "UPDATE scoped_approval_requests_v1 SET redacted_summary_json=? WHERE request_id=?",
        )
        .bind(serde_json::to_string(&request.summary.execution_summary)?)
        .bind(request.request_id.to_string())
        .execute(&pool)
        .await?;
    }
    sqlx::query("ALTER TABLE approval_authority_metadata_v1 RENAME TO metadata_seed; CREATE TABLE approval_authority_metadata_v1(singleton INTEGER PRIMARY KEY CHECK(singleton=1),schema_revision INTEGER NOT NULL CHECK(schema_revision=1),runtime_epoch TEXT NOT NULL CHECK(runtime_epoch='v0.20.0-m3'),migration_state TEXT NOT NULL,upgraded_at TEXT NOT NULL); INSERT INTO approval_authority_metadata_v1 SELECT singleton,schema_revision,'v0.20.0-m3',migration_state,upgraded_at FROM metadata_seed; DROP TABLE metadata_seed;").execute(&pool).await?;
    if inject_fault {
        sqlx::query("CREATE TRIGGER fail_m6_migration BEFORE INSERT ON approval_audit_events_v1 WHEN NEW.event_kind='STALE' BEGIN SELECT RAISE(ABORT, 'migration audit fault'); END").execute(&pool).await?;
    }
    drop(store);
    pool.close().await;
    let epoch = configured.join("epoch-v0200.json");
    std::fs::write(&epoch, br#"{"schema_revision":1,"runtime_epoch":"v0.20.0-m3","database_file":"runtime-v0200.sqlite3"}"#)?;
    if inject_fault {
        assert!(migrate_approval_authority_v0200(&configured).await.is_err());
        assert!(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, policy())
                .await
                .is_err()
        );
        let check = raw_pool(&format!(
            "sqlite://{}",
            configured.join("runtime-v0200.sqlite3").display()
        ))
        .await?;
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT runtime_epoch FROM approval_authority_metadata_v1"
            )
            .fetch_one(&check)
            .await?,
            "v0.20.0-m3"
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM scoped_approval_requests_v1 WHERE lifecycle_state='STALE'"
            )
            .fetch_one(&check)
            .await?,
            0
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(
                "SELECT COUNT(*) FROM approval_grants_v1 WHERE grant_state='ACTIVE'"
            )
            .fetch_one(&check)
            .await?,
            1
        );
        assert!(std::fs::read_to_string(&epoch)?.contains("v0.20.0-m3"));
        sqlx::query("DROP TRIGGER fail_m6_migration")
            .execute(&check)
            .await?;
        check.close().await;
    }
    migrate_approval_authority_v0200(&configured)
        .await
        .map_err(|e| e.context("initial M3 presentation migration"))?;
    let reopened = SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, policy())
        .await
        .map_err(|e| e.context("reopen migrated M6 store"))?;
    assert_eq!(
        reopened
            .get_scoped_request(&pending.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Stale
    );
    assert_eq!(
        reopened
            .get_scoped_request(&approved.request_id)
            .await?
            .unwrap()
            .state,
        ApprovalRequestLifecycle::Stale
    );
    assert!(reopened
        .get_execution_intent(&once.requested_execution_id)
        .await?
        .is_some());
    let database_url = format!(
        "sqlite://{}",
        configured.join("runtime-v0200.sqlite3").display()
    );
    let check = raw_pool(&database_url).await?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_intents_v1")
            .fetch_one(&check)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM execution_audit_events_v1")
            .fetch_one(&check)
            .await?,
        1
    );
    assert_eq!(
        sqlx::query_scalar::<_, String>("SELECT grant_state FROM approval_grants_v1")
            .fetch_one(&check)
            .await?,
        "REVOKED"
    );
    let before = sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_audit_events_v1")
        .fetch_one(&check)
        .await?;
    migrate_approval_authority_v0200(&configured)
        .await
        .map_err(|e| e.context("repeat M6 presentation migration"))?;
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM approval_audit_events_v1")
            .fetch_one(&check)
            .await?,
        before
    );
    assert!(std::fs::read_to_string(epoch)?.contains("v0.20.0-m6"));
    Ok(())
}

#[tokio::test]
async fn exact_rule_selection_uses_only_the_offered_normalized_action() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let url = format!("sqlite://{}", dir.path().join("exact.db").display());
    let pool = authority_pool(&url).await?;
    let store = authority_store(&url).await?;
    verify_closed_admission(&store, time::OffsetDateTime::UNIX_EPOCH).await?;
    let (mut request, mut input) = reusable_request_fixture(time::OffsetDateTime::UNIX_EPOCH);
    input.scope = ApprovalScope::ExactRule;
    input.normalized_action_digest = Some(security_digest('e'));
    let grant = GrantScope::new(input.clone(), request.created_at, &policy())?;
    request.requested_scope = ApprovalScope::Once;
    request.legal_scopes = [ApprovalScope::Once, ApprovalScope::ExactRule]
        .into_iter()
        .collect();
    request.candidate_grant_scope_digest = Some(grant.grant_scope_digest().clone());
    request.candidate_grant_scope_json = Some(grant.to_persistence_json()?);
    request.summary = zen_agent_domain::ApprovalPresentationV1::from_exact_binding(
        &request.tool_name,
        &request.execution_plan_digest,
        Some(&grant),
    )?;
    store.create_scoped_request(request.clone()).await?;
    let approved = match store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: request.request_id,
            expected_updated_at: request.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::ExactRule,
            actor: "operator-a".to_owned(),
            note: "exact only".to_owned(),
            ttl_policy: policy(),
            now: request.created_at + time::Duration::seconds(1),
        })
        .await?
    {
        DecideScopedApprovalOutcome::Resolved(r) => r,
        other => anyhow::bail!("unexpected decision: {other:?}"),
    };
    assert_eq!(approved.effective_scope, Some(ApprovalScope::ExactRule));
    let grant_id = zen_agent_domain::ApprovalGrantId::parse(
        &sqlx::query_scalar::<_, String>("SELECT grant_id FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
    )?;
    let mut command = begin_reusable_command(
        &approved,
        grant_id,
        grant.grant_scope_digest().clone(),
        ExecutionIdentity::new(),
        "55555555555555555555555555555555",
    );
    let mut c = coverage(&input, grant.grant_scope_digest().clone());
    c.normalized_action_digest = Some(security_digest('f'));
    command.reusable_coverage = Some(c);
    assert!(!matches!(
        store.begin_execution_intent(command).await?,
        BeginExecutionIntentOutcome::Created(_)
    ));
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT SUM(use_count) FROM approval_grants_v1")
            .fetch_one(&pool)
            .await?,
        0
    );
    Ok(())
}

#[tokio::test]
async fn unknown_partial_or_inconsistent_epoch_never_opens_admission() -> Result<()> {
    for variant in ["unknown", "partial", "inconsistent"] {
        let dir = tempfile::tempdir()?;
        let url = format!("sqlite://{}", dir.path().join("bad-epoch.db").display());
        let configured = configured_path(&url)?;
        let pool = authority_pool(&url).await?;
        pool.close().await;
        let epoch = configured.join("epoch-v0200.json");
        let bytes: &[u8] = match variant {
            "unknown" => br#"{"schema_revision":1,"runtime_epoch":"v0.20.0-future","database_file":"runtime-v0200.sqlite3"}"#,
            "partial" => br#"{"schema_revision":1}"#,
            _ => br#"{"schema_revision":1,"runtime_epoch":"v0.20.0-m3","database_file":"runtime-v0200.sqlite3"}"#,
        };
        std::fs::write(&epoch, bytes)?;
        assert!(
            migrate_approval_authority_v0200(&configured).await.is_err(),
            "{variant}"
        );
        assert!(
            SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, policy())
                .await
                .is_err(),
            "{variant}"
        );
        assert_eq!(std::fs::read(epoch)?, bytes);
    }
    Ok(())
}
