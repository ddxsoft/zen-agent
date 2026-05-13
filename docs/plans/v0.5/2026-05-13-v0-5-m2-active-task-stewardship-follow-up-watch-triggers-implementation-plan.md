# v0.5-M2 Active Task Stewardship Follow-Up Watch Triggers Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build the `V0.5-M2` active task stewardship baseline: service-owned goals, follow-up tasks, watch triggers, goal memory links, scheduler evaluation, manual resume/cancel/explain workflow, and thin gRPC/CLI/TUI control surfaces.

**Architecture:** Add a new `stewardship` domain and persistence surface beside the already landed M1 channel substrate. Stewardship state is owned by `zen-agent-service`; channels, CLI, and TUI can observe or request state transitions through the control plane, but they never own goal, follow-up, trigger, runtime, approval, profile, skill, or autonomy truth.

**Tech Stack:** Rust workspace, Tokio, async-trait, sqlx SQLite, tonic/prost gRPC, existing `zen-agent-domain` / `ports` / `adapters` / `app` / `proto` / `service` / `cli` / `tui` crates.

## Current Baseline

This plan assumes `V0.5-M1` has already landed:

- `crates/zen-agent-domain/src/channel.rs`
- `crates/zen-agent-ports/src/channel_store.rs`
- `crates/zen-agent-adapters/src/sqlite/channel_store.rs`
- `crates/zen-agent-app/src/channel_ingress.rs`
- `crates/zen-agent-app/src/channel_delivery.rs`
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` `ChannelControl`
- `bins/zen-agent-cli` channel commands
- `bins/zen-agent-tui` channel diagnostics

M2 must build on this without reopening M1 ownership boundaries.

## Boundaries

This plan implements only `V0.5-M2`.

In scope:

- `StewardshipGoal`, `FollowUpTask`, `WatchTrigger`, `GoalMemoryLink`, and terminal/cancel/explain state
- service-owned SQLite persistence for goals, follow-ups, triggers, and goal memory links
- app-level creation, listing, inspection, cancel, close, manual resume, and explanation workflows
- scheduler tick that evaluates due time triggers and manual triggers conservatively
- channel-aware follow-up creation using M1 channel/thread/session binding context
- goal memory links to runtime task outcome and existing v0.4 experience/profile/skill evidence
- gRPC/CLI/TUI thin-client surfaces for list/inspect/create/cancel/close/explain
- regression checks proving M1 channel ingress and v0.4 learning/profile/skill lifecycle behavior still pass

Out of scope:

- `V0.5-M3` autonomy level engine, delegation scope enforcement, revocation store, audit trail, and scoped autonomous action
- real background daemon scheduling loop beyond an explicit `tick` method and test helper
- browser, voice, ACP, MCP, plugin marketplace, multi-tenant governance, or unbounded autonomous execution
- real Feishu/Email network sends

## Data Model Notes

Use service-owned identifiers:

- `StewardshipGoalId(Uuid)`
- `FollowUpTaskId(Uuid)`
- `WatchTriggerId(Uuid)`
- `GoalMemoryLinkId(Uuid)`

Recommended enum string values:

- `StewardshipGoalState`: `ACTIVE`, `CLOSED`, `CANCELED`
- `FollowUpTaskState`: `PENDING`, `READY`, `RUNNING`, `COMPLETED`, `CANCELED`, `BLOCKED`
- `WatchTriggerKind`: `TIME`, `CHANNEL_MESSAGE`, `TASK_OUTCOME`, `MANUAL`
- `WatchTriggerState`: `ACTIVE`, `FIRED`, `CANCELED`
- `GoalMemoryLinkKind`: `EXPERIENCE_RECORD`, `PROFILE_FACT`, `SKILL_VERSION`, `TASK`

M2 must not use M3 autonomy terms as executable policy. If a field needs to reserve future policy context, name it `stewardship_scope` or `allowed_action_summary`, not `delegation_scope`.

## Task 1: Stewardship Domain Vocabulary

**Files:**

- Create: `crates/zen-agent-domain/src/stewardship.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Test: `crates/zen-agent-domain/tests/stewardship_domain_smoke.rs`

**Step 1: Write the failing domain smoke test**

Create `crates/zen-agent-domain/tests/stewardship_domain_smoke.rs`:

