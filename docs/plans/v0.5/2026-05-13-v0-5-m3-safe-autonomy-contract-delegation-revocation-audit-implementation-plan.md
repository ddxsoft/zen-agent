# v0.5-M3 Safe Autonomy Contract Delegation Revocation Audit Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build the `V0.5-M3` safe autonomy contract: autonomy levels, delegation scopes, revocation, channel-aware approval decisions, audit evidence, and thin gRPC/CLI/TUI control surfaces.

**Architecture:** Add a service-owned autonomy substrate beside the already landed M1 channel substrate and M2 stewardship substrate. `zen-agent-service` remains the only owner of autonomy, delegation, revocation and audit truth; channels, CLI and TUI may request or inspect state through gRPC, but they never enforce autonomy locally or bypass the existing approval/tool/runtime stores.

**Tech Stack:** Rust workspace, Tokio, async-trait, sqlx SQLite, tonic/prost gRPC, existing `zen-agent-domain` / `ports` / `adapters` / `app` / `proto` / `service` / `cli` / `tui` crates.

## Current Baseline

This plan assumes `V0.5-M1` and `V0.5-M2` have landed in the current codebase:

- M1 channel domain/store/app/control surface:
  - `crates/zen-agent-domain/src/channel.rs`
  - `crates/zen-agent-ports/src/channel_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/channel_store.rs`
  - `crates/zen-agent-app/src/channel_ingress.rs`
  - `crates/zen-agent-app/src/channel_delivery.rs`
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` `ChannelControl`
- M2 stewardship domain/store/app/control surface:
  - `crates/zen-agent-domain/src/stewardship.rs`
  - `crates/zen-agent-ports/src/stewardship_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/stewardship_store.rs`
  - `crates/zen-agent-app/src/stewardship.rs`
  - `crates/zen-agent-app/src/follow_up_scheduler.rs`
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` `StewardshipControl`
- Existing approval substrate:
  - `crates/zen-agent-domain/src/approval.rs`
  - `crates/zen-agent-domain/src/policy.rs`
  - `crates/zen-agent-ports/src/approval_request_store.rs`
  - `crates/zen-agent-app/src/session_runtime.rs`
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` `ApprovalControl`

M3 must not rewrite these boundaries. It adds a conservative decision layer that explains and blocks/permits autonomous actions before channel delivery, follow-up resume, or tool execution can become autonomous.

## Boundaries

This plan implements only `V0.5-M3`.

In scope:

- `AutonomyLevel`: `OBSERVE_ONLY`, `DRAFT_ONLY`, `ASK_BEFORE_ACTION`, `SCOPED_AUTO_ACTION`
- `DelegationScope`: goal/tool/channel/time bounded authorization with active/revoked/expired state
- `AutonomyDecision`: allow, require approval, draft only, blocked, and audit failure semantics
- `AutonomyAuditEvent`: immutable evidence for decisions, grants, revocations, blocked actions and approval escalations
- SQLite persistence for delegation scopes and audit events
- App-level decision engine for channel actions, follow-up actions and tool actions
- Revocation that immediately blocks new autonomous actions and blocks ready follow-ups from autonomous execution
- gRPC/CLI/TUI thin-client controls for inspect/set/grant/revoke/audit list
- Regression checks proving M1 channel delivery, M2 follow-up scheduler and existing approval behavior still pass

Out of scope:

- Real autonomous background daemon that submits prompts or sends external messages without explicit test invocation
- Broad provider/router rewrite
- New tool executor behavior beyond consulting the autonomy decision layer
- Browser, voice, ACP, MCP, plugin marketplace, multi-tenant governance or unbounded autonomous execution
- Real Feishu/Email network sends

## Data Model Notes

Use service-owned identifiers:

- `DelegationScopeId(Uuid)`
- `AutonomyAuditEventId(Uuid)`

Recommended enum string values:

- `AutonomyLevel`: `OBSERVE_ONLY`, `DRAFT_ONLY`, `ASK_BEFORE_ACTION`, `SCOPED_AUTO_ACTION`
- `DelegationScopeState`: `ACTIVE`, `REVOKED`, `EXPIRED`
- `AutonomyActionKind`: `CHANNEL_SEND`, `FOLLOW_UP_RESUME`, `TOOL_EXECUTION`, `DRAFT_RESPONSE`
- `AutonomyDecisionKind`: `ALLOWED`, `DRAFT_ONLY`, `REQUIRES_APPROVAL`, `BLOCKED`
- `AutonomyAuditEventKind`: `LEVEL_SET`, `DELEGATION_GRANTED`, `DELEGATION_REVOKED`, `DECISION_RECORDED`, `ACTION_BLOCKED`, `APPROVAL_ESCALATED`

Default policy must be conservative:

1. No delegation scope means no autonomous external action.
2. `OBSERVE_ONLY` blocks all actions except diagnostics/audit inspection.
3. `DRAFT_ONLY` permits draft generation but blocks send/tool execution.
4. `ASK_BEFORE_ACTION` always escalates action to approval.
5. `SCOPED_AUTO_ACTION` only allows actions covered by active, non-expired delegation scope and existing tool/channel policy.
6. Audit write failure blocks autonomous action.
7. Revoked delegation immediately blocks new autonomous action.

## Task 1: Autonomy Domain Vocabulary

**Files:**

- Create: `crates/zen-agent-domain/src/autonomy.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Test: `crates/zen-agent-domain/tests/autonomy_domain_smoke.rs`

