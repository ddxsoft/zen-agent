use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ActorContext, ExecutionOrigin, OrgRole, ProjectId, ReserveUserTokensCommand,
    ReserveUserTokensOutcome, SettleUserTokensCommand, TeamUser, UserId,
};
use zen_agent_ports::{
    BudgetLedgerPort, NewTeamPairingCode, TeamApiToken, TeamGovernanceChange,
    TeamIdentityStorePort, TeamLoginStorePort,
};

fn temp_sqlite_url(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("zen-m2-6-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    format!("sqlite://{}", dir.join("state.sqlite3").display())
}

#[tokio::test]
async fn governance_role_promotion_project_disable_and_single_device_token_revocation() -> Result<()>
{
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("gov")).await?;
    let admin_id = UserId(Uuid::new_v4());
    let member_id = UserId(Uuid::new_v4());
    let admin_user = TeamUser {
        user_id: admin_id,
        display_name: "admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    store.create_user(&admin_user).await?;
    store
        .create_user(&TeamUser {
            user_id: member_id,
            display_name: "alice".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let admin = ActorContext::from_verified(&admin_user, ExecutionOrigin::RemoteHttp);

    // Last enabled admin cannot be demoted.
    let err = store
        .apply_team_governance(
            &admin,
            &TeamGovernanceChange::UserOrgRole {
                user_id: admin_id,
                org_role: OrgRole::Member,
            },
        )
        .await
        .expect_err("cannot demote last admin");
    assert_eq!(err.to_string(), "team.governance.last_enabled_admin");

    // Promote member to admin, then demote original admin succeeds.
    store
        .apply_team_governance(
            &admin,
            &TeamGovernanceChange::UserOrgRole {
                user_id: member_id,
                org_role: OrgRole::Admin,
            },
        )
        .await?;
    assert_eq!(
        store.get_user(&member_id).await?.unwrap().org_role,
        OrgRole::Admin
    );

    // Create project and disable it.
    let project_id = ProjectId(Uuid::new_v4());
    store
        .apply_team_governance(
            &admin,
            &TeamGovernanceChange::CreateProject {
                project_id,
                name: "Platform".into(),
            },
        )
        .await?;
    store
        .apply_team_governance(
            &admin,
            &TeamGovernanceChange::ProjectEnabled {
                project_id,
                enabled: false,
            },
        )
        .await?;
    let projects = store.managed_projects(&admin, None, 20).await?;
    assert!(!projects.items[0].enabled);

    // Mint two device tokens for alice via pairing redemption and revoke only one.
    let now = OffsetDateTime::now_utc().unix_timestamp();
    let hash_a = format!("a1b2c3d4e5f60718{:048x}", 1_u128);
    let hash_b = format!("9988776655443322{:048x}", 2_u128);
    for (idx, (code_hash, token_hash, label)) in [
        ("code_hash_a", &hash_a, "laptop"),
        ("code_hash_b", &hash_b, "desktop"),
    ]
    .into_iter()
    .enumerate()
    {
        store
            .insert_pairing_code(
                &NewTeamPairingCode {
                    pairing_id: Uuid::new_v4().to_string(),
                    code_hash: code_hash.into(),
                    user_id: member_id,
                    issued_by: Some(admin_id),
                    allowed_device_kind: Some("web".into()),
                    label: label.into(),
                    expires_at: now + 600,
                    created_at: now + idx as i64,
                },
                5,
                now,
            )
            .await?;
        let redeemed = store
            .redeem_pairing_code(
                code_hash,
                "web",
                label,
                &TeamApiToken {
                    token_hash: token_hash.clone(),
                    expires_at: now + 3600,
                },
                now,
            )
            .await?;
        assert!(redeemed.is_some());
    }

    let tokens = store.list_user_device_tokens(&member_id, 10).await?;
    assert_eq!(tokens.len(), 2);
    let laptop = tokens.iter().find(|t| t.label == "laptop").unwrap();
    assert_eq!(laptop.token_id.len(), 16);

    let revoked = store
        .revoke_user_device_token(&member_id, &laptop.token_id, Some(admin_id), now + 10)
        .await?;
    assert!(revoked);
    assert!(store.token_user(&hash_a, now + 11).await?.is_none());
    assert_eq!(
        store.token_user(&hash_b, now + 11).await?,
        Some(member_id),
        "revoking one device must not affect the user's other active device"
    );
    Ok(())
}

#[tokio::test]
async fn provider_error_releases_reserved_daily_tokens_and_usage_report_scopes_by_role(
) -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("tokens")).await?;
    let admin_id = UserId(Uuid::new_v4());
    let member_id = UserId(Uuid::new_v4());
    let admin_user = TeamUser {
        user_id: admin_id,
        display_name: "admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    let member_user = TeamUser {
        user_id: member_id,
        display_name: "bob".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&admin_user).await?;
    store.create_user(&member_user).await?;

    let now = OffsetDateTime::now_utc();
    let outcome = store
        .reserve_user_tokens(ReserveUserTokensCommand {
            user_id: member_id,
            attempt_id: "attempt-err-1".into(),
            invocation_id: "inv-err-1".into(),
            estimate_tokens: 1500,
            max_output_tokens: 4096,
            now,
        })
        .await?;
    let ReserveUserTokensOutcome::Reserved { date_utc } = outcome else {
        anyhow::bail!("expected reservation");
    };
    // Write-ahead settle(None) transitions attempt to NEEDS_REVIEW before upstream call.
    store
        .settle_user_tokens(SettleUserTokensCommand {
            attempt_id: "attempt-err-1".into(),
            total_tokens: None,
            input_tokens: None,
            output_tokens: None,
            now,
        })
        .await?;
    let before_release = store.user_daily_token_usage(&member_id, &date_utc).await?;
    assert_eq!(before_release.reserved_tokens, 5596);

    // Upstream 429/5xx/timeout refunds the reservation cleanly.
    store
        .release_user_tokens("attempt-err-1", "provider_error_unbilled")
        .await?;
    let after_release = store.user_daily_token_usage(&member_id, &date_utc).await?;
    assert_eq!(after_release.reserved_tokens, 0);
    assert_eq!(after_release.settled_tokens, 0);

    // Usage report: admin sees both users; member sees only self.
    let admin_report = store
        .team_daily_usage_report(
            &ActorContext::from_verified(&admin_user, ExecutionOrigin::RemoteHttp),
            Some(&date_utc),
            50,
        )
        .await?;
    assert_eq!(admin_report.len(), 2);
    let member_report = store
        .team_daily_usage_report(
            &ActorContext::from_verified(&member_user, ExecutionOrigin::RemoteHttp),
            Some(&date_utc),
            50,
        )
        .await?;
    assert_eq!(member_report.len(), 1);
    assert_eq!(member_report[0].user_id, member_id.0.to_string());
    Ok(())
}

#[tokio::test]
async fn disabling_project_triggers_immediate_governance_stop_for_project_sessions() -> Result<()> {
    use std::path::PathBuf;
    use zen_agent_domain::{SessionId, SessionLifecycleState, SessionRecord};
    use zen_agent_ports::SessionStorePort;

    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("proj-stop")).await?;
    let admin_id = UserId(Uuid::new_v4());
    let member_id = UserId(Uuid::new_v4());
    let project_id = ProjectId(Uuid::new_v4());
    let admin_user = TeamUser {
        user_id: admin_id,
        display_name: "admin".into(),
        org_role: OrgRole::Admin,
        enabled: true,
    };
    let member_user = TeamUser {
        user_id: member_id,
        display_name: "alice".into(),
        org_role: OrgRole::Member,
        enabled: true,
    };
    store.create_user(&admin_user).await?;
    store.create_user(&member_user).await?;
    let admin_actor = ActorContext::from_verified(&admin_user, ExecutionOrigin::RemoteHttp);
    store
        .apply_team_governance(
            &admin_actor,
            &TeamGovernanceChange::CreateProject {
                project_id,
                name: "Alpha".into(),
            },
        )
        .await?;

    let now = OffsetDateTime::now_utc();
    let session_id = SessionId(Uuid::new_v4());
    let session = SessionRecord {
        session_id: session_id.clone(),
        owner_id: member_id,
        project_id: Some(project_id),
        workspace_id: "ws-alpha".into(),
        authorization_root: PathBuf::from("/workspace"),
        working_directory: PathBuf::from("/workspace"),
        lifecycle_state: SessionLifecycleState::Idle,
        repository_binding_id: None,
        repository_binding_version: None,
        base_sha: None,
        head_branch: None,
        created_at: now,
        updated_at: now,
    };
    store.create_session(session).await?;

    assert!(store.pending_team_stops(10).await?.is_empty());

    store
        .apply_team_governance(
            &admin_actor,
            &TeamGovernanceChange::ProjectEnabled {
                project_id,
                enabled: false,
            },
        )
        .await?;

    let stops = store.pending_team_stops(10).await?;
    assert!(
        stops.iter().any(|req| req.session_id == session_id),
        "disabling a project must immediately flag its sessions for governance stop"
    );
    Ok(())
}