```rust
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkKind,
    SessionId, StewardshipGoal, StewardshipGoalId, StewardshipGoalState, TaskId, WatchTrigger,
    WatchTriggerKind, WatchTriggerState,
};

#[test]
fn stewardship_domain_validates_goal_followup_trigger_and_memory_link_contract() {
    let now = OffsetDateTime::now_utc();
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "default",
        "Track project reply",
        "Prepare a response when the customer replies.",
        "Draft only; ask before external send.",
        now,
    );
    assert_eq!(goal.state, StewardshipGoalState::Active);
    assert!(goal.validate().is_ok());

    let follow_up = FollowUpTask::new(
        FollowUpTaskId(Uuid::new_v4()),
        goal.goal_id.clone(),
        SessionId(Uuid::new_v4()),
        "Wait for customer reply and draft response",
        now,
    );
    assert_eq!(follow_up.state, FollowUpTaskState::Pending);
    assert!(follow_up.validate().is_ok());

    let trigger = WatchTrigger::time_due(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        follow_up.follow_up_task_id.clone(),
        now + Duration::minutes(30),
        now,
    );
    assert_eq!(trigger.kind, WatchTriggerKind::Time);
    assert_eq!(trigger.state, WatchTriggerState::Active);
    assert!(trigger.validate().is_ok());

    let link = GoalMemoryLink::new(
        Uuid::new_v4(),
        goal.goal_id.clone(),
        GoalMemoryLinkKind::Task,
        TaskId(Uuid::new_v4()),
        "initial task outcome",
        now,
    );
    assert!(link.validate().is_ok());
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-domain --test stewardship_domain_smoke -q`

Expected: FAIL with unresolved imports for the new stewardship types.

**Step 3: Implement minimal domain module**

Create `crates/zen-agent-domain/src/stewardship.rs` with:

- id newtypes listed in Data Model Notes
- enums with `as_str()` methods
- records `StewardshipGoal`, `FollowUpTask`, `WatchTrigger`, `GoalMemoryLink`
- constructors used by the smoke test
- `validate()` methods enforcing non-empty workspace id, title, summary, action summary, reason/source description, and valid trigger due time when kind is `TIME`
- state transition helpers:
  - `StewardshipGoal::close(now)`
  - `StewardshipGoal::cancel(reason, now)`
  - `FollowUpTask::mark_ready(reason, now)`
  - `FollowUpTask::cancel(reason, now)`
  - `FollowUpTask::complete(now)`
  - `WatchTrigger::fire(now)`
  - `WatchTrigger::cancel(reason, now)`

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod stewardship;
pub use stewardship::{
    FollowUpTask, FollowUpTaskId, FollowUpTaskState, GoalMemoryLink, GoalMemoryLinkId,
    GoalMemoryLinkKind, StewardshipGoal, StewardshipGoalId, StewardshipGoalState, WatchTrigger,
    WatchTriggerId, WatchTriggerKind, WatchTriggerState,
};
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-domain --test stewardship_domain_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/stewardship.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/stewardship_domain_smoke.rs
git commit -m "feat: add stewardship domain vocabulary"
```

## Task 2: Stewardship Store Port Contract

**Files:**

- Create: `crates/zen-agent-ports/src/stewardship_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Test: `crates/zen-agent-ports/tests/stewardship_ports_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/stewardship_ports_smoke.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, StewardshipGoal, StewardshipGoalId,
    WatchTrigger, WatchTriggerId,
};
use zen_agent_ports::StewardshipStorePort;

#[tokio::test]
async fn stewardship_store_port_covers_goals_followups_triggers_and_memory_links() -> Result<()> {
    struct PlaceholderStore;

    #[async_trait]
    impl StewardshipStorePort for PlaceholderStore {
        async fn upsert_goal(&self, goal: StewardshipGoal) -> Result<StewardshipGoal> { Ok(goal) }
        async fn get_goal(&self, _goal_id: &StewardshipGoalId) -> Result<Option<StewardshipGoal>> { Ok(None) }
        async fn list_goals(&self, _state: Option<&str>, _limit: usize) -> Result<Vec<StewardshipGoal>> { Ok(vec![]) }
        async fn upsert_follow_up(&self, follow_up: FollowUpTask) -> Result<FollowUpTask> { Ok(follow_up) }
        async fn get_follow_up(&self, _follow_up_task_id: &FollowUpTaskId) -> Result<Option<FollowUpTask>> { Ok(None) }
        async fn list_follow_ups_for_goal(&self, _goal_id: &StewardshipGoalId, _limit: usize) -> Result<Vec<FollowUpTask>> { Ok(vec![]) }
        async fn list_ready_follow_ups(&self, _limit: usize) -> Result<Vec<FollowUpTask>> { Ok(vec![]) }
        async fn upsert_watch_trigger(&self, trigger: WatchTrigger) -> Result<WatchTrigger> { Ok(trigger) }
        async fn get_watch_trigger(&self, _watch_trigger_id: &WatchTriggerId) -> Result<Option<WatchTrigger>> { Ok(None) }
        async fn list_active_watch_triggers_due_before(&self, _now: OffsetDateTime, _limit: usize) -> Result<Vec<WatchTrigger>> { Ok(vec![]) }
        async fn list_watch_triggers_for_goal(&self, _goal_id: &StewardshipGoalId, _limit: usize) -> Result<Vec<WatchTrigger>> { Ok(vec![]) }
        async fn record_goal_memory_link(&self, link: GoalMemoryLink) -> Result<GoalMemoryLink> { Ok(link) }
        async fn list_goal_memory_links(&self, _goal_id: &StewardshipGoalId, _limit: usize) -> Result<Vec<GoalMemoryLink>> { Ok(vec![]) }
    }

    fn assert_port<T: StewardshipStorePort>() {}
    assert_port::<PlaceholderStore>();

    let now = OffsetDateTime::now_utc();
    let goal = StewardshipGoal::new(
        StewardshipGoalId(Uuid::new_v4()),
        "default",
        "Track reply",
        "Wait for reply.",
        "Draft only.",
        now,
    );
    assert_eq!(goal.workspace_id, "default");
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-ports --test stewardship_ports_smoke -q`