**Step 1: Write the failing domain smoke test**

Create `crates/zen-agent-domain/tests/autonomy_domain_smoke.rs`:

```rust
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision,
    AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId,
    DelegationScopeState, StewardshipGoalId,
};

#[test]
fn autonomy_domain_validates_levels_delegations_decisions_and_audit_events() {
    let now = OffsetDateTime::now_utc();
    assert_eq!(AutonomyLevel::ObserveOnly.as_str(), "OBSERVE_ONLY");
    assert_eq!(AutonomyLevel::ScopedAutoAction.as_str(), "SCOPED_AUTO_ACTION");

    let scope = DelegationScope::new(
        DelegationScopeId(Uuid::new_v4()),
        "default",
        StewardshipGoalId(Uuid::new_v4()),
        AutonomyLevel::ScopedAutoAction,
        vec![AutonomyActionKind::DraftResponse, AutonomyActionKind::ToolExecution],
        vec!["stub.safe_tool".to_owned()],
        vec!["email".to_owned()],
        now,
        now + Duration::hours(2),
        "Draft and run safe local preparation only.",
    );
    assert_eq!(scope.state, DelegationScopeState::Active);
    assert!(scope.covers_action(&AutonomyActionKind::DraftResponse, Some("email"), Some("stub.safe_tool"), now));
    assert!(scope.validate().is_ok());

    let decision = AutonomyDecision::requires_approval(
        AutonomyActionKind::ChannelSend,
        "external send requires operator approval",
        now,
    );
    assert_eq!(decision.kind, AutonomyDecisionKind::RequiresApproval);
    assert!(decision.validate().is_ok());

    let audit = AutonomyAuditEvent::new(
        Uuid::new_v4(),
        AutonomyAuditEventKind::DecisionRecorded,
        Some(scope.delegation_scope_id.clone()),
        Some(decision.clone()),
        "channel=email; goal delegated",
        now,
    );
    assert!(audit.validate().is_ok());
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-domain --test autonomy_domain_smoke -q`

Expected: FAIL with unresolved autonomy imports.

**Step 3: Implement minimal domain module**

Create `crates/zen-agent-domain/src/autonomy.rs` with:

- id newtypes: `DelegationScopeId`, `AutonomyAuditEventId`
- enums listed in Data Model Notes with `as_str()`
- records:
  - `DelegationScope`
  - `AutonomyDecision`
  - `AutonomyAuditEvent`
- constructors used by the smoke test
- `validate()` methods enforcing non-empty workspace id, explanation/reason/evidence, non-empty allowed actions, and `expires_at > starts_at`
- transition helpers:
  - `DelegationScope::revoke(reason, now)`
  - `DelegationScope::expire(now)`
  - `DelegationScope::is_active_at(now)`
  - `DelegationScope::covers_action(kind, channel_adapter_id, tool_name, now)`
  - `AutonomyDecision::allowed`, `draft_only`, `requires_approval`, `blocked`

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod autonomy;
pub use autonomy::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventId, AutonomyAuditEventKind,
    AutonomyDecision, AutonomyDecisionKind, AutonomyLevel, DelegationScope, DelegationScopeId,
    DelegationScopeState,
};
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-domain --test autonomy_domain_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/autonomy.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/autonomy_domain_smoke.rs
git commit -m "feat: add autonomy domain vocabulary"
```

## Task 2: Autonomy Store Port Contract

**Files:**

- Create: `crates/zen-agent-ports/src/autonomy_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Test: `crates/zen-agent-ports/tests/autonomy_ports_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/autonomy_ports_smoke.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    AutonomyAuditEvent, AutonomyAuditEventId, AutonomyLevel, DelegationScope,
    DelegationScopeId, StewardshipGoalId,
};
use zen_agent_ports::AutonomyStorePort;

#[tokio::test]
async fn autonomy_store_port_covers_level_delegation_revocation_and_audit() -> Result<()> {
    struct PlaceholderStore;

    #[async_trait]
    impl AutonomyStorePort for PlaceholderStore {
        async fn set_workspace_autonomy_level(&self, workspace_id: &str, level: AutonomyLevel) -> Result<AutonomyLevel> { Ok(level) }
        async fn get_workspace_autonomy_level(&self, _workspace_id: &str) -> Result<AutonomyLevel> { Ok(AutonomyLevel::ObserveOnly) }
        async fn upsert_delegation_scope(&self, scope: DelegationScope) -> Result<DelegationScope> { Ok(scope) }
        async fn get_delegation_scope(&self, _scope_id: &DelegationScopeId) -> Result<Option<DelegationScope>> { Ok(None) }
        async fn list_delegation_scopes(&self, _workspace_id: &str, _state: Option<&str>, _limit: usize) -> Result<Vec<DelegationScope>> { Ok(vec![]) }
        async fn list_active_delegations_for_goal(&self, _goal_id: &StewardshipGoalId, _now: OffsetDateTime) -> Result<Vec<DelegationScope>> { Ok(vec![]) }
        async fn record_autonomy_audit_event(&self, event: AutonomyAuditEvent) -> Result<AutonomyAuditEvent> { Ok(event) }
        async fn get_autonomy_audit_event(&self, _event_id: &AutonomyAuditEventId) -> Result<Option<AutonomyAuditEvent>> { Ok(None) }
        async fn list_autonomy_audit_events(&self, _workspace_id: &str, _limit: usize) -> Result<Vec<AutonomyAuditEvent>> { Ok(vec![]) }
    }

    fn assert_port<T: AutonomyStorePort>() {}
    assert_port::<PlaceholderStore>();

    let _scope_id = DelegationScopeId(Uuid::new_v4());
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-ports --test autonomy_ports_smoke -q`

