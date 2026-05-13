# V0.4-M2 User Profile Substrate Stable Update Rules Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build a service-owned user/workspace/risk profile substrate derived from M1 experience records, with stable update rules and operator inspect, explain, disable, and reset controls.

**Architecture:** Keep profile truth separate from runtime memory and owned by `zen-agent-service` through domain, port, SQLite, app, gRPC, CLI, and TUI layers. Profile facts are projected only from persisted experience records, require stable evidence before becoming active, are injected into prompt assembly only when active, and never bypass approval policy or remembered approval contracts.

**Tech Stack:** Rust workspace, `serde`, `time`, `uuid`, `async-trait`, `sqlx` SQLite, existing `SessionRuntimeAppService`, existing M1 `ExperienceRecordStorePort`, `tonic` gRPC, existing CLI/TUI thin-client formatting tests.

## Source Documents

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m1-learning-event-schema-experience-record-projection-implementation-plan.md`
- `docs/operations/2026-05-13-zen-agent-v0.4-learning-event-operator-notes.md`

## Current Code Baseline

- M1 is implemented in `crates/zen-agent-domain/src/learning.rs`, `crates/zen-agent-ports/src/learning_store.rs`, `crates/zen-agent-adapters/src/sqlite/learning_store.rs`, and `crates/zen-agent-app/src/learning_projection.rs`.
- `crates/zen-agent-app/src/session_runtime.rs` already owns terminal task projection, diagnostics, memory recall/write diagnostics, approval responses, and prompt assembly wiring.
- `crates/zen-agent-app/src/prompt_assembly.rs` currently injects `MemoryRecord` and `SkillContextBlock`, but has no profile fact input or trace count.
- `crates/zen-agent-domain/src/memory.rs` is runtime memory; M2 must not extend `MemoryRecord` into profile truth.
- `crates/zen-agent-adapters/src/sqlite/schema.rs` already has additive schema style and M1 `experience_records`.
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` exposes diagnostics but has no profile control service.
- `bins/zen-agent-cli/src/lib.rs` and `bins/zen-agent-tui/src/ui.rs` already format thin-client diagnostics and remembered approval surfaces.

## M2 Scope

In scope:

- Add profile domain vocabulary: fact id, kind, scope, state, confidence, source experience id, stable evidence count, value, explanation, disabled/reset notes.
- Add profile store port and SQLite persistence with reopen, active listing, source lookup, disable, and reset behavior.
- Add deterministic profile projection from M1 experience records with stable update rules.
- Inject active profile facts into prompt assembly and record profile context evidence in `ContextSignalEmitted` and diagnostics.
- Add gRPC profile list/inspect/explain/disable/reset surface.
- Add CLI/TUI thin-client rendering for profile facts and profile diagnostics.
- Preserve approval safety: profile hints can explain context but cannot auto-approve, lower risk, or create remembered approvals.

Out of scope:

- No skill candidate generation or skill lifecycle registry.
- No automatic profile creation from raw transcript without experience records.
- No multi-user, multi-tenant, remote profile namespace, ACP, MCP, browser, voice, persistent shell, or provider router expansion.
- No direct CLI/TUI SQLite reads.
- No profile-driven mutation of approval decisions in M2.

## Contract Vocabulary

- `ProfileFactKind::Preference` renders as `PREFERENCE`.
- `ProfileFactKind::Risk` renders as `RISK`.
- `ProfileFactKind::Workspace` renders as `WORKSPACE`.
- `ProfileFactScope::User` renders as `USER`.
- `ProfileFactScope::Workspace` renders as `WORKSPACE`.
- `ProfileFactState::Candidate` renders as `CANDIDATE`.
- `ProfileFactState::Active` renders as `ACTIVE`.
- `ProfileFactState::Disabled` renders as `DISABLED`.
- `ProfileFactState::Reset` renders as `RESET`.
- `confidence` is `0..=100`.
- Stable rule for M2: one source experience may create a `CANDIDATE`; a matching second source experience upgrades or creates an `ACTIVE` fact.
- Active profile facts may be injected into prompts; candidate, disabled, and reset facts must not be injected.
- Risk facts are context hints only. They must not approve, deny, remember, revoke, or bypass approval decisions.

## Task 1: Add Profile Domain Vocabulary

**Files:**

- Create: `crates/zen-agent-domain/src/profile.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/profile_domain_smoke.rs`

**Step 1: Write the failing domain tests**