Expected: FAIL with unresolved `StewardshipStorePort`.

**Step 3: Implement port**

Create `crates/zen-agent-ports/src/stewardship_store.rs` with the trait exactly matching the test.

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod stewardship_store;
pub use stewardship_store::StewardshipStorePort;
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-ports --test stewardship_ports_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports/src/stewardship_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/stewardship_ports_smoke.rs
git commit -m "feat: add stewardship store port"
```

## Task 3: SQLite Stewardship Persistence

**Files:**

- Create: `crates/zen-agent-adapters/src/sqlite/stewardship_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_stewardship_store_smoke.rs`

**Step 1: Write the failing SQLite smoke test**

Create `crates/zen-agent-adapters/tests/sqlite_stewardship_store_smoke.rs`:

```rust
use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    FollowUpTask, FollowUpTaskId, GoalMemoryLink, GoalMemoryLinkKind, SessionId, StewardshipGoal,
    StewardshipGoalId, TaskId, WatchTrigger,
};
use zen_agent_ports::StewardshipStorePort;

#[tokio::test]
async fn sqlite_stewardship_store_persists_goal_followup_trigger_and_memory_link() -> Result<()> {
    let db_url = temp_sqlite_database_url("stewardship-store");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;

    let goal = first
        .upsert_goal(StewardshipGoal::new(
            StewardshipGoalId(Uuid::new_v4()),
            "default",
            "Track customer reply",
            "Draft response after reply arrives.",
            "Draft only; ask before sending.",
            now,
        ))
        .await?;
    let follow_up = first
        .upsert_follow_up(FollowUpTask::new(
            FollowUpTaskId(Uuid::new_v4()),
            goal.goal_id.clone(),
            SessionId(Uuid::new_v4()),
            "Prepare draft after customer replies",
            now,
        ))
        .await?;
    let trigger = first
        .upsert_watch_trigger(WatchTrigger::time_due(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            follow_up.follow_up_task_id.clone(),
            now + Duration::minutes(15),
            now,
        ))
        .await?;
    first
        .record_goal_memory_link(GoalMemoryLink::new(
            Uuid::new_v4(),
            goal.goal_id.clone(),
            GoalMemoryLinkKind::Task,
            TaskId(Uuid::new_v4()),
            "source task",
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert!(reopened.get_goal(&goal.goal_id).await?.is_some());
    assert!(reopened.get_follow_up(&follow_up.follow_up_task_id).await?.is_some());
    assert!(reopened.get_watch_trigger(&trigger.watch_trigger_id).await?.is_some());
    assert_eq!(reopened.list_goal_memory_links(&goal.goal_id, 10).await?.len(), 1);
    assert_eq!(
        reopened
            .list_active_watch_triggers_due_before(now + Duration::hours(1), 10)
            .await?
            .len(),
        1
    );
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test sqlite_stewardship_store_smoke -q`

Expected: FAIL because schema and `StewardshipStorePort` implementation do not exist.

**Step 3: Add schema**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` to create:

- `stewardship_goals`
  - `goal_id TEXT PRIMARY KEY`
  - `workspace_id TEXT NOT NULL`
  - `title TEXT NOT NULL`
  - `success_criteria TEXT NOT NULL`
  - `stewardship_scope TEXT NOT NULL`
  - `state TEXT NOT NULL CHECK(state IN ('ACTIVE','CLOSED','CANCELED'))`
  - `close_reason TEXT NOT NULL DEFAULT ''`
  - `created_at TEXT NOT NULL`
  - `updated_at TEXT NOT NULL`
- `follow_up_tasks`
  - `follow_up_task_id TEXT PRIMARY KEY`
  - `goal_id TEXT NOT NULL`
  - `session_id TEXT NOT NULL`
  - `action_summary TEXT NOT NULL`
  - `state TEXT NOT NULL CHECK(state IN ('PENDING','READY','RUNNING','COMPLETED','CANCELED','BLOCKED'))`
  - `ready_reason TEXT NOT NULL DEFAULT ''`
  - `cancel_reason TEXT NOT NULL DEFAULT ''`
  - `created_at TEXT NOT NULL`
  - `updated_at TEXT NOT NULL`
- `watch_triggers`
  - `watch_trigger_id TEXT PRIMARY KEY`
  - `goal_id TEXT NOT NULL`
  - `follow_up_task_id TEXT NOT NULL`
  - `kind TEXT NOT NULL CHECK(kind IN ('TIME','CHANNEL_MESSAGE','TASK_OUTCOME','MANUAL'))`
  - `state TEXT NOT NULL CHECK(state IN ('ACTIVE','FIRED','CANCELED'))`
  - `due_at TEXT`
  - `channel_adapter_id TEXT NOT NULL DEFAULT ''`
  - `external_thread_id TEXT NOT NULL DEFAULT ''`
  - `task_id TEXT NOT NULL DEFAULT ''`
  - `fire_reason TEXT NOT NULL DEFAULT ''`
  - `cancel_reason TEXT NOT NULL DEFAULT ''`
  - `created_at TEXT NOT NULL`
  - `updated_at TEXT NOT NULL`
- `goal_memory_links`
  - `goal_memory_link_id TEXT PRIMARY KEY`
  - `goal_id TEXT NOT NULL`
  - `kind TEXT NOT NULL CHECK(kind IN ('EXPERIENCE_RECORD','PROFILE_FACT','SKILL_VERSION','TASK'))`
  - `source_id TEXT NOT NULL`
  - `source_description TEXT NOT NULL`
  - `created_at TEXT NOT NULL`

Add indexes:

- `idx_stewardship_goals_state_updated`
- `idx_follow_up_tasks_goal_updated`
- `idx_follow_up_tasks_state_updated`
- `idx_watch_triggers_due_state`
- `idx_watch_triggers_goal_updated`
- `idx_goal_memory_links_goal_created`

**Step 4: Implement SQLite store**

Create `crates/zen-agent-adapters/src/sqlite/stewardship_store.rs` implementing `StewardshipStorePort` for `SqliteRuntimeStateStore`.

Follow existing SQLite store patterns:

- reuse `format_timestamp` and `parse_timestamp` from `session_store`
- parse ids with `Uuid::parse_str`
- use enum `as_str()` for persistence
- map unknown enum strings to clear `anyhow!` errors
- `upsert_goal`, `upsert_follow_up`, and `upsert_watch_trigger` update mutable state fields and `updated_at`
- `record_goal_memory_link` is insert-only; do not mutate evidence links after creation

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod stewardship_store;
```

**Step 5: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters --test sqlite_stewardship_store_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/stewardship_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_stewardship_store_smoke.rs
git commit -m "feat: persist stewardship goals and followups"
```

## Task 4: App-Level Stewardship Goal And Follow-Up Workflow

**Files:**

- Create: `crates/zen-agent-app/src/stewardship.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/stewardship_smoke.rs`

**Step 1: Write the failing app smoke test**

Create `crates/zen-agent-app/tests/stewardship_smoke.rs`:

```rust
use zen_agent_app::{
    build_sqlite_backed_app_service, CreateFollowUpRequest, CreateStewardshipGoalRequest,
};

#[tokio::test]
async fn stewardship_service_creates_lists_cancels_and_explains_goal_followups() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track customer reply".to_owned(),
            success_criteria: "Draft a response when the customer replies.".to_owned(),
            stewardship_scope: "Draft only; ask before external send.".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: started.session_id.clone(),
            action_summary: "Prepare draft after reply arrives".to_owned(),
        })
        .await?;

    assert_eq!(goal.state, "ACTIVE");
    assert_eq!(follow_up.state, "PENDING");
    assert!(service.list_stewardship_goals(None, 10).await?.iter().any(|item| item.goal_id == goal.goal_id));
    assert!(service
        .list_follow_ups_for_goal(&goal.goal_id, 10)
        .await?
        .iter()
        .any(|item| item.follow_up_task_id == follow_up.follow_up_task_id));

    let explained = service.explain_follow_up(&follow_up.follow_up_task_id).await?;
    assert!(explained.contains("Track customer reply"));
    assert!(explained.contains("Draft only"));

    let canceled = service
        .cancel_follow_up(&follow_up.follow_up_task_id, "operator canceled".to_owned())
        .await?;
    assert_eq!(canceled.state, "CANCELED");
    assert!(canceled.cancel_reason.contains("operator canceled"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test stewardship_smoke -q`

Expected: FAIL with missing app request/snapshot APIs.

**Step 3: Implement app snapshots and methods**

Create `crates/zen-agent-app/src/stewardship.rs` with:

- `CreateStewardshipGoalRequest`
- `CreateFollowUpRequest`
- `StewardshipGoalSnapshot`
- `FollowUpTaskSnapshot`
- `WatchTriggerSnapshot`
- `GoalMemoryLinkSnapshot`
- mapping helpers from domain records

Modify `crates/zen-agent-app/src/lib.rs` to export those DTOs.

Modify `SessionRuntimeAppService` in `crates/zen-agent-app/src/session_runtime.rs`:

- add generic store field for `StewardshipStorePort`
- add one constructor argument and update app service type aliases/builders in `lib.rs`
- implement:
  - `create_stewardship_goal(request)`
  - `list_stewardship_goals(state: Option<String>, limit: usize)`
  - `get_stewardship_goal(goal_id: &str)`
  - `close_stewardship_goal(goal_id: &str, reason: String)`
  - `create_follow_up(request)`
  - `list_follow_ups_for_goal(goal_id: &str, limit: usize)`
  - `get_follow_up(follow_up_task_id: &str)`
  - `cancel_follow_up(follow_up_task_id: &str, reason: String)`
  - `explain_follow_up(follow_up_task_id: &str)`

Behavior:

1. Goal and follow-up creation validates domain records.
2. Follow-up creation requires an existing active goal.
3. Follow-up creation requires a service-owned session id.
4. Canceling a follow-up also cancels active watch triggers for that follow-up when Task 5 lands. In Task 4, leave a TODO comment only if trigger store helper is not implemented yet.
5. Explanation must be deterministic and local: combine goal title, scope, success criteria, follow-up action summary, and state. Do not call an LLM.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test stewardship_smoke -q`

Expected: PASS.

**Step 5: Run focused regression**

Run:

- `cargo test -p zen-agent-app --test channel_ingress_smoke -q`
- `cargo test -p zen-agent-app --test learning_projection_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/stewardship.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/stewardship_smoke.rs
git commit -m "feat: add stewardship goal workflow"
```

## Task 5: Follow-Up Scheduler And Watch Trigger Evaluation

**Files:**

- Create: `crates/zen-agent-app/src/follow_up_scheduler.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`

**Step 1: Write the failing scheduler smoke test**

Create `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`:

```rust
use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    build_sqlite_backed_app_service, CreateFollowUpRequest, CreateStewardshipGoalRequest,
    CreateWatchTriggerRequest,
};

#[tokio::test]
async fn scheduler_tick_marks_due_time_followup_ready_without_running_autonomous_action() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Draft when due.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;
    let follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Prepare draft".to_owned(),
        })
        .await?;
    let now = OffsetDateTime::now_utc();
    service
        .create_watch_trigger(CreateWatchTriggerRequest {
            goal_id: goal.goal_id.clone(),
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            kind: "TIME".to_owned(),
            due_at: Some(now - Duration::minutes(1)),
            channel_adapter_id: None,
            external_thread_id: None,
            task_id: None,
        })
        .await?;

    let tick = service.evaluate_follow_up_triggers(now, 10).await?;
    assert_eq!(tick.fired_trigger_count, 1);
    assert_eq!(tick.ready_follow_up_count, 1);

    let ready = service.get_follow_up(&follow_up.follow_up_task_id).await?.expect("follow-up");
    assert_eq!(ready.state, "READY");
    assert!(ready.ready_reason.contains("TIME"));
    assert!(service.list_ready_follow_ups(10).await?.iter().any(|item| item.follow_up_task_id == follow_up.follow_up_task_id));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`

Expected: FAIL with missing trigger request and scheduler APIs.

**Step 3: Implement trigger APIs and scheduler tick**

Create `crates/zen-agent-app/src/follow_up_scheduler.rs` with:

- `CreateWatchTriggerRequest`
- `FollowUpSchedulerTickResult`
- `ManualFollowUpResumeRequest`

Modify `crates/zen-agent-app/src/lib.rs` to export them.

Modify `SessionRuntimeAppService`:

- `create_watch_trigger(request)`
- `list_watch_triggers_for_goal(goal_id: &str, limit: usize)`
- `get_watch_trigger(watch_trigger_id: &str)`
- `evaluate_follow_up_triggers(now: OffsetDateTime, limit: usize)`
- `manual_resume_follow_up(follow_up_task_id: &str, reason: String)`
- `list_ready_follow_ups(limit: usize)`

Behavior:

1. `TIME` triggers fire only when `due_at <= now`.
2. `MANUAL` triggers fire only through `manual_resume_follow_up`.
3. `CHANNEL_MESSAGE` and `TASK_OUTCOME` can be persisted in M2 but are not auto-fired until a later task maps them to channel/task events.
4. Firing a trigger marks it `FIRED`, marks the follow-up `READY`, and records a deterministic ready reason.
5. Scheduler does not submit a prompt, execute a tool, send a channel message, or change autonomy level.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/follow_up_scheduler.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs
git commit -m "feat: evaluate follow up watch triggers"
```