Expected: FAIL with unresolved `AutonomyStorePort`.

**Step 3: Implement port**

Create `crates/zen-agent-ports/src/autonomy_store.rs` with the trait exactly matching the test. Keep this trait store-only; do not put policy logic in ports.

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod autonomy_store;
pub use autonomy_store::AutonomyStorePort;
```

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-ports --test autonomy_ports_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-ports/src/autonomy_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/autonomy_ports_smoke.rs
git commit -m "feat: add autonomy store port"
```

## Task 3: SQLite Autonomy Persistence

**Files:**

- Create: `crates/zen-agent-adapters/src/sqlite/autonomy_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_autonomy_store_smoke.rs`

**Step 1: Write the failing SQLite smoke test**

Create `crates/zen-agent-adapters/tests/sqlite_autonomy_store_smoke.rs`:

```rust
use anyhow::Result;
use time::{Duration, OffsetDateTime};
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    AutonomyActionKind, AutonomyAuditEvent, AutonomyAuditEventKind, AutonomyDecision,
    AutonomyLevel, DelegationScope, DelegationScopeId, StewardshipGoalId,
};
use zen_agent_ports::AutonomyStorePort;

#[tokio::test]
async fn sqlite_autonomy_store_persists_level_scope_revocation_and_audit() -> Result<()> {
    let db_url = temp_sqlite_database_url("autonomy-store");
    let now = OffsetDateTime::now_utc();
    let first = SqliteRuntimeStateStore::connect(&db_url).await?;

    first
        .set_workspace_autonomy_level("default", AutonomyLevel::ScopedAutoAction)
        .await?;
    let goal_id = StewardshipGoalId(Uuid::new_v4());
    let mut scope = DelegationScope::new(
        DelegationScopeId(Uuid::new_v4()),
        "default",
        goal_id.clone(),
        AutonomyLevel::ScopedAutoAction,
        vec![AutonomyActionKind::DraftResponse],
        vec!["stub.safe_tool".to_owned()],
        vec!["email".to_owned()],
        now,
        now + Duration::hours(1),
        "Draft only.",
    );
    scope = first.upsert_delegation_scope(scope).await?;
    first
        .record_autonomy_audit_event(AutonomyAuditEvent::new(
            Uuid::new_v4(),
            AutonomyAuditEventKind::DelegationGranted,
            Some(scope.delegation_scope_id.clone()),
            Some(AutonomyDecision::allowed(AutonomyActionKind::DraftResponse, "scope granted", now)),
            "operator granted scope",
            now,
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    assert_eq!(
        reopened.get_workspace_autonomy_level("default").await?,
        AutonomyLevel::ScopedAutoAction
    );
    assert!(reopened.get_delegation_scope(&scope.delegation_scope_id).await?.is_some());
    assert_eq!(reopened.list_active_delegations_for_goal(&goal_id, now).await?.len(), 1);
    assert_eq!(reopened.list_autonomy_audit_events("default", 10).await?.len(), 1);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", uuid::Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test sqlite_autonomy_store_smoke -q`

Expected: FAIL because schema and store implementation do not exist.

**Step 3: Add schema**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` to create:

- `workspace_autonomy_levels`
  - `workspace_id TEXT PRIMARY KEY`
  - `level TEXT NOT NULL CHECK(level IN ('OBSERVE_ONLY','DRAFT_ONLY','ASK_BEFORE_ACTION','SCOPED_AUTO_ACTION'))`
  - `updated_at TEXT NOT NULL`
- `delegation_scopes`
  - `delegation_scope_id TEXT PRIMARY KEY`
  - `workspace_id TEXT NOT NULL`
  - `goal_id TEXT NOT NULL`
  - `autonomy_level TEXT NOT NULL`
  - `allowed_actions_json TEXT NOT NULL`
  - `allowed_tools_json TEXT NOT NULL`
  - `allowed_channels_json TEXT NOT NULL`
  - `state TEXT NOT NULL CHECK(state IN ('ACTIVE','REVOKED','EXPIRED'))`
  - `starts_at TEXT NOT NULL`
  - `expires_at TEXT NOT NULL`
  - `grant_reason TEXT NOT NULL`
  - `revoke_reason TEXT NOT NULL DEFAULT ''`
  - `created_at TEXT NOT NULL`
  - `updated_at TEXT NOT NULL`
- `autonomy_audit_events`
  - `autonomy_audit_event_id TEXT PRIMARY KEY`
  - `workspace_id TEXT NOT NULL`
  - `event_kind TEXT NOT NULL`
  - `delegation_scope_id TEXT`
  - `decision_kind TEXT NOT NULL`
  - `action_kind TEXT NOT NULL`
  - `reason TEXT NOT NULL`
  - `evidence TEXT NOT NULL`
  - `created_at TEXT NOT NULL`

Add indexes:

- `idx_workspace_autonomy_levels_updated`
- `idx_delegation_scopes_workspace_state`
- `idx_delegation_scopes_goal_state`
- `idx_autonomy_audit_events_workspace_created`
- `idx_autonomy_audit_events_scope_created`

**Step 4: Implement SQLite store**

Create `crates/zen-agent-adapters/src/sqlite/autonomy_store.rs` implementing `AutonomyStorePort` for `SqliteRuntimeStateStore`.

Follow existing SQLite patterns:

- reuse timestamp formatting/parsing helpers used by neighboring SQLite stores
- persist allowed actions/tools/channels as JSON arrays using `serde_json`
- parse unknown enum strings into clear `anyhow!` errors
- default missing `workspace_autonomy_levels` to `AutonomyLevel::ObserveOnly`
- `record_autonomy_audit_event` is insert-only; do not update audit rows

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod autonomy_store;
```