Create `crates/zen-agent-domain/tests/profile_domain_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope,
    ProfileFactState, SessionId,
};

#[test]
fn profile_contract_names_are_stable() {
    assert_eq!(ProfileFactKind::Preference.as_str(), "PREFERENCE");
    assert_eq!(ProfileFactKind::Risk.as_str(), "RISK");
    assert_eq!(ProfileFactKind::Workspace.as_str(), "WORKSPACE");
    assert_eq!(ProfileFactScope::User.as_str(), "USER");
    assert_eq!(ProfileFactScope::Workspace.as_str(), "WORKSPACE");
    assert_eq!(ProfileFactState::Candidate.as_str(), "CANDIDATE");
    assert_eq!(ProfileFactState::Active.as_str(), "ACTIVE");
    assert_eq!(ProfileFactState::Disabled.as_str(), "DISABLED");
    assert_eq!(ProfileFactState::Reset.as_str(), "RESET");
}

#[test]
fn profile_fact_validates_confidence_scope_and_explanation() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let fact = ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        profile_key: "preference.output.concise_plans".to_owned(),
        workspace_id: None,
        kind: ProfileFactKind::Preference,
        scope: ProfileFactScope::User,
        state: ProfileFactState::Active,
        value: "Prefer concise implementation plans.".to_owned(),
        explanation: "Observed in repeated successful planning tasks.".to_owned(),
        confidence: 80,
        stable_evidence_count: 2,
        source_experience_ids: vec![ExperienceRecordId(Uuid::new_v4())],
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    };

    fact.validate().expect("valid profile fact");
}

#[test]
fn profile_fact_rejects_invalid_candidate() {
    let now = OffsetDateTime::UNIX_EPOCH;
    let fact = ProfileFact {
        profile_fact_id: ProfileFactId(Uuid::new_v4()),
        profile_key: String::new(),
        workspace_id: Some("default".to_owned()),
        kind: ProfileFactKind::Risk,
        scope: ProfileFactScope::User,
        state: ProfileFactState::Active,
        value: String::new(),
        explanation: String::new(),
        confidence: 101,
        stable_evidence_count: 0,
        source_experience_ids: Vec::new(),
        disabled_reason: None,
        reset_at: None,
        created_at: now,
        updated_at: now,
    };

    assert!(fact.validate().is_err());
}
```

**Step 2: Run the domain test to verify failure**

Run: `cargo test -p zen-agent-domain --test profile_domain_smoke -q`

Expected: FAIL because profile types do not exist.

**Step 3: Implement the minimal domain module**

Create `crates/zen-agent-domain/src/profile.rs`:

```rust
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::ExperienceRecordId;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ProfileFactId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactKind {
    Preference,
    Risk,
    Workspace,
}

impl ProfileFactKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Preference => "PREFERENCE",
            Self::Risk => "RISK",
            Self::Workspace => "WORKSPACE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactScope {
    User,
    Workspace,
}

impl ProfileFactScope {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::User => "USER",
            Self::Workspace => "WORKSPACE",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProfileFactState {
    Candidate,
    Active,
    Disabled,
    Reset,
}

impl ProfileFactState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Candidate => "CANDIDATE",
            Self::Active => "ACTIVE",
            Self::Disabled => "DISABLED",
            Self::Reset => "RESET",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProfileFact {
    pub profile_fact_id: ProfileFactId,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: ProfileFactKind,
    pub scope: ProfileFactScope,
    pub state: ProfileFactState,
    pub value: String,
    pub explanation: String,
    pub confidence: u8,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<ExperienceRecordId>,
    pub disabled_reason: Option<String>,
    pub reset_at: Option<OffsetDateTime>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

impl ProfileFact {
    pub fn validate(&self) -> Result<()> {
        if self.profile_key.trim().is_empty() {
            return Err(anyhow!("profile_key must not be empty"));
        }
        if self.value.trim().is_empty() {
            return Err(anyhow!("profile value must not be empty"));
        }
        if self.explanation.trim().is_empty() {
            return Err(anyhow!("profile explanation must not be empty"));
        }
        if self.confidence > 100 {
            return Err(anyhow!("profile confidence must be <= 100"));
        }
        if self.scope == ProfileFactScope::User && self.workspace_id.is_some() {
            return Err(anyhow!("USER profile fact must not carry workspace_id"));
        }
        if self.scope == ProfileFactScope::Workspace && self.workspace_id.is_none() {
            return Err(anyhow!("WORKSPACE profile fact must carry workspace_id"));
        }
        if self.stable_evidence_count == 0 {
            return Err(anyhow!("profile fact requires source evidence"));
        }
        if self.source_experience_ids.is_empty() {
            return Err(anyhow!("profile fact requires source experience ids"));
        }
        Ok(())
    }
}
```

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod profile;