## Task 6: Goal Memory Links To Runtime And Learning Evidence

**Files:**

- Modify: `crates/zen-agent-app/src/stewardship.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/stewardship_memory_link_smoke.rs`

**Step 1: Write the failing memory link smoke test**

Create `crates/zen-agent-app/tests/stewardship_memory_link_smoke.rs`:

```rust
use zen_agent_app::{build_sqlite_backed_app_service, CreateFollowUpRequest, CreateStewardshipGoalRequest};

#[tokio::test]
async fn completed_runtime_task_can_be_linked_to_goal_memory_without_changing_learning_truth() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let prompt = service
        .submit_prompt(session.session_id.clone(), "hello goal memory".to_owned(), vec![])
        .await?;
    let goal = service
        .create_stewardship_goal(CreateStewardshipGoalRequest {
            title: "Remember useful work".to_owned(),
            success_criteria: "Use completed task as evidence.".to_owned(),
            stewardship_scope: "Observation only.".to_owned(),
        })
        .await?;
    let _follow_up = service
        .create_follow_up(CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Review completed task".to_owned(),
        })
        .await?;

    let link = service
        .link_task_to_goal_memory(&goal.goal_id, &prompt.task_id, "completed task evidence".to_owned())
        .await?;
    assert_eq!(link.kind, "TASK");
    assert!(link.source_description.contains("completed task"));

    let links = service.list_goal_memory_links(&goal.goal_id, 10).await?;
    assert_eq!(links.len(), 1);

    let diagnostics = service.inspect_session_diagnostics(&session.session_id).await?;
    assert!(diagnostics.latest_experience_id.is_some() || diagnostics.runtime_events.iter().any(|event| event.event_type == "AssistantTurnCompleted"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test stewardship_memory_link_smoke -q`

