# V0.4-M4 Skill Lifecycle Registry Versioning Rollback Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build a service-owned skill lifecycle registry that converts reviewed `ACCEPTED` skill candidates into inactive versioned skill entries, then lets the operator activate, disable, retire, roll back, and inspect effectiveness without mutating filesystem skills.

**Architecture:** Add `SkillRegistryEntry`, `SkillVersion`, rollout state, lifecycle state, and effectiveness metrics in `zen-agent-domain`, with a `SkillRegistryStorePort` and SQLite persistence next to the M3 skill candidate store. `SessionRuntimeAppService` owns lifecycle truth, converts only accepted candidates into inactive versions, injects only active skill versions into prompt assembly, records version evidence through runtime events/diagnostics, and updates usage metrics after terminal tasks. gRPC, CLI, and TUI remain thin clients.

**Tech Stack:** Rust workspace, async traits, `sqlx` SQLite, `tonic` protobuf/gRPC, existing prompt assembly/runtime event flow, CLI/TUI smoke tests, TDD with focused `cargo test -p ... --test ... -q` commands.

## Source Context

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m3-skill-candidate-pipeline-operator-review-implementation-plan.md`
- M3 commit: `fbed12e feat: complete v0.4 m3 skill candidate review queue`
- Current M3 files:
  - `crates/zen-agent-domain/src/skill_candidate.rs`
  - `crates/zen-agent-ports/src/skill_candidate_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/skill_candidate_store.rs`
  - `crates/zen-agent-app/src/skill_candidate_pipeline.rs`
  - `crates/zen-agent-app/src/session_runtime.rs`
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
  - `bins/zen-agent-cli/src/client.rs`
  - `bins/zen-agent-tui/src/client.rs`

## Current Baseline

- `v0.4-M3` is implemented and committed. `ACCEPTED` skill candidates are review decisions only.
- `SessionRuntimeAppService` already owns `SkillCandidateStorePort` as generic parameter `J`.
- `SkillDescriptor` and `FilesystemSkillCatalog` are still static prompt-context descriptors. They must remain seed/context descriptors and must not become lifecycle truth.
- Prompt assembly currently injects explicit `skill_names` resolved through `ExtensionCatalogPort`; active profile facts are loaded automatically, but active skill versions are not.
- `RuntimeEventKind::SkillContextAttached` currently carries only `{ task_id, skill_name }`. M4 must add version evidence without breaking old event handling.

## M4 Scope

In scope:

- Domain vocabulary for registry entries, versions, lifecycle state, rollout state, rollback target, source candidate, content hash, and effectiveness metrics.
- SQLite persistence for registry entries and immutable version history.
- App workflow to create an inactive skill version from an `ACCEPTED` candidate.
- Operator controls to activate, disable, retire, and roll back active skill versions.
- Prompt assembly injection of active skill versions only.
- Runtime event or diagnostics evidence that names the active skill version used in a turn.
- Effectiveness metric updates after terminal tasks.
- gRPC/CLI/TUI thin-client lifecycle surfaces.

Out of scope:

- No filesystem skill writes.
- No auto-activation from candidate acceptance.
- No model/LLM-generated skill rewriting.
- No multi-channel ingress, MCP, ACP, browser, voice, persistent shell, plugin runtime, or provider/router expansion.
- No deletion of skill version history during rollback/retire.

## Lifecycle Rules

- `ACCEPTED` candidate -> `SkillRegistryEntry` + first `SkillVersion` in `INACTIVE` rollout state.
- Candidate states other than `ACCEPTED` must be rejected by lifecycle import.
- Activating a version sets that version `ACTIVE` and deactivates any previous active version for the same registry entry.
- Disabling a registry entry prevents prompt injection but preserves all versions and metrics.
- Retiring a registry entry prevents future activation but preserves all versions and metrics.
- Rolling back only switches to an existing version id; it never creates a new version and never deletes history.
- Prompt assembly loads active lifecycle versions automatically. Filesystem skill descriptors remain explicit `--skill` prompt context only.
- Effectiveness metrics are coarse M4 counters: usage count, successful usage count, failed usage count, operator correction count, latest outcome, updated_at.

## Task 1: Skill Lifecycle Domain Model

**Files:**
- Create: `crates/zen-agent-domain/src/skill_lifecycle.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Test: `crates/zen-agent-domain/tests/skill_lifecycle_domain_smoke.rs`

**Step 1: Write the failing domain smoke test**

Create `crates/zen-agent-domain/tests/skill_lifecycle_domain_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillRegistryEntry, SkillRegistryEntryId,
    SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness, SkillVersionId,
    SkillVersionRolloutState,
};

#[test]
fn skill_lifecycle_entry_validates_versioned_inactive_import_contract() {
    let now = OffsetDateTime::now_utc();
    let entry = SkillRegistryEntry {
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise implementation plans with focused validation.".to_owned(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: Some(SkillCandidateId(Uuid::new_v4())),
        created_at: now,
        updated_at: now,
    };
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry.skill_registry_entry_id.clone(),
        version: 1,
        source_candidate_id: entry.source_candidate_id.clone(),
        content_hash: "sha256:concise-planning-v1".to_owned(),
        context_blocks: vec![SkillContextBlock::new(
            "Planning workflow",
            "Prefer concise implementation plans with focused validation commands.",
        )],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "Imported from accepted M3 candidate.".to_owned(),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    entry.validate().expect("entry should be valid");
    version.validate().expect("version should be valid");
    assert_eq!(entry.state.as_str(), "ACTIVE");
    assert_eq!(version.rollout_state.as_str(), "INACTIVE");
}

#[test]
fn active_version_requires_context_blocks_and_hash() {
    let now = OffsetDateTime::now_utc();
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        version: 1,
        source_candidate_id: None,
        content_hash: String::new(),
        context_blocks: Vec::new(),
        rollout_state: SkillVersionRolloutState::Active,
        rollback_target_version_id: None,
        operator_note: "bad".to_owned(),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };

    assert!(version.validate().is_err());
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-domain --test skill_lifecycle_domain_smoke -q`