pub use profile::{
    ProfileFact, ProfileFactId, ProfileFactKind, ProfileFactScope, ProfileFactState,
};
```

**Step 4: Run the domain test**

Run: `cargo test -p zen-agent-domain --test profile_domain_smoke -q`

Expected: PASS.

**Step 5: Commit**

Run:

```bash
git add crates/zen-agent-domain/src/profile.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/profile_domain_smoke.rs
git commit -m "feat: add profile fact domain contract"
```

## Task 2: Add Profile Store Port

**Files:**

- Create: `crates/zen-agent-ports/src/profile_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/profile_ports_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/profile_ports_smoke.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProfileFact, ProfileFactId, ProfileFactState};
use zen_agent_ports::ProfileFactStorePort;

struct InMemoryProfileStore;

#[async_trait]
impl ProfileFactStorePort for InMemoryProfileStore {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact> {
        Ok(fact)
    }

    async fn get_profile_fact(&self, _profile_fact_id: &ProfileFactId) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn get_profile_fact_by_key(&self, _profile_key: &str) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn list_profile_facts(&self, _state: Option<ProfileFactState>, _limit: usize) -> Result<Vec<ProfileFact>> {
        Ok(Vec::new())
    }

    async fn list_active_profile_facts_for_context(&self, _workspace_id: &str, _limit: usize) -> Result<Vec<ProfileFact>> {
        Ok(Vec::new())
    }

    async fn disable_profile_fact(&self, _profile_fact_id: &ProfileFactId, _reason: String) -> Result<Option<ProfileFact>> {
        Ok(None)
    }

    async fn reset_profile_facts(&self) -> Result<u64> {
        Ok(0)
    }
}

#[tokio::test]
async fn profile_store_port_exposes_operator_and_prompt_queries() -> Result<()> {
    let store = InMemoryProfileStore;
    assert!(store.list_profile_facts(None, 16).await?.is_empty());
    assert!(store
        .list_active_profile_facts_for_context("default", 16)
        .await?
        .is_empty());
    assert_eq!(store.reset_profile_facts().await?, 0);
    Ok(())
}
```

**Step 2: Run the port test to verify failure**

Run: `cargo test -p zen-agent-ports --test profile_ports_smoke -q`

Expected: FAIL because `ProfileFactStorePort` does not exist.

**Step 3: Implement the minimal port**

Create `crates/zen-agent-ports/src/profile_store.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ProfileFact, ProfileFactId, ProfileFactState};

#[async_trait]
pub trait ProfileFactStorePort: Send + Sync {
    async fn upsert_profile_fact(&self, fact: ProfileFact) -> Result<ProfileFact>;

    async fn get_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
    ) -> Result<Option<ProfileFact>>;

    async fn get_profile_fact_by_key(&self, profile_key: &str) -> Result<Option<ProfileFact>>;

    async fn list_profile_facts(
        &self,
        state: Option<ProfileFactState>,
        limit: usize,
    ) -> Result<Vec<ProfileFact>>;

    async fn list_active_profile_facts_for_context(
        &self,
        workspace_id: &str,
        limit: usize,
    ) -> Result<Vec<ProfileFact>>;

    async fn disable_profile_fact(
        &self,
        profile_fact_id: &ProfileFactId,
        reason: String,
    ) -> Result<Option<ProfileFact>>;

    async fn reset_profile_facts(&self) -> Result<u64>;
}
```

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod profile_store;

pub use profile_store::ProfileFactStorePort;
```

**Step 4: Run the port test**

Run: `cargo test -p zen-agent-ports --test profile_ports_smoke -q`

Expected: PASS.

**Step 5: Commit**

Run:

```bash
git add crates/zen-agent-ports/src/profile_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/profile_ports_smoke.rs
git commit -m "feat: add profile fact store port"
```

## Task 3: Add SQLite Profile Store

**Files:**

- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/profile_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_profile_store_smoke.rs`

**Step 1: Write the failing SQLite store test**

Create `crates/zen-agent-adapters/tests/sqlite_profile_store_smoke.rs` with tests that:

- create a valid `ProfileFact` with one `ExperienceRecordId`;
- `upsert_profile_fact`;
- reopen the database and fetch by id and key;
- list only active facts for context;
- disable one fact and verify it is no longer active;
- reset all non-reset facts and verify `state == RESET`.

Use the helper shape already present in `sqlite_learning_store_smoke.rs` for temporary SQLite URLs and time values.

**Step 2: Run the SQLite test to verify failure**

Run: `cargo test -p zen-agent-adapters --test sqlite_profile_store_smoke -q`

Expected: FAIL because schema and adapter do not exist.

**Step 3: Add the table and indexes**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs`:

```sql
CREATE TABLE IF NOT EXISTS profile_facts (
    profile_fact_id TEXT PRIMARY KEY,
    profile_key TEXT NOT NULL UNIQUE,
    workspace_id TEXT,
    kind TEXT NOT NULL,
    scope TEXT NOT NULL,
    state TEXT NOT NULL,
    value TEXT NOT NULL,
    explanation TEXT NOT NULL,
    confidence INTEGER NOT NULL,
    stable_evidence_count INTEGER NOT NULL,
    source_experience_ids_json TEXT NOT NULL,
    disabled_reason TEXT,
    reset_at TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (kind IN ('PREFERENCE', 'RISK', 'WORKSPACE')),
    CHECK (scope IN ('USER', 'WORKSPACE')),
    CHECK (state IN ('CANDIDATE', 'ACTIVE', 'DISABLED', 'RESET')),
    CHECK (confidence >= 0 AND confidence <= 100),
    CHECK (stable_evidence_count >= 1),
    CHECK (
        (scope = 'USER' AND workspace_id IS NULL) OR
        (scope = 'WORKSPACE' AND workspace_id IS NOT NULL)
    )
);
```

Add indexes:

```sql
CREATE INDEX IF NOT EXISTS idx_profile_facts_state_updated
ON profile_facts(state, updated_at DESC, profile_fact_id DESC);

CREATE INDEX IF NOT EXISTS idx_profile_facts_workspace_state_updated
ON profile_facts(workspace_id, state, updated_at DESC, profile_fact_id DESC);
```

**Step 4: Implement `profile_store.rs`**

Create `crates/zen-agent-adapters/src/sqlite/profile_store.rs` implementing `ProfileFactStorePort` for `SqliteRuntimeStateStore`. Keep mapping functions local to this file:

```rust
fn profile_fact_to_row_values(fact: &ProfileFact) -> Result<(String, String)> {
    fact.validate()?;
    let source_json = serde_json::to_string(&fact.source_experience_ids)?;
    Ok((fact.state.as_str().to_owned(), source_json))
}
```

Use `INSERT ... ON CONFLICT(profile_key) DO UPDATE` so projection can merge stable evidence into the same fact key.

**Step 5: Export the module**

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod profile_store;
```

**Step 6: Run the SQLite profile test**

Run: `cargo test -p zen-agent-adapters --test sqlite_profile_store_smoke -q`

Expected: PASS.

**Step 7: Commit**

Run:

```bash
git add crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/profile_store.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/tests/sqlite_profile_store_smoke.rs
git commit -m "feat: persist profile facts in sqlite"
```

## Task 4: Add Stable Profile Projection From Experience Records

**Files:**

- Create: `crates/zen-agent-app/src/profile_projection.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/tests/profile_projection_smoke.rs`

**Step 1: Write failing app projection tests**

Create `crates/zen-agent-app/tests/profile_projection_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn first_matching_experience_creates_candidate_profile_fact() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(started.session_id.clone(), "please produce a concise implementation plan".to_owned())
        .await?;

    let facts = service.list_profile_facts(None, 16).await?;
    assert!(facts.iter().any(|fact| {
        fact.profile_key == "preference.output.concise_plans"
            && fact.state == "CANDIDATE"
            && fact.stable_evidence_count == 1
    }));
    Ok(())
}

#[tokio::test]
async fn second_matching_experience_promotes_profile_fact_to_active() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service
        .submit_prompt(started.session_id.clone(), "please produce a concise implementation plan".to_owned())
        .await?;
    service
        .submit_prompt(started.session_id.clone(), "another concise implementation plan please".to_owned())
        .await?;

    let facts = service.list_profile_facts(Some("ACTIVE".to_owned()), 16).await?;
    let fact = facts
        .iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active concise plan profile");
    assert_eq!(fact.kind, "PREFERENCE");
    assert_eq!(fact.scope, "USER");
    assert!(fact.confidence >= 70);
    assert_eq!(fact.stable_evidence_count, 2);
    assert!(fact.explanation.contains("source experience"));
    Ok(())
}