**Step 5: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters --test sqlite_autonomy_store_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/autonomy_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_autonomy_store_smoke.rs
git commit -m "feat: persist autonomy delegation and audit"
```

## Task 4: App-Level Autonomy Decision Engine

**Files:**

- Create: `crates/zen-agent-app/src/autonomy_policy.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/autonomy_policy_smoke.rs`

**Step 1: Write the failing app smoke test**

Create `crates/zen-agent-app/tests/autonomy_policy_smoke.rs`:

```rust
use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    AutonomyDecisionRequest, GrantDelegationScopeRequest, build_sqlite_backed_app_service,
};

#[tokio::test]
async fn autonomy_policy_requires_scope_and_records_audit_for_actions() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service
        .create_stewardship_goal(zen_agent_app::CreateStewardshipGoalRequest {
            title: "Prepare reply".to_owned(),
            success_criteria: "Draft only before send.".to_owned(),
            stewardship_scope: "Draft only.".to_owned(),
        })
        .await?;

    let blocked = service
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            session_id: Some(session.session_id.clone()),
            action_kind: "CHANNEL_SEND".to_owned(),
            channel_adapter_id: Some("email".to_owned()),
            tool_name: None,
            reason: "send draft externally".to_owned(),
        })
        .await?;
    assert_eq!(blocked.decision_kind, "BLOCKED");

    service
        .set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION")
        .await?;
    let scope = service
        .grant_delegation_scope(GrantDelegationScopeRequest {
            workspace_id: "default".to_owned(),
            goal_id: goal.goal_id.clone(),
            autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
            allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
            allowed_tools: vec!["stub.safe_tool".to_owned()],
            allowed_channels: vec!["email".to_owned()],
            starts_at: OffsetDateTime::now_utc(),
            expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
            grant_reason: "operator allowed draft preparation".to_owned(),
        })
        .await?;
    assert_eq!(scope.state, "ACTIVE");

    let allowed = service
        .decide_autonomy(AutonomyDecisionRequest {
            workspace_id: "default".to_owned(),
            goal_id: Some(goal.goal_id.clone()),
            session_id: Some(session.session_id.clone()),
            action_kind: "DRAFT_RESPONSE".to_owned(),
            channel_adapter_id: Some("email".to_owned()),
            tool_name: Some("stub.safe_tool".to_owned()),
            reason: "prepare draft".to_owned(),
        })
        .await?;
    assert_eq!(allowed.decision_kind, "ALLOWED");

    let audit = service.list_autonomy_audit_events("default", 20).await?;
    assert!(audit.iter().any(|event| event.event_kind == "DECISION_RECORDED"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test autonomy_policy_smoke -q`

Expected: FAIL with missing app autonomy request/snapshot APIs.

**Step 3: Implement app policy module**

Create `crates/zen-agent-app/src/autonomy_policy.rs` with request/result snapshots:

- `AutonomyLevelSnapshot`
- `DelegationScopeSnapshot`
- `AutonomyDecisionSnapshot`
- `AutonomyAuditEventSnapshot`
- `GrantDelegationScopeRequest`
- `AutonomyDecisionRequest`

Modify `crates/zen-agent-app/src/lib.rs`:

```rust
mod autonomy_policy;
pub use autonomy_policy::{
    AutonomyAuditEventSnapshot, AutonomyDecisionRequest, AutonomyDecisionSnapshot,
    AutonomyLevelSnapshot, DelegationScopeSnapshot, GrantDelegationScopeRequest,
};
```

**Step 4: Wire service methods into `SessionRuntimeAppService`**

Modify `crates/zen-agent-app/src/session_runtime.rs`:

- add a new generic store field bounded by `AutonomyStorePort`
- update `SessionRuntimeAppService::new`, type aliases, and test builders in `crates/zen-agent-app/src/lib.rs`
- implement:
  - `set_workspace_autonomy_level(workspace_id, level)`
  - `get_workspace_autonomy_level(workspace_id)`
  - `grant_delegation_scope(request)`
  - `revoke_delegation_scope(scope_id, reason)`
  - `list_delegation_scopes(workspace_id, state, limit)`
  - `decide_autonomy(request)`
  - `list_autonomy_audit_events(workspace_id, limit)`

Decision behavior:

1. Read workspace autonomy level; default is `OBSERVE_ONLY`.
2. Read active delegation scopes for the goal when `goal_id` is present.
3. Decide using the default policy in Data Model Notes.
4. Write an `AutonomyAuditEvent` before returning the decision.
5. If the audit write fails, return a `BLOCKED` decision/error and do not allow the action.

**Step 5: Run test to verify it passes**

Run: `cargo test -p zen-agent-app --test autonomy_policy_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/autonomy_policy.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/autonomy_policy_smoke.rs
git commit -m "feat: add autonomy decision engine"
```

## Task 5: Revocation Blocks Ready Follow-Ups And Scoped Action

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/follow_up_scheduler.rs`
- Test: `crates/zen-agent-app/tests/autonomy_revocation_smoke.rs`
- Test: `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`

**Step 1: Write the failing revocation smoke test**

Create `crates/zen-agent-app/tests/autonomy_revocation_smoke.rs`:

```rust
use time::{Duration, OffsetDateTime};
use zen_agent_app::{
    AutonomyDecisionRequest, CreateFollowUpRequest, CreateStewardshipGoalRequest,
    GrantDelegationScopeRequest, build_sqlite_backed_app_service,
};

#[tokio::test]
async fn revoked_delegation_blocks_new_autonomous_follow_up_action() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    let session = service.start_session().await?;
    let goal = service.create_stewardship_goal(CreateStewardshipGoalRequest {
        title: "Track reply".to_owned(),
        success_criteria: "Prepare a draft.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }).await?;
    let follow_up = service.create_follow_up(CreateFollowUpRequest {
        goal_id: goal.goal_id.clone(),
        session_id: session.session_id.clone(),
        action_summary: "Prepare draft".to_owned(),
    }).await?;

    service.set_workspace_autonomy_level("default", "SCOPED_AUTO_ACTION").await?;
    let scope = service.grant_delegation_scope(GrantDelegationScopeRequest {
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id.clone(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["FOLLOW_UP_RESUME".to_owned()],
        allowed_tools: vec![],
        allowed_channels: vec![],
        starts_at: OffsetDateTime::now_utc(),
        expires_at: OffsetDateTime::now_utc() + Duration::hours(1),
        grant_reason: "operator allowed follow-up resume".to_owned(),
    }).await?;

    service.revoke_delegation_scope(&scope.delegation_scope_id, "operator revoked".to_owned()).await?;
    let decision = service.decide_autonomy(AutonomyDecisionRequest {
        workspace_id: "default".to_owned(),
        goal_id: Some(goal.goal_id.clone()),
        session_id: Some(session.session_id.clone()),
        action_kind: "FOLLOW_UP_RESUME".to_owned(),
        channel_adapter_id: None,
        tool_name: None,
        reason: format!("resume follow-up {}", follow_up.follow_up_task_id),
    }).await?;

    assert_eq!(decision.decision_kind, "BLOCKED");
    assert!(decision.reason.contains("revoked") || decision.reason.contains("delegation"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test autonomy_revocation_smoke -q`

Expected: FAIL until revocation-aware decision behavior is wired.

**Step 3: Implement revocation semantics**

Modify `SessionRuntimeAppService`:

- `revoke_delegation_scope` must:
  - load the scope
  - set `state = REVOKED`
  - persist `revoke_reason`
  - record `DELEGATION_REVOKED` audit event
- `decide_autonomy` must treat no active matching scopes as `BLOCKED`, and include evidence about missing/revoked/expired delegation.
- Do not change `evaluate_follow_up_triggers`: M2 behavior remains that triggers only mark follow-ups `READY`.
- If a later helper is added for autonomous follow-up execution, it must call `decide_autonomy` before any prompt submission.

**Step 4: Run tests**

Run:

- `cargo test -p zen-agent-app --test autonomy_revocation_smoke -q`
- `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`

Expected: PASS. Scheduler still marks ready without performing autonomous action.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/follow_up_scheduler.rs crates/zen-agent-app/tests/autonomy_revocation_smoke.rs crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs
git commit -m "feat: block autonomous actions after delegation revocation"
```

## Task 6: Channel-Aware Approval And Tool Boundary Integration

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/channel_delivery.rs`
- Test: `crates/zen-agent-app/tests/autonomy_channel_delivery_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/channel_delivery_smoke.rs`

**Step 1: Write the failing channel autonomy smoke test**

Create `crates/zen-agent-app/tests/autonomy_channel_delivery_smoke.rs`:

```rust
use zen_agent_app::{AutonomyDecisionRequest, build_sqlite_backed_app_service};

#[tokio::test]
async fn channel_send_requires_approval_without_matching_delegation() -> anyhow::Result<()> {
    let service = build_sqlite_backed_app_service().await?;
    service.set_workspace_autonomy_level("default", "ASK_BEFORE_ACTION").await?;

    let decision = service.decide_autonomy(AutonomyDecisionRequest {
        workspace_id: "default".to_owned(),
        goal_id: None,
        session_id: None,
        action_kind: "CHANNEL_SEND".to_owned(),
        channel_adapter_id: Some("feishu".to_owned()),
        tool_name: None,
        reason: "send assistant response to team channel".to_owned(),
    }).await?;

    assert_eq!(decision.decision_kind, "REQUIRES_APPROVAL");
    assert!(decision.reason.contains("approval"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test autonomy_channel_delivery_smoke -q`

Expected: FAIL until channel decision mapping is implemented.

**Step 3: Add channel/tool policy evidence**

Modify `decide_autonomy` in `session_runtime.rs`:

- `CHANNEL_SEND`:
  - `OBSERVE_ONLY` and `DRAFT_ONLY` => `BLOCKED`
  - `ASK_BEFORE_ACTION` => `REQUIRES_APPROVAL`
  - `SCOPED_AUTO_ACTION` => `ALLOWED` only when active scope covers channel and action
- `TOOL_EXECUTION`:
  - existing `PolicyDecision::RequireApproval` still wins and returns `REQUIRES_APPROVAL`
  - remembered approvals do not override revoked/missing delegation for autonomous tool execution
  - existing manual tool approval flow remains unchanged for non-autonomous prompt execution
- `DRAFT_RESPONSE`:
  - `DRAFT_ONLY`, `ASK_BEFORE_ACTION`, `SCOPED_AUTO_ACTION` may allow draft when scope permits or action is non-external
  - never sends channel egress by itself

Keep `channel_delivery.rs` as a snapshot/request module unless the existing delivery path has a concrete autonomous send helper. If such helper is introduced, call `decide_autonomy` before queueing egress delivery.

**Step 4: Run focused regressions**

Run:

- `cargo test -p zen-agent-app --test autonomy_channel_delivery_smoke -q`
- `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`
- `cargo test -p zen-agent-app --test channel_delivery_smoke -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/channel_delivery.rs crates/zen-agent-app/tests/autonomy_channel_delivery_smoke.rs
git commit -m "feat: apply autonomy policy to channel and tool boundaries"
```

## Task 7: gRPC Autonomy Control Surface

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
async fn grpc_autonomy_control_grants_revokes_and_audits_delegations() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut sessions = zen_agent_proto::control::session_control_client::SessionControlClient::connect(endpoint.clone()).await?;
    let session = sessions.start_session(zen_agent_proto::control::StartSessionRequest {}).await?.into_inner();
    let mut stewardship = zen_agent_proto::control::stewardship_control_client::StewardshipControlClient::connect(endpoint.clone()).await?;
    let goal = stewardship.create_stewardship_goal(zen_agent_proto::control::CreateStewardshipGoalRequest {
        title: "Track reply".to_owned(),
        success_criteria: "Draft after reply.".to_owned(),
        stewardship_scope: "Draft only.".to_owned(),
    }).await?.into_inner().goal.expect("goal");

    let mut autonomy = zen_agent_proto::control::autonomy_control_client::AutonomyControlClient::connect(endpoint.clone()).await?;
    autonomy.set_autonomy_level(zen_agent_proto::control::SetAutonomyLevelRequest {
        workspace_id: "default".to_owned(),
        level: "SCOPED_AUTO_ACTION".to_owned(),
    }).await?;
    let scope = autonomy.grant_delegation_scope(zen_agent_proto::control::GrantDelegationScopeRequest {
        workspace_id: "default".to_owned(),
        goal_id: goal.goal_id.clone(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_tools: vec![],
        allowed_channels: vec!["email".to_owned()],
        starts_at: String::new(),
        expires_at: String::new(),
        grant_reason: format!("operator grant for {}", session.session_id),
    }).await?.into_inner().scope.expect("scope");
    let revoked = autonomy.revoke_delegation_scope(zen_agent_proto::control::RevokeDelegationScopeRequest {
        delegation_scope_id: scope.delegation_scope_id.clone(),
        reason: "operator revoked".to_owned(),
    }).await?.into_inner().scope.expect("revoked");
    assert_eq!(revoked.state, "REVOKED");
    let audit = autonomy.list_autonomy_audit_events(zen_agent_proto::control::ListAutonomyAuditEventsRequest {
        workspace_id: "default".to_owned(),
        limit: 20,
    }).await?.into_inner();
    assert!(!audit.events.is_empty());

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_autonomy_control_grants_revokes_and_audits_delegations -q`

Expected: FAIL because proto messages and `AutonomyControl` service are missing.

**Step 3: Extend proto**

Add messages:

- `AutonomyLevelSnapshot`
- `DelegationScopeSnapshot`
- `AutonomyDecisionSnapshot`
- `AutonomyAuditEventSnapshot`
- `SetAutonomyLevelRequest/Reply`
- `GetAutonomyLevelRequest/Reply`
- `GrantDelegationScopeRequest/Reply`
- `ListDelegationScopesRequest/Reply`
- `RevokeDelegationScopeRequest/Reply`
- `DecideAutonomyRequest/Reply`
- `ListAutonomyAuditEventsRequest/Reply`

Add service:

```proto
service AutonomyControl {
  rpc SetAutonomyLevel(SetAutonomyLevelRequest) returns (SetAutonomyLevelReply);
  rpc GetAutonomyLevel(GetAutonomyLevelRequest) returns (GetAutonomyLevelReply);
  rpc GrantDelegationScope(GrantDelegationScopeRequest) returns (GrantDelegationScopeReply);
  rpc ListDelegationScopes(ListDelegationScopesRequest) returns (ListDelegationScopesReply);
  rpc RevokeDelegationScope(RevokeDelegationScopeRequest) returns (RevokeDelegationScopeReply);
  rpc DecideAutonomy(DecideAutonomyRequest) returns (DecideAutonomyReply);
  rpc ListAutonomyAuditEvents(ListAutonomyAuditEventsRequest) returns (ListAutonomyAuditEventsReply);
}
```

Use string ids/states and RFC3339 timestamp strings, following existing proto style.

**Step 4: Implement gRPC service**

Modify `bins/zen-agent-service/src/grpc.rs`:

- import generated `AutonomyControlServer`
- implement `AutonomyControl` for `ControlPlaneGrpc`
- add mapping helpers for level/scope/decision/audit snapshots
- register `.add_service(AutonomyControlServer::new(grpc.clone()))`

Modify `crates/zen-agent-app/src/service_shell.rs` and `crates/zen-agent-app/tests/service_shell_smoke.rs` to include autonomy RPC names.

**Step 5: Run tests**

Run:

- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-app --test service_shell_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_autonomy_control_grants_revokes_and_audits_delegations -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose autonomy control grpc surface"
```

## Task 8: CLI Thin-Client Autonomy Commands

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write failing CLI formatter smoke test**

Add to `bins/zen-agent-cli/tests/cli_smoke.rs`:

```rust
#[test]
fn cli_formats_autonomy_delegations_and_audit_events() {
    let scopes = vec![zen_agent_cli::client::DelegationScopeSnapshot {
        delegation_scope_id: "scope-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_tools: vec!["stub.safe_tool".to_owned()],
        allowed_channels: vec!["email".to_owned()],
        state: "ACTIVE".to_owned(),
        grant_reason: "operator grant".to_owned(),
        revoke_reason: String::new(),
    }];
    assert!(zen_agent_cli::format_delegation_scopes(&scopes).contains("DRAFT_RESPONSE"));

    let audits = vec![zen_agent_cli::client::AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        event_kind: "DECISION_RECORDED".to_owned(),
        decision_kind: "ALLOWED".to_owned(),
        action_kind: "DRAFT_RESPONSE".to_owned(),
        reason: "scope matched".to_owned(),
        evidence: "goal=goal-1".to_owned(),
    }];
    assert!(zen_agent_cli::format_autonomy_audit_events(&audits).contains("DECISION_RECORDED"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: FAIL with missing CLI snapshots and formatters.

**Step 3: Implement CLI client methods**

In `bins/zen-agent-cli/src/client.rs` add snapshots and methods:

- `AutonomyLevelSnapshot`
- `DelegationScopeSnapshot`
- `AutonomyDecisionSnapshot`
- `AutonomyAuditEventSnapshot`
- `set_autonomy_level(endpoint, workspace_id, level)`
- `get_autonomy_level(endpoint, workspace_id)`
- `grant_delegation_scope(endpoint, request)`
- `list_delegation_scopes(endpoint, workspace_id, state, limit)`
- `revoke_delegation_scope(endpoint, delegation_scope_id, reason)`
- `decide_autonomy(endpoint, request)`
- `list_autonomy_audit_events(endpoint, workspace_id, limit)`

**Step 4: Implement CLI formatters and run functions**

In `bins/zen-agent-cli/src/lib.rs` add:

- `format_autonomy_level`
- `format_delegation_scopes`
- `format_autonomy_decision`
- `format_autonomy_audit_events`
- run command wrappers for every client method

**Step 5: Add clap subcommands**

In `bins/zen-agent-cli/src/main.rs` add:

```text
autonomy level set <workspace-id> <level>
autonomy level get <workspace-id>
autonomy delegation grant <workspace-id> <goal-id> <level> --action <action> --tool <tool> --channel <channel> --expires-at <rfc3339> --reason <reason>
autonomy delegation list <workspace-id> [--state <state>] [--limit <n>]
autonomy delegation revoke <delegation-scope-id> [--reason <reason>]
autonomy decide <workspace-id> <action-kind> [--goal-id <goal-id>] [--session-id <session-id>] [--channel <adapter-id>] [--tool <tool-name>] [--reason <reason>]
autonomy audit list <workspace-id> [--limit <n>]
```

Keep CLI thin: no direct SQLite reads and no local policy evaluation.

**Step 6: Run CLI tests**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add cli autonomy controls"
```

## Task 9: TUI Thin-Client Autonomy Views

**Files:**

- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs` if needed for test helper exports
- Test: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing TUI render smoke test**

Add to `bins/zen-agent-tui/tests/tui_smoke.rs`:

```rust
#[test]
fn tui_renders_autonomy_status_panel() {
    let scopes = vec![zen_agent_tui::client::DelegationScopeSnapshot {
        delegation_scope_id: "scope-1".to_owned(),
        workspace_id: "default".to_owned(),
        goal_id: "goal-1".to_owned(),
        autonomy_level: "SCOPED_AUTO_ACTION".to_owned(),
        allowed_actions: vec!["DRAFT_RESPONSE".to_owned()],
        allowed_tools: vec![],
        allowed_channels: vec!["email".to_owned()],
        state: "ACTIVE".to_owned(),
        grant_reason: "operator grant".to_owned(),
        revoke_reason: String::new(),
    }];
    let audits = vec![zen_agent_tui::client::AutonomyAuditEventSnapshot {
        autonomy_audit_event_id: "audit-1".to_owned(),
        event_kind: "DECISION_RECORDED".to_owned(),
        decision_kind: "ALLOWED".to_owned(),
        action_kind: "DRAFT_RESPONSE".to_owned(),
        reason: "scope matched".to_owned(),
        evidence: "goal=goal-1".to_owned(),
    }];
    let rendered = zen_agent_tui::ui::render_autonomy_status_for_test("SCOPED_AUTO_ACTION", &scopes, &audits);
    assert!(rendered.contains("SCOPED_AUTO_ACTION"));
    assert!(rendered.contains("DECISION_RECORDED"));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-tui --test tui_smoke tui_renders_autonomy_status_panel -q`

Expected: FAIL with missing snapshots/render helper.

**Step 3: Implement TUI client snapshots and read-only methods**

In `bins/zen-agent-tui/src/client.rs` mirror CLI snapshots and add read-only methods:

- `fetch_autonomy_level(endpoint, workspace_id)`
- `fetch_delegation_scopes(endpoint, workspace_id, state, limit)`
- `fetch_autonomy_audit_events(endpoint, workspace_id, limit)`

Do not add direct SQLite reads or local policy evaluation.

**Step 4: Implement render helper**

In `bins/zen-agent-tui/src/ui.rs` add:

- `render_autonomy_status_for_test(level, scopes, audits)`
- optionally `draw_autonomy_dashboard(frame, level, scopes, audits)`

Follow existing compact status panel style used for channel/stewardship panels.

**Step 5: Run TUI tests**

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: show autonomy diagnostics in tui"
```

## Task 10: M3 Regression And Documentation Sync

**Files:**

- Modify: `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`
- Test: existing focused smoke tests

**Step 1: Update milestone status**

In `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`, update `V0.5-M3` implementation status from `未开始` to a concise landed summary after all previous tasks pass.

Do not mark `V0.5-M4` as started.

**Step 2: Run focused M3 acceptance tests**

Run:

- `cargo test -p zen-agent-domain --test autonomy_domain_smoke -q`
- `cargo test -p zen-agent-ports --test autonomy_ports_smoke -q`
- `cargo test -p zen-agent-adapters --test sqlite_autonomy_store_smoke -q`
- `cargo test -p zen-agent-app --test autonomy_policy_smoke -q`
- `cargo test -p zen-agent-app --test autonomy_revocation_smoke -q`
- `cargo test -p zen-agent-app --test autonomy_channel_delivery_smoke -q`
- `cargo test -p zen-agent-proto --test proto_smoke -q`
- `cargo test -p zen-agent-app --test service_shell_smoke -q`
- `cargo test -p zen-agent-service --test grpc_smoke grpc_autonomy_control_grants_revokes_and_audits_delegations -q`
- `cargo test -p zen-agent-cli --test cli_smoke -q`
- `cargo test -p zen-agent-tui --test tui_smoke -q`

Expected: PASS.

**Step 3: Run M1/M2 and v0.4 non-regression tests**

Run:

- `cargo test -p zen-agent-app --test channel_ingress_smoke -q`
- `cargo test -p zen-agent-app --test channel_delivery_smoke -q`
- `cargo test -p zen-agent-app --test stewardship_smoke -q`
- `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`
- `cargo test -p zen-agent-app --test stewardship_memory_link_smoke -q`
- `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`
- `cargo test -p zen-agent-app --test learning_projection_smoke -q`
- `cargo test -p zen-agent-app --test profile_projection_smoke -q`
- `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`
- `cargo test -p zen-agent-app --test resume_interrupt_smoke -q`

Expected: PASS.

**Step 4: Run full workspace smoke**

Run: `cargo test -q`

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md
git commit -m "docs: mark v0.5 m3 safe autonomy baseline"
```

## Final Acceptance Criteria

- Workspace autonomy level defaults to `OBSERVE_ONLY` and can be inspected/set through service-owned APIs.
- Delegation scopes can be granted, listed, revoked and audited.
- Revoked or expired delegation scopes immediately block new autonomous actions.
- Channel send, follow-up resume, draft generation and tool execution decisions all produce audit evidence.
- `ASK_BEFORE_ACTION` escalates actions to approval rather than allowing them.
- `SCOPED_AUTO_ACTION` only allows actions covered by an active scope and existing approval/tool/channel policy.
- Audit write failure prevents autonomous action.
- gRPC/CLI/TUI expose autonomy state as thin clients only.
- M1 channel ingress/delivery tests still pass.
- M2 stewardship/follow-up tests still pass.
- v0.4 learning/profile/skill lifecycle/tool approval/interrupt-resume tests still pass.
- No browser, voice, ACP, MCP, plugin marketplace, multi-tenant governance, broad provider rewrite or unbounded autonomous execution is introduced in M3.