Expected: FAIL because `skill_lifecycle` domain types do not exist.

**Step 3: Implement the domain model**

Create `crates/zen-agent-domain/src/skill_lifecycle.rs` with:

```rust
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{SkillCandidateId, SkillContextBlock};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillRegistryEntryId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillVersionId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillRegistryEntryState {
    Active,
    Disabled,
    Retired,
}

impl SkillRegistryEntryState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Active => "ACTIVE",
            Self::Disabled => "DISABLED",
            Self::Retired => "RETIRED",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillVersionRolloutState {
    Inactive,
    Active,
    RolledBack,
}

impl SkillVersionRolloutState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Inactive => "INACTIVE",
            Self::Active => "ACTIVE",
            Self::RolledBack => "ROLLED_BACK",
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillVersionEffectiveness {
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillRegistryEntry {
    pub skill_registry_entry_id: SkillRegistryEntryId,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: SkillRegistryEntryState,
    pub active_version_id: Option<SkillVersionId>,
    pub source_candidate_id: Option<SkillCandidateId>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillVersion {
    pub skill_version_id: SkillVersionId,
    pub skill_registry_entry_id: SkillRegistryEntryId,
    pub version: u32,
    pub source_candidate_id: Option<SkillCandidateId>,
    pub content_hash: String,
    pub context_blocks: Vec<SkillContextBlock>,
    pub rollout_state: SkillVersionRolloutState,
    pub rollback_target_version_id: Option<SkillVersionId>,
    pub operator_note: String,
    pub effectiveness: SkillVersionEffectiveness,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

Add `validate()` on `SkillRegistryEntry` and `SkillVersion`:

- entry stable/display/description cannot be empty
- active entry with `active_version_id=None` is valid because imported entries start inactive
- retired entries can keep active_version_id empty or historical
- version must be >= 1
- content hash cannot be empty
- context_blocks cannot be empty
- block title/content cannot be empty
- `operator_note` cannot be empty

**Step 4: Export the model**

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod skill_lifecycle;

pub use skill_lifecycle::{
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionEffectiveness, SkillVersionId, SkillVersionRolloutState,
};
```

**Step 5: Run test to verify it passes**

Run: `cargo test -p zen-agent-domain --test skill_lifecycle_domain_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/src/skill_lifecycle.rs crates/zen-agent-domain/tests/skill_lifecycle_domain_smoke.rs
git commit -m "feat: add skill lifecycle domain model"
```

## Task 2: Skill Registry Store Port And SQLite Persistence

**Files:**
- Create: `crates/zen-agent-ports/src/skill_registry_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/skill_registry_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Test: `crates/zen-agent-ports/tests/skill_registry_store_ports_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_skill_registry_store_smoke.rs`

**Step 1: Write failing port smoke test**

Create `crates/zen-agent-ports/tests/skill_registry_store_ports_smoke.rs`:

```rust
use async_trait::async_trait;
use zen_agent_domain::{
    SkillRegistryEntry, SkillRegistryEntryId, SkillRegistryEntryState, SkillVersion,
    SkillVersionId, SkillVersionRolloutState,
};
use zen_agent_ports::SkillRegistryStorePort;

#[derive(Clone)]
struct CompileOnlySkillRegistryStore;

#[async_trait]
impl SkillRegistryStorePort for CompileOnlySkillRegistryStore {
    async fn upsert_skill_registry_entry(
        &self,
        entry: SkillRegistryEntry,
    ) -> anyhow::Result<SkillRegistryEntry> {
        Ok(entry)
    }

    async fn create_skill_version(&self, version: SkillVersion) -> anyhow::Result<SkillVersion> {
        Ok(version)
    }