#[tokio::test]
async fn approval_denied_experience_creates_risk_candidate_but_does_not_remember_approval() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;
    let submitted = service
        .submit_prompt(started.session_id.clone(), "approval:deploy prod".to_owned())
        .await?;
    let approval_id = submitted.approval_request_id;

    service.deny_approval(approval_id, "too risky".to_owned()).await?;

    let facts = service.list_profile_facts(None, 16).await?;
    assert!(facts.iter().any(|fact| fact.kind == "RISK" && fact.state == "CANDIDATE"));
    assert!(service.list_remembered_approvals().await?.is_empty());
    Ok(())
}
```

If the current approval helper names differ, use existing helpers from `tool_approval_runtime_smoke.rs` and `session_runtime.rs`.

**Step 2: Run tests to verify failure**

Run: `cargo test -p zen-agent-app --test profile_projection_smoke -q`

Expected: FAIL because app profile projection and snapshots do not exist.

**Step 3: Add projection module**

Create `crates/zen-agent-app/src/profile_projection.rs` with deterministic helpers:

```rust
pub(crate) fn derive_profile_fact_update(
    workspace_id: &str,
    existing: Option<ProfileFact>,
    experience: &ExperienceRecord,
    task_input_text: &str,
    now: OffsetDateTime,
) -> Option<ProfileFact>
```

Rules:

- If `task_input_text` contains `concise` and `plan`, emit key `preference.output.concise_plans`, kind `PREFERENCE`, scope `USER`, value `Prefer concise implementation plans.`
- If `experience.signals` contains `approval_denied`, emit key `risk.approval.denied_actions`, kind `RISK`, scope `USER`, value `Treat previously denied actions as requiring explicit operator review.`
- If `task_input_text` contains `cargo test`, `pytest`, or `workspace`, emit key `workspace.default.validation_commands`, kind `WORKSPACE`, scope `WORKSPACE`, `workspace_id = Some(workspace_id.to_owned())`.
- First evidence creates `CANDIDATE`, `confidence = 50`, `stable_evidence_count = 1`.
- A matching second source experience promotes to `ACTIVE`, `confidence = 75`, `stable_evidence_count = 2`.
- More matching evidence keeps `ACTIVE`, caps confidence at `95`, and appends unique source experience ids.
- Disabled or reset facts must not be reactivated silently; create no update and rely on operator reset/enable work in later milestones.

**Step 4: Wire projection after experience projection**

Modify `crates/zen-agent-app/src/session_runtime.rs`:

- Add `ProfileFactStorePort` as a new generic store dependency after the M1 experience store.
- Add a service field `profile_fact_store`.
- After `project_terminal_experience_for_task` creates or finds an experience record, call `project_profile_for_experience`.
- `project_profile_for_experience` loads the existing fact by key, applies stable rules, and upserts only candidate/active facts.
- Profile projection errors must not change task lifecycle, transcript, experience record, approval, or diagnostics truth.

**Step 5: Add app snapshots and methods**

In `session_runtime.rs`, add:

```rust
pub struct ProfileFactSnapshot {
    pub profile_fact_id: String,
    pub profile_key: String,
    pub workspace_id: Option<String>,
    pub kind: String,
    pub scope: String,
    pub state: String,
    pub value: String,
    pub explanation: String,
    pub confidence: u8,
    pub stable_evidence_count: u32,
    pub source_experience_ids: Vec<String>,
    pub disabled_reason: Option<String>,
}
```

Add public methods:

```rust
pub async fn list_profile_facts(
    &self,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<ProfileFactSnapshot>>;

pub async fn get_profile_fact(
    &self,
    profile_fact_id: String,
) -> Result<Option<ProfileFactSnapshot>>;

pub async fn explain_profile_fact(
    &self,
    profile_fact_id: String,
) -> Result<Option<String>>;

pub async fn disable_profile_fact(
    &self,
    profile_fact_id: String,
    reason: String,
) -> Result<Option<ProfileFactSnapshot>>;

pub async fn reset_profile_facts(&self) -> Result<u64>;
```

**Step 6: Update builders and exports**

Modify `crates/zen-agent-app/src/lib.rs`:

- Add `mod profile_projection;`
- Export `ProfileFactSnapshot`.
- Add the new `SqliteRuntimeStateStore` generic parameter in all app service type aliases.
- Pass `store.clone()` as the profile store in every `SessionRuntimeAppService::new(...)` call.

**Step 7: Run projection tests**

Run: `cargo test -p zen-agent-app --test profile_projection_smoke -q`

Expected: PASS.

**Step 8: Run M1 regression**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 9: Commit**

Run:

```bash
git add crates/zen-agent-app/src/profile_projection.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/profile_projection_smoke.rs
git commit -m "feat: project experience records into profile facts"
```

## Task 5: Inject Active Profile Facts Into Prompt Assembly With Evidence

**Files:**

- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Create: `crates/zen-agent-app/tests/profile_prompt_assembly_smoke.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`

**Step 1: Write failing prompt assembly tests**

Create `crates/zen-agent-app/tests/profile_prompt_assembly_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn active_profile_facts_are_injected_into_system_context() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    service.submit_prompt(started.session_id.clone(), "concise implementation plan".to_owned()).await?;
    service.submit_prompt(started.session_id.clone(), "another concise implementation plan".to_owned()).await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id.clone(), "use my preferences".to_owned())
        .await?;

    assert!(captured[0].content.contains("ACTIVE PROFILE FACTS"));
    assert!(captured[0].content.contains("Prefer concise implementation plans."));
    Ok(())
}

