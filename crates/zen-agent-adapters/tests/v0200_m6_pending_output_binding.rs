use std::path::PathBuf;

use anyhow::Result;
use time::{Duration, OffsetDateTime};
use zen_agent_adapters::{migrate_approval_authority_v0200, SqliteApprovalAuthorityStore};
use zen_agent_domain::{
    ApprovalPresentationV1, ApprovalRequestLifecycle, ApprovalScope, ApprovalTtlPolicy,
    BackendGeneration, BackendKind, BrokeredOutputCandidateEvidence, ExecutionIdentity,
    ExecutionOrigin, RiskClass, SandboxArtifactIdentity, ScopedApprovalRequestId,
    ScopedApprovalRequestRecord, SecurityDigest, SessionId, TaskId, ToolCallId,
};
use zen_agent_ports::{
    ApprovalAuthorityStorePort, ApprovalDecision, CreateScopedApprovalOutcome,
    DecideScopedApprovalCommand, DecideScopedApprovalOutcome, PendingBrokeredOutputBinding,
    TransitionScopedRequestCommand, TransitionScopedRequestOutcome,
};

#[tokio::test]
async fn pending_output_binding_is_atomic_durable_and_cannot_be_rebound() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?;
    let now = OffsetDateTime::now_utc();
    let request = output_request(now)?;
    let binding = output_binding(&request, root.path().join("workspace"))?;

    assert!(matches!(
        store
            .create_scoped_output_request(request.clone(), binding.clone())
            .await?,
        CreateScopedApprovalOutcome::Created(_)
    ));
    drop(store);

    let reopened = SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl).await?;
    assert_eq!(
        reopened
            .get_pending_output_binding(&request.request_id)
            .await?,
        Some(binding.clone())
    );
    assert!(matches!(
        reopened
            .create_scoped_output_request(request.clone(), binding.clone())
            .await?,
        CreateScopedApprovalOutcome::Duplicate(_)
    ));
    let changed = PendingBrokeredOutputBinding::new(
        request.request_id.clone(),
        binding.candidate().clone(),
        "workspace-m6".to_owned(),
        root.path().join("other-workspace"),
        request.session_id.clone(),
        request.task_id.clone(),
        binding.process_tool_call_id().clone(),
        binding.provider_tool_call_id().map(str::to_owned),
        binding.completion_mode().to_owned(),
        request.expires_at,
    )?;
    assert!(matches!(
        reopened
            .create_scoped_output_request(request.clone(), changed)
            .await?,
        CreateScopedApprovalOutcome::Conflict
    ));
    assert_eq!(
        reopened
            .get_pending_output_binding(&request.request_id)
            .await?,
        Some(binding)
    );
    assert!(reopened
        .create_scoped_request(output_request(now)?)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn approved_output_binding_remains_readable_until_apply() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?;
    let now = OffsetDateTime::now_utc();
    let request = output_request(now)?;
    let binding = output_binding(&request, root.path().join("workspace"))?;
    store
        .create_scoped_output_request(request.clone(), binding.clone())
        .await?;
    assert!(matches!(
        store
            .decide_scoped_request(DecideScopedApprovalCommand {
                trust_binding: None,
                trusted_actor: None,
                request_id: request.request_id.clone(),
                expected_updated_at: request.updated_at,
                decision: ApprovalDecision::Approve,
                selected_scope: ApprovalScope::Once,
                actor: "operator".to_owned(),
                note: "approve W".to_owned(),
                ttl_policy: ttl,
                now: now + Duration::seconds(1),
            })
            .await?,
        DecideScopedApprovalOutcome::Resolved(_)
    ));
    assert_eq!(
        store
            .get_pending_output_binding(&request.request_id)
            .await?,
        Some(binding)
    );
    Ok(())
}