Expected: FAIL with missing goal memory link APIs.

**Step 3: Implement memory link helpers**

Modify `SessionRuntimeAppService`:

- `link_task_to_goal_memory(goal_id: &str, task_id: &str, source_description: String)`
- `link_experience_to_goal_memory(goal_id: &str, experience_id: &str, source_description: String)`
- `link_profile_fact_to_goal_memory(goal_id: &str, profile_fact_id: &str, source_description: String)`
- `link_skill_version_to_goal_memory(goal_id: &str, skill_version_id: &str, source_description: String)`
- `list_goal_memory_links(goal_id: &str, limit: usize)`

Behavior:

1. Verify the goal exists.
2. For task links, verify the task exists.
3. For experience/profile/skill links, verify the target exists when the relevant store already has a get method. If not available, record only explicit source id with clear source description and leave a TODO for stronger referential checks in M4 docs contract.
4. Do not mutate experience records, profile facts, skill versions, or skill effectiveness metrics.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test stewardship_memory_link_smoke -q`

Expected: PASS.

**Step 5: Run v0.4 regression**

Run:

- `cargo test -p zen-agent-app --test profile_projection_smoke -q`
- `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/stewardship.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/stewardship_memory_link_smoke.rs
git commit -m "feat: link stewardship goals to memory evidence"
```

## Task 7: gRPC Stewardship Control Surface

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: Write the failing gRPC smoke test**

Append to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_stewardship_control_lists_explains_and_cancels_followups() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut sessions = zen_agent_proto::control::session_control_client::SessionControlClient::connect(endpoint.clone()).await?;
    let session = sessions.start_session(zen_agent_proto::control::StartSessionRequest {}).await?.into_inner();

    let mut stewardship = zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(endpoint.clone()).await?;
    let goal = stewardship
        .create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
            title: "Track reply".to_owned(),
            success_criteria: "Draft after reply.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?
        .into_inner()
        .goal
        .expect("goal");
    let follow_up = stewardship
        .create_follow_up(zen_agent_proto::control::CreateFollowUpRequest {
            goal_id: goal.goal_id.clone(),
            session_id: session.session_id.clone(),
            action_summary: "Prepare draft".to_owned(),
        })
        .await?
        .into_inner()
        .follow_up
        .expect("follow-up");
    let explanation = stewardship
        .explain_follow_up(zen_agent_proto::control::ExplainFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
        })
        .await?
        .into_inner();
    assert!(explanation.explanation.contains("Track reply"));

    let canceled = stewardship
        .cancel_follow_up(zen_agent_proto::control::CancelFollowUpRequest {
            follow_up_task_id: follow_up.follow_up_task_id.clone(),
            reason: "operator canceled".to_owned(),
        })
        .await?
        .into_inner()
        .follow_up
        .expect("canceled");
    assert_eq!(canceled.state, "CANCELED");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_stewardship_control_lists_explains_and_cancels_followups -q`

