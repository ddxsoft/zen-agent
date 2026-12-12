use anyhow::Result;
use sqlx::{Connection, SqliteConnection};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    DelegatedTaskPlanDecision, DelegatedTaskPlanState, SessionId, SubagentResourceLimit, TaskId,
};
use zen_agent_ports::{
    CreateDelegatedPlan, DelegatedExecutionLimits, DelegationParent, ReviewDelegatedPlan,
    TaskDelegationPlanStorePort,
};

pub async fn active_parent() -> Result<(
    tempfile::TempDir,
    SqliteRuntimeStateStore,
    SqliteConnection,
    CreateDelegatedPlan,
)> {
    let temporary = tempfile::tempdir()?;
    let path = temporary.path().join("runtime.sqlite");
    let database = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    let store = SqliteRuntimeStateStore::connect(&database).await?;
    let mut db = SqliteConnection::connect(&database).await?;
    let create = seed_parent(&mut db, OffsetDateTime::UNIX_EPOCH + Duration::days(20_000)).await?;
    Ok((temporary, store, db, create))
}

pub async fn seed_parent(db: &mut SqliteConnection, now: OffsetDateTime) -> Result<CreateDelegatedPlan> {
    seed_parent_for_owner(db, now, Uuid::nil()).await
}

pub async fn seed_parent_for_owner(
    db: &mut SqliteConnection,
    now: OffsetDateTime,
    owner_id: Uuid,
) -> Result<CreateDelegatedPlan> {
    let parent = DelegationParent {
        task_id: TaskId(Uuid::new_v4()),
        session_id: SessionId(Uuid::new_v4()),
        turn_id: Uuid::new_v4(),
        owner_id,
    };
    let expires_at_us = (now + Duration::seconds(120)).unix_timestamp() * 1_000_000;
    let at = now.format(&time::format_description::well_known::Rfc3339)?;
    let authorization_root = format!("workspace/{}", parent.session_id.0);
    sqlx::query("INSERT INTO sessions (session_id,owner_id,workspace_id,lifecycle_state,created_at,updated_at,
                                       authorization_root,working_directory)
                 VALUES (?1,?2,'workspace','IDLE',?3,?3,?4,?4)")
        .bind(parent.session_id.0.to_string()).bind(parent.owner_id.to_string()).bind(&at)
        .bind(authorization_root).execute(&mut *db).await?;
    sqlx::query(
        "INSERT INTO tasks (task_id,session_id,turn_id,workspace_id,input_text,lifecycle_state,
                                   created_at,updated_at,subagent_preset,owner_id)
                 VALUES (?1,?2,?3,'workspace','parent','EXECUTING',?4,?4,'readonly',?5)",
    )
    .bind(parent.task_id.0.to_string())
    .bind(parent.session_id.0.to_string())
    .bind(parent.turn_id.to_string())
    .bind(&at)
    .bind(owner_id.to_string())
    .execute(&mut *db)
    .await?;
    let create = CreateDelegatedPlan {
        parent,
        tool_call_id: "call-0".into(),
        title: "Read the source".into(),
        task: "Find the source location.".into(),
        context: String::new(),
        allowed_tools: vec!["native.fs.read".into(), "native.fs.write".into()],
        execution: DelegatedExecutionLimits {
            model_route_json: r#"{"model":"fixture"}"#.into(),
            policy_digest: "fixture-policy".into(),
            parent_deadline_us: expires_at_us + 300_000_000,
            parent_limit: SubagentResourceLimit {
                model_steps: 8,
                input_tokens: 8000,
                output_tokens: 2000,
            },
            child_limit: SubagentResourceLimit {
                model_steps: 4,
                input_tokens: 4000,
                output_tokens: 1000,
            },
            root_limit: None,
            child_wall_clock_secs: 300,
        },
        now,
        expires_at_us,
        max_children: 4,
        research: None,
    };
    Ok(create)
}

pub fn review_request(
    create: &CreateDelegatedPlan,
    plan_id: zen_agent_domain::DelegatedTaskPlanId,
    decision: DelegatedTaskPlanDecision,
) -> ReviewDelegatedPlan {
    ReviewDelegatedPlan {
        plan_id,
        session_id: create.parent.session_id.clone(),
        owner_id: create.parent.owner_id,
        decision,
        review_reason: "fixture decision".into(),
        now: create.now,
    }
}

pub async fn approve_children(
    store: &SqliteRuntimeStateStore,
    create: &CreateDelegatedPlan,
    count: u32,
) -> Result<()> {
    for index in 0..count {
        let mut request = create.clone();
        request.tool_call_id = format!("child-{index}");
        let plan = store.create_delegated_plan_atomically(request).await?;
        let result = store
            .review_delegated_plan_atomically(review_request(
                create,
                plan.plan_id,
                DelegatedTaskPlanDecision::Approve,
            ))
            .await?;
        assert_eq!(result.state, DelegatedTaskPlanState::Approved);
    }
    Ok(())
}