#[tokio::test]
async fn pending_output_binding_restores_exact_process_continuation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?;
    let request = output_request(OffsetDateTime::now_utc())?;
    let binding = output_binding(&request, root.path().join("workspace"))?;
    let process_call_id = binding.process_tool_call_id().clone();
    store
        .create_scoped_output_request(request.clone(), binding)
        .await?;
    drop(store);

    let reopened = SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl).await?;
    let restored = reopened
        .get_pending_output_binding(&request.request_id)
        .await?
        .unwrap();
    assert_eq!(restored.process_tool_call_id(), &process_call_id);
    assert_eq!(restored.provider_tool_call_id(), Some("provider-p"));
    assert_eq!(restored.completion_mode(), "model_turn_loop");
    Ok(())
}

#[tokio::test]
async fn recovery_lists_only_unexpired_pending_or_approved_output_bindings() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?;
    let now = OffsetDateTime::now_utc();
    let pending = output_request(now)?;
    let pending_binding = output_binding(&pending, root.path().join("pending"))?;
    store
        .create_scoped_output_request(pending.clone(), pending_binding.clone())
        .await?;
    let approved = output_request(now - Duration::minutes(1))?;
    let approved_binding = output_binding(&approved, root.path().join("approved"))?;
    store
        .create_scoped_output_request(approved.clone(), approved_binding.clone())
        .await?;
    store
        .decide_scoped_request(DecideScopedApprovalCommand {
            trust_binding: None,
            trusted_actor: None,
            request_id: approved.request_id.clone(),
            expected_updated_at: approved.updated_at,
            decision: ApprovalDecision::Approve,
            selected_scope: ApprovalScope::Once,
            actor: "operator".to_owned(),
            note: "approve W".to_owned(),
            ttl_policy: ttl,
            now,
        })
        .await?;
    let expired = output_request(now - Duration::minutes(11))?;
    let expired_binding = output_binding(&expired, root.path().join("expired"))?;
    store
        .create_scoped_output_request(expired, expired_binding)
        .await?;

    let live = store.list_live_output_bindings(256, now).await?;
    assert_eq!(live.len(), 2);
    assert!(live.contains(&pending_binding));
    assert!(live.contains(&approved_binding));
    assert!(store.list_live_output_bindings(1, now).await.is_err());
    Ok(())
}

#[tokio::test]
async fn expiry_inventory_is_bounded_to_pending_output_requests() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store =
        SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl.clone()).await?;
    let now = OffsetDateTime::now_utc();
    let expired = output_request(now - Duration::minutes(11))?;
    store
        .create_scoped_output_request(
            expired.clone(),
            output_binding(&expired, root.path().join("expired"))?,
        )
        .await?;
    let live = output_request(now)?;
    store
        .create_scoped_output_request(
            live.clone(),
            output_binding(&live, root.path().join("live"))?,
        )
        .await?;
    assert!(
        !store
            .retire_expired_output_binding(&live.request_id)
            .await?
    );
    assert!(store
        .get_pending_output_binding(&live.request_id)
        .await?
        .is_some());
    let due = store.list_expired_pending_output_requests(1, now).await?;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].request_id, expired.request_id);
    assert!(store
        .list_expired_pending_output_requests(0, now)
        .await
        .is_err());
    Ok(())
}