Expected: FAIL because proto messages and `StewardshipControl` service are missing.

**Step 3: Extend proto**

Add messages:

- `StewardshipGoalSnapshot`
- `FollowUpTaskSnapshot`
- `WatchTriggerSnapshot`
- `GoalMemoryLinkSnapshot`
- `CreateStewardshipGoalRequest/Reply`
- `ListStewardshipGoalsRequest/Reply`
- `GetStewardshipGoalRequest/Reply`
- `CloseStewardshipGoalRequest/Reply`
- `CreateFollowUpRequest/Reply`
- `ListFollowUpsRequest/Reply`
- `GetFollowUpRequest/Reply`
- `CancelFollowUpRequest/Reply`
- `ExplainFollowUpRequest/Reply`
- `CreateWatchTriggerRequest/Reply`
- `ListWatchTriggersRequest/Reply`
- `EvaluateFollowUpTriggersRequest/Reply`
- `ManualResumeFollowUpRequest/Reply`
- `ListGoalMemoryLinksRequest/Reply`

Add service:

```proto
service StewardshipControl {
  rpc CreateStewardshipGoal(CreateStewardshipGoalRequest) returns (CreateStewardshipGoalReply);
  rpc ListStewardshipGoals(ListStewardshipGoalsRequest) returns (ListStewardshipGoalsReply);
  rpc GetStewardshipGoal(GetStewardshipGoalRequest) returns (GetStewardshipGoalReply);
  rpc CloseStewardshipGoal(CloseStewardshipGoalRequest) returns (CloseStewardshipGoalReply);
  rpc CreateFollowUp(CreateFollowUpRequest) returns (CreateFollowUpReply);
  rpc ListFollowUps(ListFollowUpsRequest) returns (ListFollowUpsReply);
  rpc GetFollowUp(GetFollowUpRequest) returns (GetFollowUpReply);
  rpc CancelFollowUp(CancelFollowUpRequest) returns (CancelFollowUpReply);
  rpc ExplainFollowUp(ExplainFollowUpRequest) returns (ExplainFollowUpReply);
  rpc CreateWatchTrigger(CreateWatchTriggerRequest) returns (CreateWatchTriggerReply);
  rpc ListWatchTriggers(ListWatchTriggersRequest) returns (ListWatchTriggersReply);
  rpc EvaluateFollowUpTriggers(EvaluateFollowUpTriggersRequest) returns (EvaluateFollowUpTriggersReply);
  rpc ManualResumeFollowUp(ManualResumeFollowUpRequest) returns (ManualResumeFollowUpReply);
  rpc ListGoalMemoryLinks(ListGoalMemoryLinksRequest) returns (ListGoalMemoryLinksReply);
}
```

