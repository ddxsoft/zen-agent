use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExecutionOrigin, FollowUpTask, FollowUpTaskId, HistoryAccessScope, HistorySearch,
    MemoryDepositionAdmission, MemoryDepositionCandidate, MemoryDepositionKind,
    MemoryDepositionSource, MemoryDepositionState, MemoryRecallQuery, MemoryRecord, MemoryScope,
    OrgRole, RetrievalOwner, ScheduleIntentId, ScheduleIntentRecurrence, ScheduledAutomationRun,
    ScheduledAutomationRunId, ScheduledAutomationRunKind, ScheduledAutomationRunState,
    SessionAuthorityRestriction, SessionId, SessionLifecycleState, SessionRecord, StewardshipGoal,
    StewardshipGoalId, TeamUser, UserId, WatchTrigger, Workspace, WorkspaceId,
};
use zen_agent_ports::{
    HistoryStorePort, MemoryDepositionStorePort, MemoryStorePort,
    RecurringTriggerOccurrenceReservationOutcome, RecurringTriggerOccurrenceReservationRequest,
    ScheduledAutomationClaimRequest, SessionStorePort, StewardshipStorePort, TeamIdentityStorePort,
    WorkspaceStorePort,
};

fn temp_sqlite_url(tag: &str) -> String {
    let dir = std::env::temp_dir().join(format!("zen-m2-5-{tag}-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    format!("sqlite://{}", dir.join("state.sqlite3").display())
}

#[tokio::test]
async fn memory_deposition_attributes_team_session_owner_and_isolates_recall() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("memory")).await?;
    let now = OffsetDateTime::now_utc();
    let user_a = UserId(Uuid::new_v4());
    let user_b = UserId(Uuid::new_v4());
    for (uid, name) in [(user_a, "alice"), (user_b, "bob")] {
        store
            .create_user(&TeamUser {
                user_id: uid,
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
    }
    let ws_a = "team-ws-a";
    store
        .create_workspace(&Workspace {
            workspace_id: WorkspaceId(ws_a.into()),
            owner_id: user_a,
            project_id: None,
            name: "Alice Workspace".into(),
            container_image: "zen-session:test".into(),
            is_default: false,
            archived: false,
        })
        .await?;
    let sess_a = SessionId(Uuid::new_v4());
    let root = std::env::temp_dir().join(format!("zen-m2-5-root-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    store
        .create_session(SessionRecord {
            session_id: sess_a.clone(),
            workspace_id: ws_a.into(),
            owner_id: user_a,
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            lifecycle_state: SessionLifecycleState::Idle,
            authorization_root: root.clone(),
            working_directory: root,
            created_at: now,
            updated_at: now,
        })
        .await?;

    // 1. Session-scoped create_memory resolves Team owner_id from sessions.
    let session_mem = store
        .create_memory(MemoryRecord::new_session(
            ws_a.into(),
            sess_a.clone(),
            None,
            "Session note".into(),
            "Session working note beta42".into(),
            now,
        ))
        .await?;

    // 2. Workspace-scoped automatic deposition resolves Team owner_id from team_workspaces.
    let memory = MemoryRecord::new_workspace(
        ws_a.into(),
        "Runbook secret".into(),
        "Deploy token rotation checklist alpha99".into(),
        now,
    );
    let duplicate_key = zen_agent_domain::derive_memory_deposition_duplicate_key_v2(
        ws_a,
        &MemoryScope::Workspace,
        MemoryDepositionKind::ProjectFact,
        "runbook",
        &memory.content,
    )?;
    let candidate = MemoryDepositionCandidate {
        candidate_id: zen_agent_domain::MemoryDepositionCandidateId(Uuid::new_v4()),
        workspace_id: ws_a.into(),
        scope: MemoryScope::Workspace,
        kind: MemoryDepositionKind::ProjectFact,
        state: MemoryDepositionState::Accepted,
        source: MemoryDepositionSource::RuntimeEventRange,
        rule_sub_key: Some("runbook".into()),
        duplicate_key,
        title_preview: memory.title.clone(),
        content_preview: memory.content.clone(),
        confidence_label: "high".into(),
        importance_signal: None,
        reason: "extracted".into(),
        source_event_ids: vec![],
        source_sequence_start: Some(1),
        source_sequence_end: Some(1),
        skip_reason: None,
        degraded_reason: None,
        accepted_memory_id: Some(memory.memory_id.clone()),
        created_at: now,
        updated_at: now,
    };
    let receipt = store
        .admit_memory_deposition(MemoryDepositionAdmission {
            candidate,
            accepted_memory: Some(memory.clone()),
        })
        .await?;
    assert!(receipt.inserted);

    let query_a = MemoryRecallQuery {
        owner_id: user_a,
        workspace_id: ws_a.into(),
        session_id: Some(sess_a.clone()),
        scopes: vec![MemoryScope::Workspace, MemoryScope::Session],
        external_scope: None,
        prompt: "alpha99".into(),
        limit: 8,
        char_budget: 2048,
        min_score: Some(1),
        now,
    };
    assert!(store
        .get_memory_for_owner(&query_a, &memory.memory_id)
        .await?
        .is_some());
    assert!(store
        .get_memory_for_owner(&query_a, &session_mem.memory_id)
        .await?
        .is_some());

    let query_b = MemoryRecallQuery {
        owner_id: user_b,
        ..query_a.clone()
    };
    assert!(
        store
            .get_memory_for_owner(&query_b, &memory.memory_id)
            .await?
            .is_none(),
        "user B must not see user A's deposited memory"
    );

    let query_local = MemoryRecallQuery {
        owner_id: UserId::local_single_user(),
        ..query_a
    };
    assert!(
        store
            .get_memory_for_owner(&query_local, &memory.memory_id)
            .await?
            .is_none(),
        "team deposited memory must not be attributed to local_single_user"
    );
    assert!(
        store
            .get_memory_for_owner(&query_local, &session_mem.memory_id)
            .await?
            .is_none(),
        "team session memory must not be attributed to local_single_user"
    );
    Ok(())
}

#[tokio::test]
async fn history_search_allows_team_remote_http_sessions_for_same_owner() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("history")).await?;
    let now = OffsetDateTime::now_utc();
    let user_a = UserId(Uuid::new_v4());
    store
        .create_user(&TeamUser {
            user_id: user_a,
            display_name: "alice".into(),
            org_role: OrgRole::Member,
            enabled: true,
        })
        .await?;

    let sess_1 = SessionId(Uuid::new_v4());
    let root = std::env::temp_dir().join(format!("zen-m2-5-hist-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    store
        .create_session(SessionRecord {
            session_id: sess_1.clone(),
            workspace_id: "ws-team".into(),
            owner_id: user_a,
            project_id: None,
            repository_binding_id: None,
            repository_binding_version: None,
            base_sha: None,
            head_branch: None,
            lifecycle_state: SessionLifecycleState::Idle,
            authorization_root: root.clone(),
            working_directory: root,
            created_at: now,
            updated_at: now,
        })
        .await?;
    let latched = store
        .restrict_session_ingress(&sess_1, Some(ExecutionOrigin::RemoteHttp))
        .await?;
    assert_eq!(
        latched,
        SessionAuthorityRestriction::Restricted(ExecutionOrigin::RemoteHttp)
    );

    let scope = HistoryAccessScope {
        owner: RetrievalOwner {
            user_id: user_a,
            project_id: None,
            workspace_id: "ws-team".into(),
            session_id: sess_1.clone(),
            task_id: Uuid::new_v4().to_string(),
            turn_id: Uuid::new_v4().to_string(),
            authorization_digest: "digest".into(),
        },
        allowed_session_ids: vec![sess_1],
    };
    let page = store
        .search(
            &scope,
            &HistorySearch {
                query: "hello".into(),
                session_id: None,
                role: None,
                after: None,
                before: None,
                limit: 5,
                cursor: None,
            },
        )
        .await?;
    assert!(page.hits.is_empty());
    Ok(())
}

#[tokio::test]
async fn scheduler_claim_skips_disabled_team_users_and_archived_workspaces() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("scheduler")).await?;
    let now = OffsetDateTime::now_utc();
    let active_user = UserId(Uuid::new_v4());
    let disabled_user = UserId(Uuid::new_v4());
    for (uid, enabled) in [(active_user, true), (disabled_user, false)] {
        store
            .create_user(&TeamUser {
                user_id: uid,
                display_name: if enabled { "active" } else { "disabled" }.into(),
                org_role: OrgRole::Member,
                enabled,
            })
            .await?;
    }

    let active_ws = WorkspaceId("ws-active".into());
    let disabled_ws = WorkspaceId("ws-disabled-user".into());
    let archived_ws = WorkspaceId("ws-archived".into());
    for (ws, owner, archived) in [
        (&active_ws, active_user, false),
        (&disabled_ws, disabled_user, false),
        (&archived_ws, active_user, true),
    ] {
        store
            .create_workspace(&Workspace {
                workspace_id: ws.clone(),
                owner_id: owner,
                project_id: None,
                name: ws.0.clone(),
                container_image: "zen-session:test".into(),
                is_default: false,
                archived,
            })
            .await?;
    }

    let mut run_ids = Vec::new();
    for ws in [&active_ws, &disabled_ws, &archived_ws] {
        let goal = store
            .upsert_goal(StewardshipGoal::new(
                StewardshipGoalId(Uuid::new_v4()),
                ws.0.clone(),
                "Daily check",
                "Check status",
                "team",
                now,
            ))
            .await?;
        let follow_up = store
            .upsert_follow_up(FollowUpTask::new(
                FollowUpTaskId(Uuid::new_v4()),
                goal.goal_id.clone(),
                SessionId(Uuid::new_v4()),
                "run check",
                now,
            ))
            .await?;
        let due = now - Duration::minutes(1);
        let trigger = store
            .upsert_watch_trigger(WatchTrigger::recurring_time_due(
                Uuid::new_v4(),
                goal.goal_id.clone(),
                follow_up.follow_up_task_id.clone(),
                ScheduleIntentId(Uuid::new_v4()),
                ScheduleIntentRecurrence::Daily { hour: 9, minute: 0 },
                "UTC",
                due,
                now - Duration::minutes(2),
            ))
            .await?;
        let reservation = ScheduledAutomationRun {
            scheduled_automation_run_id: ScheduledAutomationRunId(Uuid::new_v4()),
            workspace_id: ws.0.clone(),
            goal_id: goal.goal_id,
            follow_up_task_id: follow_up.follow_up_task_id,
            watch_trigger_id: trigger.watch_trigger_id.clone(),
            origin_schedule_intent_id: trigger.origin_schedule_intent_id,
            trigger_run_count: 1,
            kind: ScheduledAutomationRunKind::DraftOnly,
            state: ScheduledAutomationRunState::Pending,
            dedupe_key: format!("dedupe-{}", ws.0),
            action_summary: "check".into(),
            autonomy_level: "DRAFT_ONLY".into(),
            autonomy_decision_kind: "ALLOWED".into(),
            scheduler_gate_policy: "NORMAL".into(),
            scheduler_gate_reason: String::new(),
            prompt_guard_verdict: "ALLOW".into(),
            approval_request_id: None,
            delivery_attempt_id: None,
            tool_call_id: None,
            draft_task_id: None,
            audit_event_id: None,
            blocked_reason: String::new(),
            degraded_reason: String::new(),
            created_at: due,
            updated_at: due,
        };
        let outcome = store
            .reserve_recurring_trigger_occurrence(RecurringTriggerOccurrenceReservationRequest {
                watch_trigger_id: trigger.watch_trigger_id,
                expected_run_count: 0,
                occurrence_due_at: due,
                next_due_at: now + Duration::days(1),
                fired_at: due,
                fire_reason: "due".into(),
                degraded_reason: String::new(),
                reservation,
            })
            .await?;
        let RecurringTriggerOccurrenceReservationOutcome::Reserved { run, .. } = outcome else {
            anyhow::bail!("expected reserved occurrence");
        };
        run_ids.push((ws.0.clone(), run.scheduled_automation_run_id));
    }

    let claimed = store
        .claim_scheduled_automation_runs(ScheduledAutomationClaimRequest {
            workspace_id: None,
            holder_id: "worker-1".into(),
            limit: 10,
            max_attempts: 3,
            lease_ttl: Duration::seconds(30),
            execution_timeout: Duration::seconds(60),
            due_before: now,
            now,
        })
        .await?;
    assert_eq!(
        claimed.len(),
        1,
        "only the active enabled user's unarchived workspace run may be claimed"
    );
    assert_eq!(claimed[0].run.workspace_id, active_ws.0);
    assert_eq!(claimed[0].run.scheduled_automation_run_id, run_ids[0].1);
    Ok(())
}

#[tokio::test]
async fn user_scoped_memory_deposition_and_prefix_queries_are_owner_isolated() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_url("user-mem-iso")).await?;
    let now = OffsetDateTime::now_utc();
    let user_a = UserId(Uuid::new_v4());
    let user_b = UserId(Uuid::new_v4());
    for (uid, name, ws_id) in [
        (user_a, "alice", "ws-alice"),
        (user_b, "bob", "ws-bob"),
    ] {
        store
            .create_user(&TeamUser {
                user_id: uid,
                display_name: name.into(),
                org_role: OrgRole::Member,
                enabled: true,
            })
            .await?;
        store
            .create_workspace(&Workspace {
                workspace_id: WorkspaceId(ws_id.into()),
                owner_id: uid,
                project_id: None,
                name: ws_id.into(),
                container_image: "zen-session:test".into(),
                is_default: false,
                archived: false,
            })
            .await?;
    }

    // Both Team users deposit identical MemoryScope::User content; duplicate_key must partition by owner.
    let shared_content = "Always format Rust code with cargo fmt".to_owned();
    let mem_a = MemoryRecord::new_user("Tool rule: rustfmt".into(), shared_content.clone(), now);
    let mem_b = MemoryRecord::new_user("Tool rule: rustfmt".into(), shared_content.clone(), now);
    let raw_v2_key = zen_agent_domain::derive_memory_deposition_duplicate_key_v2(
        "user",
        &MemoryScope::User,
        MemoryDepositionKind::Preference,
        "fmt",
        &shared_content,
    )?;

    for (ws_id, mem) in [("ws-alice", &mem_a), ("ws-bob", &mem_b)] {
        let candidate = MemoryDepositionCandidate {
            candidate_id: zen_agent_domain::MemoryDepositionCandidateId(Uuid::new_v4()),
            workspace_id: ws_id.into(),
            scope: MemoryScope::User,
            kind: MemoryDepositionKind::Preference,
            state: MemoryDepositionState::Accepted,
            source: MemoryDepositionSource::RuntimeEventRange,
            rule_sub_key: Some("fmt".into()),
            duplicate_key: raw_v2_key.clone(),
            title_preview: mem.title.clone(),
            content_preview: mem.content.clone(),
            confidence_label: "high".into(),
            importance_signal: None,
            reason: "extracted".into(),
            source_event_ids: vec![],
            source_sequence_start: Some(1),
            source_sequence_end: Some(1),
            skip_reason: None,
            degraded_reason: None,
            accepted_memory_id: Some(mem.memory_id.clone()),
            created_at: now,
            updated_at: now,
        };
        let receipt = store
            .admit_memory_deposition(MemoryDepositionAdmission {
                candidate,
                accepted_memory: Some(mem.clone()),
            })
            .await?;
        assert!(
            receipt.inserted,
            "distinct team users depositing identical user-scope memory must not collide"
        );
    }

    // Owner-scoped prefix and ID queries must return strictly each user's own row.
    let a_rules = store
        .list_user_memories_by_title_prefix_for_owner(&user_a, "ws-alice", None, "Tool rule:")
        .await?;
    let b_rules = store
        .list_user_memories_by_title_prefix_for_owner(&user_b, "ws-bob", None, "Tool rule:")
        .await?;
    assert_eq!(a_rules.len(), 1);
    assert_eq!(a_rules[0].memory_id, mem_a.memory_id);
    assert_eq!(b_rules.len(), 1);
    assert_eq!(b_rules[0].memory_id, mem_b.memory_id);

    let cross_fetch = store
        .get_memories_by_ids_for_owner(&user_a, &[mem_a.memory_id.clone(), mem_b.memory_id.clone()])
        .await?;
    assert_eq!(cross_fetch.len(), 1);
    assert_eq!(cross_fetch[0].memory_id, mem_a.memory_id);
    Ok(())
}