#[tokio::test]
async fn disabled_profile_facts_are_not_injected() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    service.submit_prompt(started.session_id.clone(), "concise implementation plan".to_owned()).await?;
    service.submit_prompt(started.session_id.clone(), "another concise implementation plan".to_owned()).await?;

    let fact = service
        .list_profile_facts(Some("ACTIVE".to_owned()), 16)
        .await?
        .into_iter()
        .find(|fact| fact.profile_key == "preference.output.concise_plans")
        .expect("active fact");
    service
        .disable_profile_fact(fact.profile_fact_id, "operator disabled".to_owned())
        .await?;

    let captured = service
        .submit_prompt_and_capture_messages(started.session_id, "use my preferences".to_owned())
        .await?;
    assert!(!captured[0].content.contains("ACTIVE PROFILE FACTS"));
    Ok(())
}
```

**Step 2: Run tests to verify failure**

Run: `cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q`

Expected: FAIL because prompt assembly has no profile input.

**Step 3: Update prompt assembly API**

Modify `crates/zen-agent-app/src/prompt_assembly.rs`:

- Import `ProfileFact`.
- Add `profile_fact_count: usize` to `PromptAssemblyTrace`.
- Add `profile_facts: &[ProfileFact]` to `assemble_turn_messages_with_trace` and `assemble_replay_messages_with_trace`.
- Render active profile facts after memory and before skills:

```rust
fn render_profile_context(profile_facts: &[ProfileFact]) -> String {
    if profile_facts.is_empty() {
        return String::new();
    }
    let lines = profile_facts
        .iter()
        .map(|fact| {
            format!(
                "- [{}:{} confidence={}] {}",
                fact.kind.as_str(),
                fact.profile_key,
                fact.confidence,
                fact.value
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!("\n\nACTIVE PROFILE FACTS\n{lines}")
}
```

**Step 4: Wire active profile lookup in app service**

Modify `session_runtime.rs` where memories are loaded:

- Query `profile_fact_store.list_active_profile_facts_for_context(&session.workspace_id, 16)`.
- On success, pass active facts into prompt assembly.
- On failure, continue the current turn with empty profile facts and set profile context status to `DEGRADED`.
- Include `profile_facts=<count>` and `profile_context=<ok|skipped|degraded>` in the existing `ContextSignalEmitted` note.

**Step 5: Add diagnostics fields**

Extend `SessionDiagnosticsSnapshot`:

```rust
pub profile_context_state: Option<String>,
pub profile_context_count: Option<u32>,
```

Parse these from the latest context signal note the same way memory recall is parsed.

**Step 6: Add diagnostics test**

Add to `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_surfaces_profile_context_evidence() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;
    service.submit_prompt(started.session_id.clone(), "concise implementation plan".to_owned()).await?;
    service.submit_prompt(started.session_id.clone(), "another concise implementation plan".to_owned()).await?;
    service.submit_prompt(started.session_id.clone(), "use profile".to_owned()).await?;

    let diagnostics = service.inspect_session(started.session_id, 0, 32).await?;
    assert_eq!(diagnostics.profile_context_state.as_deref(), Some("OK"));
    assert_eq!(diagnostics.profile_context_count, Some(1));
    Ok(())
}
```

**Step 7: Run tests**

Run:

```bash
cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_profile_context_evidence -q
```

Expected: PASS.

**Step 8: Commit**

Run:

```bash
git add crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/profile_prompt_assembly_smoke.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs
git commit -m "feat: inject active profile facts into prompt context"
```

## Task 6: Add gRPC Profile Control Surface

**Files:**

- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs` if required by generated API assertions

**Step 1: Write failing gRPC tests**

Add to `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_profile_control_lists_explains_disables_and_resets_profile_facts() -> Result<()> {
    let fixture = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(fixture.endpoint.clone()).await?;
    let mut profile_client = ProfileControlClient::connect(fixture.endpoint).await?;

    let started = session_client.start_session(StartSessionRequest {}).await?.into_inner();
    session_client.submit_prompt(SubmitPromptRequest {
        session_id: started.session_id.clone(),
        prompt_text: "concise implementation plan".to_owned(),
        skill_names: Vec::new(),
    }).await?;
    session_client.submit_prompt(SubmitPromptRequest {
        session_id: started.session_id,
        prompt_text: "another concise implementation plan".to_owned(),
        skill_names: Vec::new(),
    }).await?;

    let listed = profile_client
        .list_profile_facts(ListProfileFactsRequest { state: "ACTIVE".to_owned(), limit: 16 })
        .await?
        .into_inner();
    assert_eq!(listed.facts.len(), 1);
    let fact_id = listed.facts[0].profile_fact_id.clone();

    let explained = profile_client
        .explain_profile_fact(ExplainProfileFactRequest { profile_fact_id: fact_id.clone() })
        .await?
        .into_inner();
    assert!(explained.explanation.contains("source experience"));

    let disabled = profile_client
        .disable_profile_fact(DisableProfileFactRequest {
            profile_fact_id: fact_id,
            reason: "operator disabled".to_owned(),
        })
        .await?
        .into_inner();
    assert_eq!(disabled.fact.unwrap().state, "DISABLED");

    let reset = profile_client
        .reset_profile_facts(ResetProfileFactsRequest {})
        .await?
        .into_inner();
    assert!(reset.reset_count >= 1);
    Ok(())
}
```

Use existing fixture helper names from the file.

**Step 2: Run gRPC test to verify failure**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_profile_control_lists_explains_disables_and_resets_profile_facts -q`

Expected: FAIL because proto and service do not exist.

**Step 3: Add proto messages and service**

Modify `control_plane.proto`:

```proto
message ProfileFactSnapshot {
  string profile_fact_id = 1;
  string profile_key = 2;
  string workspace_id = 3;
  string kind = 4;
  string scope = 5;
  string state = 6;
  string value = 7;
  string explanation = 8;
  uint32 confidence = 9;
  uint32 stable_evidence_count = 10;
  repeated string source_experience_ids = 11;
  string disabled_reason = 12;
}

message ListProfileFactsRequest {
  string state = 1;
  uint32 limit = 2;
}

message ListProfileFactsReply {
  repeated ProfileFactSnapshot facts = 1;
}

message GetProfileFactRequest {
  string profile_fact_id = 1;
}

message GetProfileFactReply {
  optional ProfileFactSnapshot fact = 1;
}

message ExplainProfileFactRequest {
  string profile_fact_id = 1;
}

message ExplainProfileFactReply {
  string profile_fact_id = 1;
  string explanation = 2;
  repeated string source_experience_ids = 3;
}

message DisableProfileFactRequest {
  string profile_fact_id = 1;
  string reason = 2;
}

message DisableProfileFactReply {
  optional ProfileFactSnapshot fact = 1;
}

message ResetProfileFactsRequest {}

message ResetProfileFactsReply {
  uint64 reset_count = 1;
}

service ProfileControl {
  rpc ListProfileFacts(ListProfileFactsRequest) returns (ListProfileFactsReply);
  rpc GetProfileFact(GetProfileFactRequest) returns (GetProfileFactReply);
  rpc ExplainProfileFact(ExplainProfileFactRequest) returns (ExplainProfileFactReply);
  rpc DisableProfileFact(DisableProfileFactRequest) returns (DisableProfileFactReply);
  rpc ResetProfileFacts(ResetProfileFactsRequest) returns (ResetProfileFactsReply);
}
```

Add profile diagnostics fields to `GetSessionDiagnosticsReply`:

```proto
string profile_context_state = 42;
uint32 profile_context_count = 43;
```

Use the next available field numbers if these have changed.

**Step 4: Map gRPC to app service**

Modify `bins/zen-agent-service/src/grpc.rs`:

- Register `ProfileControlServer`.
- Map proto requests to app methods.
- Convert app `ProfileFactSnapshot` to proto `ProfileFactSnapshot`.
- Map empty `state` to `None`; otherwise pass `Some(state)`.
- Keep CLI/TUI thin by exposing only gRPC control plane.

**Step 5: Run proto and gRPC tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_profile_control_lists_explains_disables_and_resets_profile_facts -q
```

Expected: PASS.

**Step 6: Commit**

Run:

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs
git commit -m "feat: expose profile control over grpc"
```

## Task 7: Add CLI And TUI Thin-Client Profile Surfaces

**Files:**

- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Write failing CLI tests**

Add tests to `bins/zen-agent-cli/tests/cli_smoke.rs` that assert:

- `format_profile_facts(&[fact])` includes `profile_key`, `state`, `confidence`, and source count.
- `format_profile_explanation(...)` includes the explanation and source experience ids.
- `format_diagnostics(...)` includes `profile context: OK 1` when diagnostics carries profile context fields.

**Step 2: Run CLI tests to verify failure**

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

Expected: FAIL because client snapshots and formatters do not exist.

**Step 3: Implement CLI client and formatters**

Modify `bins/zen-agent-cli/src/client.rs`:

- Add `ProfileFactSnapshot`.
- Add `list_profile_facts(endpoint, state, limit)`.
- Add `get_profile_fact(endpoint, profile_fact_id)`.
- Add `explain_profile_fact(endpoint, profile_fact_id)`.
- Add `disable_profile_fact(endpoint, profile_fact_id, reason)`.
- Add `reset_profile_facts(endpoint)`.

Modify `bins/zen-agent-cli/src/lib.rs`:

```rust
pub fn format_profile_facts(facts: &[client::ProfileFactSnapshot]) -> String {
    facts
        .iter()
        .map(|fact| {
            format!(
                "profile_fact_id: {}\nprofile_key: {}\nkind: {}\nscope: {}\nstate: {}\nconfidence: {}\nstable_evidence_count: {}\nvalue: {}\n",
                fact.profile_fact_id,
                fact.profile_key,
                fact.kind,
                fact.scope,
                fact.state,
                fact.confidence,
                fact.stable_evidence_count,
                fact.value
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}
```

Add command runners:

- `run_profile_list_command`
- `run_profile_get_command`
- `run_profile_explain_command`
- `run_profile_disable_command`
- `run_profile_reset_command`

Modify `bins/zen-agent-cli/src/main.rs` to add `profile list|get|explain|disable|reset` subcommands. Follow the existing command style and keep all data coming from gRPC client methods.

**Step 4: Write failing TUI tests**

Add tests to `bins/zen-agent-tui/tests/tui_smoke.rs`:

- Rendering a profile list contains `Profile` title and active fact key.
- Chat workflow or diagnostics panel includes `profile: OK 1` when the snapshot includes profile context.

**Step 5: Implement TUI rendering**

Modify `bins/zen-agent-tui/src/client.rs` to carry profile diagnostics fields in `SessionDiagnosticsSnapshot`.

Modify `bins/zen-agent-tui/src/ui.rs`:

- Add `draw_profile_dashboard`.
- Add `render_profile_dashboard_to_string`.
- Add profile context signal to chat/diagnostics rendering next to memory/recovery.

**Step 6: Run CLI/TUI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

Run:

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add profile inspect controls to cli and tui"
```

## Task 8: Harden Profile Safety, Degradation, And Documentation Evidence

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/profile_projection_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-profile-operator-notes.md`

**Step 1: Add safety regression tests**

Add tests proving:

- Active risk profile facts do not auto-approve a later high-risk approval request.
- Disabled facts remain excluded from prompt context after another matching experience.
- Profile store failure during prompt context load degrades profile context but still completes the turn.

Use existing fault-injection pattern from `FaultInjectingMemoryStore`; add a `FaultInjectingProfileFactStore` only inside app test support if needed.

**Step 2: Run safety tests**

Run:

```bash
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

**Step 3: Create operator notes**

Create `docs/operations/2026-05-13-zen-agent-v0.4-profile-operator-notes.md`:

```markdown
# Zen Agent v0.4 Profile Operator Notes

## Scope

`v0.4-M2` adds service-owned profile facts derived from persisted experience records.

## Operator Controls

- List profile facts by state.
- Inspect profile fact value, explanation, confidence, and source experience ids.
- Disable a profile fact without deleting source evidence.
- Reset profile facts when the local profile should be rebuilt.

## Safety Boundaries

- Profile facts are separate from runtime memory.
- Profile facts do not create remembered approvals.
- Risk profile facts do not bypass approval policy.
- Disabled and reset facts are not injected into prompt context.

## Limitations

- M2 uses deterministic stable update rules.
- M2 does not generate skill candidates.
- M2 does not activate or mutate skills.
- M2 does not add multi-channel ingress.
```

**Step 4: Update milestone status**

Modify `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md` under `V0.4-M2` after implementation:

- Change status from 未启动 to 已落地.
- Link this plan.
- Add actual evidence commands from this plan.
- Record that profile facts are independent from memory and cannot bypass approval policy.

**Step 5: Run focused M2 verification**

Run:

```bash
cargo test -p zen-agent-domain --test profile_domain_smoke -q
cargo test -p zen-agent-ports --test profile_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_profile_store_smoke -q
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_profile_control_lists_explains_disables_and_resets_profile_facts -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 6: Run regression smoke**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 7: Commit**

Run:

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/profile_projection_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md docs/operations/2026-05-13-zen-agent-v0.4-profile-operator-notes.md
git commit -m "docs: record v0.4 m2 profile evidence"
```

## Final Verification

Run:

```bash
cargo test -p zen-agent-domain --test profile_domain_smoke -q
cargo test -p zen-agent-ports --test profile_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_profile_store_smoke -q
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -q
```

Expected: PASS.

## Rollback Boundary

- Rolling back M2 must not delete or alter existing v0.3.3 runtime tables or M1 `experience_records`.
- If profile projection breaks task execution, disable only profile projection and keep experience projection intact.
- If prompt profile injection fails, continue the turn without profile facts and mark `profile_context=degraded`.
- If gRPC profile controls fail, remove only the profile control service mapping; do not make CLI/TUI read SQLite directly.
- Profile facts must never be used to create remembered approvals or bypass approval policy.