Use string ids and string states in snapshots, following existing proto style.

**Step 4: Implement service**

Modify `bins/zen-agent-service/src/grpc.rs`:

- import generated `StewardshipControlServer`
- implement `StewardshipControl` for `ControlPlaneGrpc`
- add mapping helpers for goal/follow-up/trigger/link snapshots
- register `.add_service(StewardshipControlServer::new(grpc.clone()))`

Modify `crates/zen-agent-app/src/service_shell.rs` and `crates/zen-agent-app/tests/service_shell_smoke.rs` to include stewardship RPC names.

**Step 5: Run tests**

Run:

- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-app --test service_shell_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_stewardship_control_lists_explains_and_cancels_followups -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose stewardship control grpc surface"
```

## Task 8: CLI Thin-Client Stewardship Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI formatter smoke test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_formats_stewardship_goals_followups_and_triggers() {
    let goals = vec![zen_agent_cli::client::StewardshipGoalSnapshot {
        goal_id: "goal-1".to_owned(),
        title: "Track reply".to_owned(),
        state: "ACTIVE".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }];
    assert!(zen_agent_cli::format_stewardship_goals(&goals).contains("Track reply"));

    let follow_ups = vec![zen_agent_cli::client::FollowUpTaskSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        session_id: "session-1".to_owned(),
        action_summary: "Prepare draft".to_owned(),
        state: "READY".to_owned(),
        ready_reason: "TIME trigger fired".to_owned(),
        cancel_reason: String::new(),
    }];
    assert!(zen_agent_cli::format_follow_ups(&follow_ups).contains("READY"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: FAIL with missing CLI snapshots and formatters.

**Step 3: Implement CLI client methods**

In `bins/zen-agent-cli/src/client.rs` add snapshots and methods:

- `StewardshipGoalSnapshot`
- `FollowUpTaskSnapshot`
- `WatchTriggerSnapshot`
- `GoalMemoryLinkSnapshot`
- `create_stewardship_goal(endpoint, title, success_criteria, stewardship_scope)`
- `list_stewardship_goals(endpoint, state, limit)`
- `get_stewardship_goal(endpoint, goal_id)`
- `close_stewardship_goal(endpoint, goal_id, reason)`
- `create_follow_up(endpoint, goal_id, session_id, action_summary)`
- `list_follow_ups(endpoint, goal_id, limit)`
- `get_follow_up(endpoint, follow_up_task_id)`
- `cancel_follow_up(endpoint, follow_up_task_id, reason)`
- `explain_follow_up(endpoint, follow_up_task_id)`
- `create_watch_trigger(...)`
- `list_watch_triggers(endpoint, goal_id, limit)`
- `evaluate_follow_up_triggers(endpoint, limit)`
- `manual_resume_follow_up(endpoint, follow_up_task_id, reason)`
- `list_goal_memory_links(endpoint, goal_id, limit)`

**Step 4: Implement CLI formatters and run functions**

In `bins/zen-agent-cli/src/lib.rs` add:

- `format_stewardship_goals`
- `format_follow_ups`
- `format_watch_triggers`
- `format_goal_memory_links`
- `format_follow_up_explanation`
- run command wrappers for every client method

**Step 5: Add clap subcommands**

In `bins/zen-agent-cli/src/main.rs` add:

```text
stewardship goal create <title> <success-criteria> <scope>
stewardship goal list [--state <state>] [--limit <n>]
stewardship goal inspect <goal-id>
stewardship goal close <goal-id> [--reason <reason>]
stewardship follow-up create <goal-id> <session-id> <action-summary>
stewardship follow-up list <goal-id> [--limit <n>]
stewardship follow-up inspect <follow-up-id>
stewardship follow-up cancel <follow-up-id> [--reason <reason>]
stewardship follow-up explain <follow-up-id>
stewardship trigger create-time <goal-id> <follow-up-id> <due-at-rfc3339>
stewardship trigger list <goal-id> [--limit <n>]
stewardship trigger tick [--limit <n>]
stewardship trigger resume <follow-up-id> [--reason <reason>]
stewardship memory list <goal-id> [--limit <n>]
```

Keep the CLI thin: no direct SQLite reads and no local scheduler loop.

**Step 6: Run CLI tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli stewardship controls"
```