#[tokio::test]
async fn already_expired_output_request_remains_visible_for_cleanup() -> Result<()> {
    let root = tempfile::tempdir()?;
    let configured = root.path().join("authority.db");
    migrate_approval_authority_v0200(&configured).await?;
    let ttl = ApprovalTtlPolicy::new(600, 28_800, 86_400)?;
    let store = SqliteApprovalAuthorityStore::connect_v0200_fenced(&configured, ttl).await?;
    let now = OffsetDateTime::now_utc();
    let request = output_request(now - Duration::minutes(11))?;
    store
        .create_scoped_output_request(
            request.clone(),
            output_binding(&request, root.path().join("expired"))?,
        )
        .await?;
    assert!(matches!(
        store
            .transition_scoped_request(TransitionScopedRequestCommand {
                request_id: request.request_id.clone(),
                expected_state: ApprovalRequestLifecycle::Pending,
                expected_updated_at: request.updated_at,
                next_state: ApprovalRequestLifecycle::Expired,
                reason_code: "approval_expired_fail_closed".to_owned(),
                now,
            })
            .await?,
        TransitionScopedRequestOutcome::Transitioned(_)
    ));

    let due = store.list_expired_pending_output_requests(1, now).await?;
    assert_eq!(due.len(), 1);
    assert_eq!(due[0].request_id, request.request_id);
    assert_eq!(due[0].state, ApprovalRequestLifecycle::Expired);
    assert!(
        store
            .retire_expired_output_binding(&request.request_id)
            .await?
    );
    assert!(
        !store
            .retire_expired_output_binding(&request.request_id)
            .await?
    );
    assert!(store
        .list_expired_pending_output_requests(1, now)
        .await?
        .is_empty());
    assert!(store
        .get_pending_output_binding(&request.request_id)
        .await?
        .is_none());
    Ok(())
}

fn digest(fill: char) -> SecurityDigest {
    SecurityDigest::parse(format!("sha256:{}", fill.to_string().repeat(64))).unwrap()
}

fn output_request(now: OffsetDateTime) -> Result<ScopedApprovalRequestRecord> {
    let request_id = ScopedApprovalRequestId::new();
    let plan = digest('b');
    Ok(ScopedApprovalRequestRecord {
        trust_binding: None,
        request_id: request_id.clone(),
        requested_execution_id: ExecutionIdentity::new(),
        task_id: TaskId(uuid::Uuid::new_v4()),
        session_id: SessionId(uuid::Uuid::new_v4()),
        turn_id: format!("turn-{request_id}"),
        tool_call_id: format!("call-{request_id}"),
        origin: ExecutionOrigin::LocalInteractive,
        operator_routing_identity: "local-user".to_owned(),
        approver_route: zen_agent_domain::ApproverRoute::SelfApproval,
        target_project_id: None,
        tool_name: "brokered.output.apply".to_owned(),
        tool_descriptor_digest: digest('a'),
        risk_classes: [RiskClass::WorkspaceWrite].into_iter().collect(),
        reason_codes: ["approval.workspace_write".to_owned()]
            .into_iter()
            .collect(),
        summary: ApprovalPresentationV1::from_exact_binding("brokered.output.apply", &plan, None)?,
        backend: BackendKind::BrokeredInProcess,
        execution_plan_digest: plan,
        candidate_grant_scope_digest: None,
        candidate_grant_scope_json: None,
        requested_scope: ApprovalScope::Once,
        legal_scopes: [ApprovalScope::Once].into_iter().collect(),
        effective_scope: None,
        policy_revision: "v0.20.0-m6-brokered-output-policy-v1".to_owned(),
        state: ApprovalRequestLifecycle::Pending,
        expires_at: now + Duration::minutes(10),
        decision_actor: None,
        decision_note: None,
        created_at: now,
        updated_at: now,
    })
}

fn output_binding(
    request: &ScopedApprovalRequestRecord,
    workspace_root: PathBuf,
) -> Result<PendingBrokeredOutputBinding> {
    let execution = ExecutionIdentity::new();
    PendingBrokeredOutputBinding::new(
        request.request_id.clone(),
        BrokeredOutputCandidateEvidence::new(
            execution.clone(),
            digest('c'),
            SandboxArtifactIdentity::parse(format!("docker-output-v1:{execution}"))?,
            digest('d'),
            BackendGeneration::new(1)?,
            16,
            1024,
        )?,
        "workspace-m6".to_owned(),
        workspace_root,
        request.session_id.clone(),
        request.task_id.clone(),
        ToolCallId(uuid::Uuid::new_v4()),
        Some("provider-p".to_owned()),
        "model_turn_loop".to_owned(),
        request.expires_at,
    )
}