    async fn get_skill_registry_entry(
        &self,
        _id: &SkillRegistryEntryId,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn get_skill_registry_entry_by_stable_name(
        &self,
        _stable_name: &str,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn get_skill_version(
        &self,
        _id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn list_skill_registry_entries(
        &self,
        _state: Option<SkillRegistryEntryState>,
        _limit: usize,
    ) -> anyhow::Result<Vec<SkillRegistryEntry>> {
        Ok(Vec::new())
    }

    async fn list_skill_versions(
        &self,
        _entry_id: &SkillRegistryEntryId,
    ) -> anyhow::Result<Vec<SkillVersion>> {
        Ok(Vec::new())
    }

    async fn list_active_skill_versions(&self) -> anyhow::Result<Vec<SkillVersion>> {
        Ok(Vec::new())
    }

    async fn set_active_skill_version(
        &self,
        _entry_id: &SkillRegistryEntryId,
        _version_id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn set_skill_registry_entry_state(
        &self,
        _entry_id: &SkillRegistryEntryId,
        _state: SkillRegistryEntryState,
    ) -> anyhow::Result<Option<SkillRegistryEntry>> {
        Ok(None)
    }

    async fn mark_skill_version_rolled_back(
        &self,
        _from_version_id: &SkillVersionId,
        _to_version_id: &SkillVersionId,
    ) -> anyhow::Result<Option<SkillVersion>> {
        Ok(None)
    }

    async fn update_skill_version_effectiveness(
        &self,
        version: SkillVersion,
    ) -> anyhow::Result<SkillVersion> {
        Ok(version)
    }
}

#[test]
fn skill_registry_store_port_is_runtime_compatible() {
    fn assert_port<T: SkillRegistryStorePort + Send + Sync>() {}
    assert_port::<CompileOnlySkillRegistryStore>();
}
```

**Step 2: Run port test to verify it fails**

Run: `cargo test -p zen-agent-ports --test skill_registry_store_ports_smoke -q`

Expected: FAIL because `SkillRegistryStorePort` does not exist.

**Step 3: Add the port**

Create `crates/zen-agent-ports/src/skill_registry_store.rs` with the trait from Step 1.

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod skill_registry_store;
pub use skill_registry_store::SkillRegistryStorePort;
```

**Step 4: Write failing SQLite smoke test**

Create `crates/zen-agent-adapters/tests/sqlite_skill_registry_store_smoke.rs`:

```rust
use anyhow::Result;
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    SkillCandidateId, SkillContextBlock, SkillRegistryEntry, SkillRegistryEntryId,
    SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness, SkillVersionId,
    SkillVersionRolloutState,
};
use zen_agent_ports::SkillRegistryStorePort;

#[tokio::test]
async fn sqlite_skill_registry_store_versions_activation_and_rollback() -> Result<()> {
    let store = SqliteRuntimeStateStore::connect(&temp_sqlite_database_url("skill-registry")).await?;
    let now = OffsetDateTime::now_utc();
    let entry_id = SkillRegistryEntryId(Uuid::new_v4());
    let candidate_id = SkillCandidateId(Uuid::new_v4());
    let entry = SkillRegistryEntry {
        skill_registry_entry_id: entry_id.clone(),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise implementation plans.".to_owned(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: Some(candidate_id.clone()),
        created_at: now,
        updated_at: now,
    };
    let version1 = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry_id.clone(),
        version: 1,
        source_candidate_id: Some(candidate_id),
        content_hash: "sha256:v1".to_owned(),
        context_blocks: vec![SkillContextBlock::new("Workflow", "Prefer concise plans.")],
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note: "candidate import".to_owned(),
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };
    let version2 = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        version: 2,
        content_hash: "sha256:v2".to_owned(),
        operator_note: "manual test second version".to_owned(),
        ..version1.clone()
    };

    store.upsert_skill_registry_entry(entry.clone()).await?;
    store.create_skill_version(version1.clone()).await?;
    store.create_skill_version(version2.clone()).await?;

    let active = store
        .set_active_skill_version(&entry_id, &version2.skill_version_id)
        .await?
        .expect("active version");
    assert_eq!(active.rollout_state, SkillVersionRolloutState::Active);

    let active_versions = store.list_active_skill_versions().await?;
    assert_eq!(active_versions.len(), 1);
    assert_eq!(active_versions[0].skill_version_id, version2.skill_version_id);

    store
        .mark_skill_version_rolled_back(&version2.skill_version_id, &version1.skill_version_id)
        .await?
        .expect("rolled back from version");
    let rolled_back = store
        .get_skill_version(&version2.skill_version_id)
        .await?
        .expect("version 2");
    assert_eq!(rolled_back.rollout_state, SkillVersionRolloutState::RolledBack);
    assert_eq!(
        rolled_back.rollback_target_version_id,
        Some(version1.skill_version_id)
    );
    assert_eq!(store.list_skill_versions(&entry_id).await?.len(), 2);
    Ok(())
}

fn temp_sqlite_database_url(name: &str) -> String {
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-{name}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}
```

**Step 5: Run SQLite test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test sqlite_skill_registry_store_smoke -q`

Expected: FAIL because schema and implementation do not exist.

**Step 6: Add SQLite schema**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` to create:

```sql
CREATE TABLE IF NOT EXISTS skill_registry_entries (
    skill_registry_entry_id TEXT PRIMARY KEY,
    stable_name TEXT NOT NULL UNIQUE,
    display_name TEXT NOT NULL,
    description TEXT NOT NULL,
    state TEXT NOT NULL,
    active_version_id TEXT,
    source_candidate_id TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (state IN ('ACTIVE', 'DISABLED', 'RETIRED'))
);
```

```sql
CREATE TABLE IF NOT EXISTS skill_versions (
    skill_version_id TEXT PRIMARY KEY,
    skill_registry_entry_id TEXT NOT NULL,
    version INTEGER NOT NULL,
    source_candidate_id TEXT,
    content_hash TEXT NOT NULL,
    context_blocks_json TEXT NOT NULL,
    rollout_state TEXT NOT NULL,
    rollback_target_version_id TEXT,
    operator_note TEXT NOT NULL,
    effectiveness_json TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(skill_registry_entry_id) REFERENCES skill_registry_entries(skill_registry_entry_id),
    UNIQUE(skill_registry_entry_id, version),
    CHECK (version >= 1),
    CHECK (rollout_state IN ('INACTIVE', 'ACTIVE', 'ROLLED_BACK'))
);
```

Add indexes:

- `idx_skill_registry_entries_state_updated` on `(state, updated_at DESC, skill_registry_entry_id DESC)`
- `idx_skill_versions_entry_version` on `(skill_registry_entry_id, version DESC)`
- `idx_skill_versions_rollout_updated` on `(rollout_state, updated_at DESC, skill_version_id DESC)`

**Step 7: Implement SQLite store**

Create `crates/zen-agent-adapters/src/sqlite/skill_registry_store.rs`.

Implementation requirements:

- Validate entry/version before writes.
- Serialize `context_blocks` and `effectiveness` as JSON.
- `set_active_skill_version` must:
  - fetch entry and version
  - reject activation when entry is `DISABLED` or `RETIRED`
  - set all other versions for entry to `INACTIVE`
  - set selected version to `ACTIVE`
  - set entry `active_version_id`
- `mark_skill_version_rolled_back` must:
  - set from version `ROLLED_BACK`
  - set `rollback_target_version_id`
  - activate target version by calling `set_active_skill_version`
- `list_active_skill_versions` must join entries so disabled/retired entries are excluded.

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod skill_registry_store;
```

**Step 8: Run focused store tests**

Run:

```bash
cargo test -p zen-agent-ports --test skill_registry_store_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_skill_registry_store_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/src/skill_registry_store.rs crates/zen-agent-ports/tests/skill_registry_store_ports_smoke.rs crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/src/sqlite/skill_registry_store.rs crates/zen-agent-adapters/tests/sqlite_skill_registry_store_smoke.rs
git commit -m "feat: persist skill lifecycle registry"
```

## Task 3: Candidate Import And App Lifecycle Controls

**Files:**
- Create: `crates/zen-agent-app/src/skill_lifecycle.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`

**Step 1: Write failing app smoke tests**

Create `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn accepted_candidate_imports_inactive_skill_version() -> Result<()> {
    let app = zen_agent_app::build_sqlite_backed_app_service().await?;
    let session = app.start_session().await?;
    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    app.submit_prompt(
        session.session_id,
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;
    let candidate = app
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?
        .remove(0);
    let accepted = app
        .accept_skill_candidate(candidate.skill_candidate_id.clone(), "candidate only".to_owned())
        .await?
        .expect("accepted candidate");

    let imported = app
        .import_accepted_skill_candidate(accepted.skill_candidate_id, "import for M4".to_owned())
        .await?;
    assert_eq!(imported.state, "ACTIVE");
    assert!(imported.active_version_id.is_none());
    assert_eq!(imported.versions.len(), 1);
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");
    Ok(())
}

#[tokio::test]
async fn non_accepted_candidate_cannot_be_imported_to_lifecycle() -> Result<()> {
    let app = zen_agent_app::build_sqlite_backed_app_service().await?;
    let session = app.start_session().await?;
    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    let candidate = app.list_skill_candidates(None, 20).await?.remove(0);

    let err = app
        .import_accepted_skill_candidate(candidate.skill_candidate_id, "bad import".to_owned())
        .await
        .expect_err("proposed candidate must not import");
    assert!(err.to_string().contains("ACCEPTED"));
    Ok(())
}
```

**Step 2: Run app test to verify it fails**

Run: `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`

Expected: FAIL because lifecycle app APIs do not exist.

**Step 3: Add app snapshots and helpers**

In `crates/zen-agent-app/src/session_runtime.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVersionSnapshot {
    pub skill_version_id: String,
    pub version: u32,
    pub rollout_state: String,
    pub content_hash: String,
    pub context_titles: Vec<String>,
    pub usage_count: u64,
    pub successful_usage_count: u64,
    pub failed_usage_count: u64,
    pub operator_correction_count: u64,
    pub latest_outcome: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRegistryEntrySnapshot {
    pub skill_registry_entry_id: String,
    pub stable_name: String,
    pub display_name: String,
    pub description: String,
    pub state: String,
    pub active_version_id: Option<String>,
    pub source_candidate_id: Option<String>,
    pub versions: Vec<SkillVersionSnapshot>,
}
```

Add snapshot mappers:

- `build_skill_registry_entry_snapshot(entry, versions)`
- `build_skill_version_snapshot(version)`

Export snapshots from `crates/zen-agent-app/src/lib.rs`.

**Step 4: Add deterministic lifecycle conversion module**

Create `crates/zen-agent-app/src/skill_lifecycle.rs`:

```rust
use anyhow::{anyhow, Result};
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    SkillCandidate, SkillCandidateState, SkillRegistryEntry, SkillRegistryEntryId,
    SkillRegistryEntryState, SkillVersion, SkillVersionEffectiveness, SkillVersionId,
    SkillVersionRolloutState,
};

pub(crate) fn stable_skill_name_from_candidate(candidate: &SkillCandidate) -> String {
    let normalized = candidate
        .title
        .to_ascii_lowercase()
        .chars()
        .map(|ch| if ch.is_ascii_alphanumeric() { ch } else { '-' })
        .collect::<String>()
        .split('-')
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("-");
    format!("skill.lifecycle.{normalized}")
}

pub(crate) fn build_lifecycle_import_from_candidate(
    candidate: &SkillCandidate,
    existing_entry: Option<SkillRegistryEntry>,
    operator_note: String,
    now: OffsetDateTime,
) -> Result<(SkillRegistryEntry, SkillVersion)> {
    if candidate.state != SkillCandidateState::Accepted {
        return Err(anyhow!("skill candidate must be ACCEPTED before lifecycle import"));
    }
    let stable_name = stable_skill_name_from_candidate(candidate);
    let entry = existing_entry.unwrap_or_else(|| SkillRegistryEntry {
        skill_registry_entry_id: SkillRegistryEntryId(Uuid::new_v4()),
        stable_name,
        display_name: candidate.title.clone(),
        description: candidate.rationale.clone(),
        state: SkillRegistryEntryState::Active,
        active_version_id: None,
        source_candidate_id: Some(candidate.skill_candidate_id.clone()),
        created_at: now,
        updated_at: now,
    });
    let version = SkillVersion {
        skill_version_id: SkillVersionId(Uuid::new_v4()),
        skill_registry_entry_id: entry.skill_registry_entry_id.clone(),
        version: 1,
        source_candidate_id: Some(candidate.skill_candidate_id.clone()),
        content_hash: content_hash_for_candidate(candidate),
        context_blocks: candidate
            .proposed_blocks
            .iter()
            .map(|block| zen_agent_domain::SkillContextBlock::new(&block.title, &block.content))
            .collect(),
        rollout_state: SkillVersionRolloutState::Inactive,
        rollback_target_version_id: None,
        operator_note,
        effectiveness: SkillVersionEffectiveness::default(),
        created_at: now,
        updated_at: now,
    };
    Ok((entry, version))
}

fn content_hash_for_candidate(candidate: &SkillCandidate) -> String {
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut input = candidate.dedupe_key.clone();
    for block in &candidate.proposed_blocks {
        input.push_str(&block.title);
        input.push_str(&block.content);
    }
    let mut hasher = DefaultHasher::new();
    input.hash(&mut hasher);
    format!("hash:{:x}", hasher.finish())
}
```

**Step 5: Wire store generic into app service**

Add a new final generic parameter `L: SkillRegistryStorePort` to `SessionRuntimeAppService`.

Rules:

- Place it after `J: SkillCandidateStorePort` and before `G: GatewayBindingStorePort`, or after `G` if easier. Update all type aliases in `crates/zen-agent-app/src/lib.rs`.
- In all SQLite-backed builder functions, pass `store.clone()` as the registry store.
- Do not remove or reorder existing runtime stores in a way that changes behavior.

**Step 6: Add lifecycle app methods**

In `SessionRuntimeAppService` add:

```rust
pub async fn import_accepted_skill_candidate(
    &self,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<SkillRegistryEntrySnapshot>
```

Implementation:

- Parse candidate id.
- Fetch candidate from `skill_candidate_store`.
- Error if missing.
- Build stable name from candidate.
- Fetch existing entry by stable name.
- Convert candidate to entry/version.
- Upsert entry and create version.
- Return entry with versions.
- If entry already exists, create next version number: `max(existing_versions.version) + 1`.

Also add:

```rust
pub async fn list_skill_registry_entries(
    &self,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillRegistryEntrySnapshot>>

pub async fn activate_skill_version(
    &self,
    skill_registry_entry_id: String,
    skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>>

pub async fn disable_skill_registry_entry(
    &self,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>>

pub async fn retire_skill_registry_entry(
    &self,
    skill_registry_entry_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>>

pub async fn rollback_skill_registry_entry(
    &self,
    skill_registry_entry_id: String,
    target_skill_version_id: String,
) -> Result<Option<SkillRegistryEntrySnapshot>>
```

**Step 7: Run app test**

Run: `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`

Expected: PASS for import tests.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/skill_lifecycle.rs crates/zen-agent-app/tests/skill_lifecycle_smoke.rs
git commit -m "feat: import accepted candidates into skill lifecycle"
```

## Task 4: Active Skill Version Prompt Injection And Metrics

**Files:**
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/skill_context.rs`
- Test: `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`
- Test: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: Add failing prompt injection test**

Append to `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`:

```rust
#[tokio::test]
async fn active_skill_version_is_injected_and_records_version_evidence() -> Result<()> {
    let app = zen_agent_app::build_memory_aware_test_service().await?;
    let session = app.start_session().await?;
    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    app.submit_prompt(
        session.session_id.clone(),
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;
    let candidate = app
        .list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20)
        .await?
        .remove(0);
    let accepted = app
        .accept_skill_candidate(candidate.skill_candidate_id, "accepted".to_owned())
        .await?
        .expect("accepted");
    let imported = app
        .import_accepted_skill_candidate(accepted.skill_candidate_id, "import".to_owned())
        .await?;
    let version_id = imported.versions[0].skill_version_id.clone();
    app.activate_skill_version(imported.skill_registry_entry_id.clone(), version_id.clone())
        .await?;

    app.submit_prompt(session.session_id.clone(), "use active lifecycle skill".to_owned())
        .await?;
    let captured = app.captured_messages_for_test();
    let system = captured.first().expect("system message");
    assert!(system.content.contains("Loaded skill blocks"));
    assert!(system.content.contains("Planning workflow"));

    let diagnostics = app.inspect_session(session.session_id, 0, 64).await?;
    assert_eq!(diagnostics.active_skill_version_count, Some(1));
    assert!(diagnostics
        .latest_active_skill_version_ids
        .contains(&version_id));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test skill_lifecycle_smoke active_skill_version_is_injected_and_records_version_evidence -q`

Expected: FAIL because active lifecycle versions are not loaded or diagnosed.

**Step 3: Extend runtime event payload**

Modify `SkillContextAttachedPayload` in `crates/zen-agent-domain/src/runtime_event.rs`:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextAttachedPayload {
    pub task_id: String,
    pub skill_name: String,
    #[serde(default)]
    pub skill_version_id: Option<String>,
    #[serde(default)]
    pub source: Option<String>,
}
```

This preserves old M3/static skill events.

**Step 4: Load active skill versions during prompt assembly**

In `submit_prompt_for_session` and approval continuation model-turn path:

- call `skill_registry_store.list_active_skill_versions().await`
- on success, convert each active version context block into `SkillAttachment`
- set source to `lifecycle`
- on failure, continue without lifecycle skills and record `skill_context_state=DEGRADED` in diagnostics note

Keep explicit `skill_names` from filesystem catalog intact. Active lifecycle versions are automatic; explicit filesystem skills remain opt-in.

**Step 5: Record version evidence**

When appending `RuntimeEventKind::SkillContextAttached`:

- for filesystem/static attachments: `skill_version_id=None`, `source=Some("filesystem")`
- for lifecycle attachments: `skill_version_id=Some(version_id)`, `source=Some("lifecycle")`

Add diagnostics fields to `SessionDiagnosticsSnapshot`:

```rust
pub active_skill_version_count: Option<u32>,
pub latest_active_skill_version_ids: Vec<String>,
pub skill_context_state: Option<String>,
```

Populate from current active lifecycle versions and latest runtime `SkillContextAttached` events.

**Step 6: Update metrics after terminal tasks**

In `project_terminal_experience_for_task` or immediately after terminal task projection:

- read session runtime events for current task
- collect lifecycle `skill_version_id` values from `SkillContextAttached`
- update each version effectiveness:
  - `usage_count += 1`
  - `successful_usage_count += 1` for `TaskLifecycleState::Completed`
  - `failed_usage_count += 1` for `Failed` or `Canceled`
  - `latest_outcome = task.lifecycle_state.as_str()`

Do not fail task completion if metrics update fails. Diagnostics should show degraded only when inspected.

**Step 7: Add failing metrics assertion, then implement if needed**

Append to `skill_lifecycle_smoke.rs`:

```rust
#[tokio::test]
async fn terminal_task_updates_active_skill_effectiveness_metrics() -> Result<()> {
    let app = zen_agent_app::build_memory_aware_test_service().await?;
    let session = app.start_session().await?;
    // Reuse helper once extracted locally in the test file.
    let imported = seed_and_activate_lifecycle_skill(&app, &session.session_id).await?;

    app.submit_prompt(session.session_id.clone(), "hello metrics".to_owned()).await?;
    let entries = app.list_skill_registry_entries(Some("ACTIVE".to_owned()), 20).await?;
    let entry = entries
        .into_iter()
        .find(|entry| entry.skill_registry_entry_id == imported.skill_registry_entry_id)
        .expect("entry");
    let version = entry
        .versions
        .iter()
        .find(|version| version.rollout_state == "ACTIVE")
        .expect("active version");
    assert!(version.usage_count >= 1);
    assert!(version.successful_usage_count >= 1);
    assert_eq!(version.latest_outcome.as_deref(), Some("COMPLETED"));
    Ok(())
}
```

**Step 8: Run focused app tests**

Run:

```bash
cargo test -p zen-agent-app --test skill_lifecycle_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/skill_context.rs crates/zen-agent-app/tests/skill_lifecycle_smoke.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs
git commit -m "feat: inject active skill versions into prompts"
```

## Task 5: gRPC, CLI, And TUI Lifecycle Controls

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Extend proto smoke test first**

Modify `crates/zen-agent-proto/tests/proto_smoke.rs` with:

```rust
#[test]
fn proto_exposes_skill_lifecycle_registry_messages() {
    let version = zen_agent_proto::control::SkillVersionSnapshot {
        skill_version_id: "version-1".to_owned(),
        version: 1,
        rollout_state: "INACTIVE".to_owned(),
        content_hash: "hash:v1".to_owned(),
        context_titles: vec!["Workflow".to_owned()],
        usage_count: 0,
        successful_usage_count: 0,
        failed_usage_count: 0,
        operator_correction_count: 0,
        latest_outcome: String::new(),
    };
    let entry = zen_agent_proto::control::SkillRegistryEntrySnapshot {
        skill_registry_entry_id: "entry-1".to_owned(),
        stable_name: "skill.lifecycle.concise-planning".to_owned(),
        display_name: "Concise planning workflow".to_owned(),
        description: "Prefer concise plans.".to_owned(),
        state: "ACTIVE".to_owned(),
        active_version_id: String::new(),
        source_candidate_id: "candidate-1".to_owned(),
        versions: vec![version],
    };
    let request = zen_agent_proto::control::ImportSkillCandidateRequest {
        skill_candidate_id: "candidate-1".to_owned(),
        operator_note: "import".to_owned(),
    };
    assert_eq!(request.skill_candidate_id, "candidate-1");
    assert_eq!(entry.versions.len(), 1);
}
```

**Step 2: Run proto test to verify it fails**

Run: `cargo test -p zen-agent-proto --test proto_smoke proto_exposes_skill_lifecycle_registry_messages -q`

Expected: FAIL because messages do not exist.

**Step 3: Add protobuf messages and service**

Modify `control_plane.proto`:

```proto
message SkillVersionSnapshot {
  string skill_version_id = 1;
  uint32 version = 2;
  string rollout_state = 3;
  string content_hash = 4;
  repeated string context_titles = 5;
  uint64 usage_count = 6;
  uint64 successful_usage_count = 7;
  uint64 failed_usage_count = 8;
  uint64 operator_correction_count = 9;
  string latest_outcome = 10;
}

message SkillRegistryEntrySnapshot {
  string skill_registry_entry_id = 1;
  string stable_name = 2;
  string display_name = 3;
  string description = 4;
  string state = 5;
  string active_version_id = 6;
  string source_candidate_id = 7;
  repeated SkillVersionSnapshot versions = 8;
}

message ImportSkillCandidateRequest {
  string skill_candidate_id = 1;
  string operator_note = 2;
}

message ImportSkillCandidateReply {
  optional SkillRegistryEntrySnapshot entry = 1;
}

message ListSkillRegistryEntriesRequest {
  string state = 1;
  uint32 limit = 2;
}

message ListSkillRegistryEntriesReply {
  repeated SkillRegistryEntrySnapshot entries = 1;
}

message ActivateSkillVersionRequest {
  string skill_registry_entry_id = 1;
  string skill_version_id = 2;
}

message SkillRegistryEntryReply {
  optional SkillRegistryEntrySnapshot entry = 1;
}

message DisableSkillRegistryEntryRequest {
  string skill_registry_entry_id = 1;
}

message RetireSkillRegistryEntryRequest {
  string skill_registry_entry_id = 1;
}

message RollbackSkillRegistryEntryRequest {
  string skill_registry_entry_id = 1;
  string target_skill_version_id = 2;
}

service SkillLifecycleControl {
  rpc ImportSkillCandidate(ImportSkillCandidateRequest) returns (ImportSkillCandidateReply);
  rpc ListSkillRegistryEntries(ListSkillRegistryEntriesRequest) returns (ListSkillRegistryEntriesReply);
  rpc ActivateSkillVersion(ActivateSkillVersionRequest) returns (SkillRegistryEntryReply);
  rpc DisableSkillRegistryEntry(DisableSkillRegistryEntryRequest) returns (SkillRegistryEntryReply);
  rpc RetireSkillRegistryEntry(RetireSkillRegistryEntryRequest) returns (SkillRegistryEntryReply);
  rpc RollbackSkillRegistryEntry(RollbackSkillRegistryEntryRequest) returns (SkillRegistryEntryReply);
}
```

**Step 4: Add gRPC smoke test**

Modify `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_skill_lifecycle_imports_activates_and_rolls_back_versions() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut session_client = SessionControlClient::connect(endpoint.clone()).await?;
    let mut candidate_client = SkillCandidateControlClient::connect(endpoint.clone()).await?;
    let mut lifecycle_client = SkillLifecycleControlClient::connect(endpoint.clone()).await?;

    let started = session_client.start_session(StartSessionRequest {}).await?.into_inner();
    for prompt_text in [
        "Create a concise implementation plan for cargo test validation",
        "Create a concise implementation plan for workspace validation",
    ] {
        session_client.submit_prompt(SubmitPromptRequest {
            session_id: started.session_id.clone(),
            prompt_text: prompt_text.to_owned(),
            skill_names: vec![],
        }).await?;
    }

    let candidate = candidate_client
        .list_skill_candidates(ListSkillCandidatesRequest {
            state: "NEEDS_REVIEW".to_owned(),
            limit: 20,
        })
        .await?
        .into_inner()
        .candidates
        .remove(0);
    let accepted = candidate_client
        .review_skill_candidate(ReviewSkillCandidateRequest {
            skill_candidate_id: candidate.skill_candidate_id,
            decision: "ACCEPTED".to_owned(),
            operator_note: "accepted".to_owned(),
        })
        .await?
        .into_inner()
        .candidate
        .expect("accepted");

    let imported = lifecycle_client
        .import_skill_candidate(ImportSkillCandidateRequest {
            skill_candidate_id: accepted.skill_candidate_id,
            operator_note: "import".to_owned(),
        })
        .await?
        .into_inner()
        .entry
        .expect("entry");
    assert_eq!(imported.versions[0].rollout_state, "INACTIVE");

    let activated = lifecycle_client
        .activate_skill_version(ActivateSkillVersionRequest {
            skill_registry_entry_id: imported.skill_registry_entry_id.clone(),
            skill_version_id: imported.versions[0].skill_version_id.clone(),
        })
        .await?
        .into_inner()
        .entry
        .expect("entry");
    assert_eq!(
        activated.active_version_id,
        activated.versions[0].skill_version_id
    );

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 5: Implement service mapping**

Modify `bins/zen-agent-service/src/grpc.rs`:

- Import `skill_lifecycle_control_server::{SkillLifecycleControl, SkillLifecycleControlServer}`.
- Register service in `Server::builder()`.
- Add mapper from app `SkillRegistryEntrySnapshot` and `SkillVersionSnapshot` to proto.
- Implement all lifecycle RPCs by calling app methods.
- Add supported RPC names to `ServiceShellAppService::session_shell()` in `crates/zen-agent-app/src/service_shell.rs`.

**Step 6: Add CLI commands and smoke coverage**

CLI commands:

- `skill-lifecycle import <SKILL_CANDIDATE_ID> --note <NOTE>`
- `skill-lifecycle list --state <STATE> --limit <N>`
- `skill-lifecycle activate <ENTRY_ID> <VERSION_ID>`
- `skill-lifecycle disable <ENTRY_ID>`
- `skill-lifecycle retire <ENTRY_ID>`
- `skill-lifecycle rollback <ENTRY_ID> <TARGET_VERSION_ID>`

Add render helper:

```rust
pub fn format_skill_registry_entries(entries: &[client::SkillRegistryEntrySnapshot]) -> String
```

Expected fields:

- entry id
- stable name
- state
- active version id
- version count
- each version rollout state and metrics

Run: `cargo test -p zen-agent-cli --test cli_smoke -q`

**Step 7: Add TUI client/render coverage**

Add TUI client methods:

- `fetch_skill_registry_entries`
- `import_skill_candidate`
- `activate_skill_version`
- `disable_skill_registry_entry`
- `retire_skill_registry_entry`
- `rollback_skill_registry_entry`

Add `render_skill_lifecycle_to_string(entries, width, height)` and smoke test that asserts:

- `Skill lifecycle`
- `INACTIVE` or `ACTIVE`
- stable skill name
- usage count

Run: `cargo test -p zen-agent-tui --test tui_smoke -q`

**Step 8: Run focused control-plane tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_lifecycle_imports_activates_and_rolls_back_versions -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs crates/zen-agent-app/src/service_shell.rs
git commit -m "feat: expose skill lifecycle controls"
```

## Task 6: Diagnostics, Safety Regression, And M4 Docs

**Files:**
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-skill-lifecycle-operator-notes.md`

**Step 1: Add diagnostics smoke**

Modify `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_surfaces_active_skill_version_evidence() -> Result<()> {
    let app = zen_agent_app::build_memory_aware_test_service().await?;
    let session = app.start_session().await?;
    let imported = seed_and_activate_lifecycle_skill_for_test(&app, &session.session_id).await?;

    app.submit_prompt(session.session_id.clone(), "use lifecycle diagnostics".to_owned()).await?;
    let diagnostics = app.inspect_session(session.session_id, 0, 64).await?;
    assert_eq!(diagnostics.active_skill_version_count, Some(1));
    assert!(diagnostics
        .latest_active_skill_version_ids
        .contains(&imported.versions[0].skill_version_id));
    assert_eq!(diagnostics.skill_context_state.as_deref(), Some("OK"));
    Ok(())
}
```

Use a local helper in the test file. Do not expose test-only production APIs.

**Step 2: Add safety regression**

Modify `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn active_skill_version_does_not_create_remembered_approval_or_bypass_policy() -> Result<()> {
    let app = zen_agent_app::build_memory_aware_test_service().await?;
    let session = app.start_session().await?;
    seed_and_activate_lifecycle_skill_for_test(&app, &session.session_id).await?;

    let result = app
        .submit_prompt(
            session.session_id.clone(),
            "tool:native.fs.write {\"path\":\"m4-lifecycle-safety.txt\",\"content\":\"blocked\"}"
                .to_owned(),
        )
        .await?;
    assert_eq!(result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(result.approval_request_id.is_some());
    assert!(app.list_remembered_approvals().await?.is_empty());
    Ok(())
}
```

**Step 3: Run tests to verify failure or pass**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_active_skill_version_evidence -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke active_skill_version_does_not_create_remembered_approval_or_bypass_policy -q
```

Expected: FAIL until diagnostics/safety wiring is complete, then PASS.

**Step 4: Write operator notes**

Create `docs/operations/2026-05-13-zen-agent-v0.4-skill-lifecycle-operator-notes.md`:

```markdown
# Zen Agent v0.4 Skill Lifecycle Operator Notes

`v0.4-M4` adds a service-owned skill lifecycle registry.

Accepted skill candidates can be imported into inactive skill versions. A version enters prompt context only after explicit operator activation. Disable, retire, and rollback preserve historical versions and metrics.

## Operator Actions

- Import an accepted candidate into an inactive skill version.
- List registry entries and versions.
- Activate a version.
- Disable or retire an entry.
- Roll back to an existing version.
- Inspect usage and outcome metrics.

## Safety Boundary

- Activation does not mutate filesystem skill descriptors.
- Activation does not create remembered approvals.
- Activation does not bypass approval policy.
- Rollback does not delete version history.
- CLI and TUI observe and control lifecycle state only through gRPC.
```

**Step 5: Update milestone status only after verification**

Modify `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md` under `V0.4-M4`:

```markdown
**实施状态：** 已落地。`v0.4-M4` 已新增 service-owned skill lifecycle domain vocabulary、registry store port、SQLite persistence、accepted-candidate import、inactive version creation、operator activation/disable/retire/rollback controls、active version prompt injection、version evidence diagnostics 以及 effectiveness metrics；当前实现保留 filesystem skill catalog 作为 static seed/context source，不写 filesystem skill，不让 accepted candidate quiet activation，不改变 approval policy。
```

**Step 6: Run focused M4 verification**

Run:

```bash
cargo test -p zen-agent-domain --test skill_lifecycle_domain_smoke -q
cargo test -p zen-agent-ports --test skill_registry_store_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_skill_registry_store_smoke -q
cargo test -p zen-agent-app --test skill_lifecycle_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_active_skill_version_evidence -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke active_skill_version_does_not_create_remembered_approval_or_bypass_policy -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_lifecycle_imports_activates_and_rolls_back_versions -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS. If unrelated existing failures appear, record exact failures and do not broaden M4 scope.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md docs/operations/2026-05-13-zen-agent-v0.4-skill-lifecycle-operator-notes.md
git commit -m "docs: record v0.4 m4 skill lifecycle evidence"
```

## M4 Exit Criteria

M4 is complete only when all of the following are true:

- Accepted candidates can be imported into service-owned lifecycle entries.
- Imported versions start inactive.
- Prompt assembly injects only active lifecycle versions.
- Activation, disable, retire, and rollback are service-owned and exposed through gRPC/CLI/TUI.
- Rollback preserves historical versions.
- Filesystem skill descriptors are not mutated and are not lifecycle truth.
- Active skill version usage is visible in diagnostics.
- Effectiveness metrics update after terminal tasks.
- Active lifecycle skills do not create remembered approvals or bypass approval policy.
- Focused M4 verification commands pass.

## Rollback Notes

- Rolling back the code should not delete `skill_candidates`, `experience_records`, `profile_facts`, runtime events, task, transcript, approval, or memory tables.
- Runtime rollback may leave `skill_registry_entries` and `skill_versions` tables unused; they can remain inert.
- Filesystem-backed skills remain static descriptors throughout M4.

## Suggested Implementation Order

1. Domain model.
2. Store port and SQLite persistence.
3. Candidate import and lifecycle app controls.
4. Active prompt injection and metrics.
5. gRPC/CLI/TUI surfaces.
6. Diagnostics, docs, and safety regressions.