## Task 9: TUI Thin-Client Stewardship Views

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs` if a test helper is useful
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI render smoke test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_renders_stewardship_status_panel() {
    let goals = vec![zen_agent_tui::client::StewardshipGoalSnapshot {
        goal_id: "goal-1".to_owned(),
        title: "Track reply".to_owned(),
        state: "ACTIVE".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }];
    let follow_ups = vec![zen_agent_tui::client::FollowUpTaskSnapshot {
        follow_up_task_id: "follow-1".to_owned(),
        goal_id: "goal-1".to_owned(),
        session_id: "session-1".to_owned(),
        action_summary: "Prepare draft".to_owned(),
        state: "READY".to_owned(),
        ready_reason: "TIME trigger fired".to_owned(),
        cancel_reason: String::new(),
    }];
    let rendered = zen_agent_tui::ui::render_stewardship_status_for_test(&goals, &follow_ups);
    assert!(rendered.contains("Track reply"));
    assert!(rendered.contains("READY"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-tui --test tui_smoke tui_renders_stewardship_status_panel -q`

Expected: FAIL with missing snapshots/render helper.

**Step 3: Implement TUI client snapshots and read-only methods**

In `bins/zen-agent-tui/src/client.rs` mirror the CLI snapshots and add read-only methods:

- `fetch_stewardship_goals(endpoint, state, limit)`
- `fetch_follow_ups(endpoint, goal_id, limit)`
- `fetch_watch_triggers(endpoint, goal_id, limit)`
- `fetch_goal_memory_links(endpoint, goal_id, limit)`

Do not add direct SQLite reads.

**Step 4: Implement render helper**

In `bins/zen-agent-tui/src/ui.rs` add:

- `render_stewardship_status_for_test(goals, follow_ups)`
- optionally `draw_stewardship_dashboard(frame, goals, follow_ups, triggers)`

Use existing `ratatui` style: compact bordered panels, no nested cards.

**Step 5: Run TUI tests**

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: show stewardship diagnostics in tui"
```

## Task 10: M2 Regression And Documentation Sync

**Files:**

- Modify: `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`
- Test: existing focused smoke tests

**Step 1: Update milestone status**

In `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`, update `V0.5-M2` implementation status from `未开始` to a concise landed summary after all previous tasks pass.

Do not mark `V0.5-M3` or `V0.5-M4` as started.

**Step 2: Run focused M2 acceptance tests**

Run:

- `cargo test -p zen-agent-domain --test stewardship_domain_smoke -q`
- `cargo test -p zen-agent-ports --test stewardship_ports_smoke -q`
- `cargo test -p zen-agent-adapters --test sqlite_stewardship_store_smoke -q`
- `cargo test -p zen-agent-app --test stewardship_smoke -q`
- `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`
- `cargo test -p zen-agent-app --test stewardship_memory_link_smoke -q`
- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-app --test service_shell_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_stewardship_control_lists_explains_and_cancels_followups -q`
- `cargo test -p zen-agent-cli --test cli_smoke -q`
- `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 3: Run M1 and v0.4 non-regression tests**

Run:

- `cargo test -p zen-agent-app --test channel_ingress_smoke -q`
- `cargo test -p zen-agent-app --test channel_delivery_smoke -q`
- `cargo test -p zen-agent-app --test learning_projection_smoke -q`
- `cargo test -p zen-agent-app --test profile_projection_smoke -q`
- `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`
- `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`
- `cargo test -p zen-agent-app --test resume_interrupt_smoke -q`

Expected: PASS.

**Step 4: Run full workspace smoke**

Run: `cargo test -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md
git commit -m "docs: mark v0.5 m2 stewardship baseline"
```

## Final Acceptance Criteria

- Service can create, list, inspect, close, and explain stewardship goals.
- Service can create, list, inspect, cancel, and explain follow-up tasks.
- Time and manual watch triggers can mark follow-ups `READY` without submitting prompts, sending channel messages, executing tools, or changing autonomy level.
- Goal memory links can reference task and existing evidence without mutating v0.4 learning/profile/skill lifecycle truth.
- gRPC/CLI/TUI expose stewardship state as thin clients only.
- M1 channel ingress/delivery tests still pass.
- v0.4 learning/profile/skill lifecycle/tool approval/interrupt-resume tests still pass.
- No M3 autonomy level engine, delegation scope enforcement, revocation store, audit trail, browser, voice, ACP, MCP, plugin marketplace, or multi-tenant governance code is introduced in M2.