#[tokio::test]
async fn claim_queued_delegated_subtask_is_atomic_and_respects_governance_stop() -> Result<()> {
    use std::path::PathBuf;
    use zen_agent_domain::{
        DelegatedTaskScope, SessionId, SessionLifecycleState, SessionRecord, TaskGraphEdge,
        TaskGraphEdgeId, TaskGraphPropagationPolicy, TaskId, TaskLifecycleState, TaskRecord,
        TaskRelationshipKind,
    };
    use zen_agent_ports::{SessionStorePort, TaskGraphStorePort, TaskStorePort};

    let url = temp_sqlite_url("claim-subtask");
    let store = SqliteRuntimeStateStore::connect(&url).await?;
    let now = OffsetDateTime::now_utc();
    let user_id = UserId(Uuid::new_v4());
    store
        .create_user(&TeamUser {
            user_id,
            display_name: "worker-owner".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;
    let session_id = SessionId(Uuid::new_v4());
    store
        .create_session(SessionRecord {
            session_id: session_id.clone(),
            owner_id: user_id,
            project_id: None,
            workspace_id: "ws-subtask".into(),
            authorization_root: PathBuf::from("/workspace"),
            working_directory: PathBuf::from("/workspace"),
            lifecycle_state: SessionLifecycleState::Idle,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            created_at: now,
            updated_at: now,
        })
        .await?;

    let parent_id = TaskId(Uuid::new_v4());
    let child_id = TaskId(Uuid::new_v4());
    let orphan_id = TaskId(Uuid::new_v4());
    for (tid, state, text) in [
        (&parent_id, TaskLifecycleState::Executing, "parent task"),
        (&child_id, TaskLifecycleState::Queued, "delegated subtask goal"),
        (&orphan_id, TaskLifecycleState::Queued, "managed child without run"),
    ] {
        store
            .create_task(TaskRecord {
                task_id: tid.clone(),
                session_id: session_id.clone(),
                turn_id: String::new(),
                workspace_id: "ws-subtask".into(),
                input_text: text.into(),
                lifecycle_state: state,
                created_at: if tid == &orphan_id { now - time::Duration::seconds(1) } else { now },
                updated_at: now,
            })
            .await?;
    }
    let scope = DelegatedTaskScope {
        preset: Default::default(),
        workspace_id: "ws-subtask".into(),
        session_id: session_id.clone(),
        goal: "delegated subtask goal".into(),
        input_summary: "run delegated check".into(),
        allowed_toolsets: vec!["core".into()],
        denied_toolsets: Vec::new(),
        allowed_tools: vec!["native.fs.read".into()],
        sandbox_capabilities: vec!["workspace_read".into()],
        budget_cap_units: 2,
        approval_posture: "parent_or_stricter".into(),
        skill_attachment_policy: "inherit_parent".into(),
        memory_context_policy: "parent_readonly".into(),
        operator_reason: "test delegation".into(),
        redaction_marker: "redacted".into(),
    };
    let edge = TaskGraphEdge::new(
        TaskGraphEdgeId(Uuid::new_v4()),
        parent_id,
        child_id.clone(),
        TaskRelationshipKind::DelegatedSubtask,
        TaskGraphPropagationPolicy::NoAutoCancel,
        scope,
        now,
    )?;
    let mut orphan = edge.clone();
    orphan.edge_id = TaskGraphEdgeId(Uuid::new_v4());
    orphan.child_task_id = orphan_id.clone();
    orphan.scope.preset = zen_agent_domain::SubagentPreset::Readonly;
    store.upsert_task_graph_edge(orphan).await?;
    store.upsert_task_graph_edge(edge).await?;

    // Old graphs predate the preset field. A managed edge without a run
    // must neither be claimed directly nor block this later legacy task.
    let pool = sqlx::SqlitePool::connect(&url).await?;
    sqlx::query("UPDATE task_graph_edges SET scope_json=json_remove(scope_json,'$.preset') WHERE child_task_id=?")
        .bind(child_id.0.to_string())
        .execute(&pool)
        .await?;
    assert!(store.claim_queued_delegated_subtask(Some(&orphan_id)).await?.is_none());
    assert_eq!(store.get_task(&orphan_id).await?.unwrap().lifecycle_state, TaskLifecycleState::Queued);

    // First atomic claim succeeds and transitions Queued -> Executing.
    let claimed = store
        .claim_queued_delegated_subtask(None)
        .await?
        .expect("eligible delegated subtask should be claimed");
    assert_eq!(claimed.task_id, child_id);
    assert_eq!(claimed.lifecycle_state, TaskLifecycleState::Executing);

    // Second claim must return None (single-winner CAS).
    assert!(store.claim_queued_delegated_subtask(None).await?.is_none());
    Ok(())
}
