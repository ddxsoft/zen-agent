# V0.4-M3 Skill Candidate Pipeline Operator Review Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Build a service-owned skill candidate pipeline that proposes reusable skill candidates from persisted experience/profile evidence and exposes an operator review queue without activating or mutating skills.

**Architecture:** Add a new `SkillCandidate` domain model, a `SkillCandidateStorePort`, and SQLite-backed persistence beside the already implemented M1 `experience_records` and M2 `profile_facts` stores. The app layer derives candidates deterministically after terminal task learning/profile projection, dedupes by stable key, and exposes list/inspect/accept/reject/archive through `SessionRuntimeAppService`, gRPC, CLI, and TUI as thin clients.

**Tech Stack:** Rust workspace, async traits, `sqlx` SQLite, `tonic` gRPC/protobuf, existing CLI/TUI smoke tests, TDD with focused `cargo test -p ... --test ... -q` commands.

## Source Context

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m1-learning-event-schema-experience-record-projection-implementation-plan.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m2-user-profile-substrate-stable-update-rules-implementation-plan.md`
- Current M2 code:
  - `crates/zen-agent-domain/src/learning.rs`
  - `crates/zen-agent-domain/src/profile.rs`
  - `crates/zen-agent-ports/src/learning_store.rs`
  - `crates/zen-agent-ports/src/profile_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/learning_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/profile_store.rs`
  - `crates/zen-agent-app/src/learning_projection.rs`
  - `crates/zen-agent-app/src/profile_projection.rs`
  - `crates/zen-agent-app/src/session_runtime.rs`
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`

## Current Baseline

- `v0.4-M1` is implemented: terminal task learning projection writes service-owned `ExperienceRecord` rows into SQLite and exposes latest experience diagnostics.
- `v0.4-M2` is implemented: profile facts are derived from experience records, stored separately from runtime memory, injected into prompt context only as explainable context, and controllable through gRPC/CLI/TUI.
- Existing `SkillDescriptor` in `crates/zen-agent-domain/src/extensions.rs` remains a static prompt context descriptor. It is not a candidate queue, registry, version, or lifecycle truth.
- `SessionRuntimeAppService` currently owns stores for experience and profile as final generic parameters `H` and `I`; M3 should add a candidate store next to those, not inside the filesystem skill catalog.

## M3 Scope

In scope:

- Domain vocabulary for skill candidate identity, state, source links, review decisions, risk labels, confidence, dedupe key, and proposed content blocks.
- SQLite persistence and store port for creating, merging, listing, inspecting, and reviewing candidates.
- Deterministic candidate generation from repeated successful experiences, active profile facts, approval-denied/risk patterns, and operator-correction learning signals.
- Operator review queue states: `PROPOSED`, `NEEDS_REVIEW`, `ACCEPTED`, `REJECTED`, `ARCHIVED`.
- gRPC/CLI/TUI thin-client surfaces for list, inspect, accept, reject, and archive.
- Diagnostics evidence explaining source experience ids, profile fact ids, confidence, dedupe key, risk label, and review state.

Out of scope:

- No activation of accepted candidates.
- No skill lifecycle registry, versioning, rollback, or effectiveness metrics. That is `v0.4-M4`.
- No filesystem skill mutation or generated skill file writes.
- No approval policy relaxation from candidate acceptance.
- No MCP, ACP, browser, voice, persistent shell, multi-channel ingress, or provider/router expansion.

## Candidate Rules

Use deterministic rules for M3. Do not call an LLM to generate candidates.

- Repeated successful task pattern:
  - At least two `ExperienceRecord` values with `outcome=SUCCEEDED`.
  - Source summaries share the same normalized token pattern bucket.
  - Candidate state starts as `NEEDS_REVIEW`.
  - Risk label is `LOW`.
- Active profile-backed preference:
  - An active `ProfileFactKind::Preference` or `ProfileFactKind::Workspace` can enrich title/content/rationale.
  - Profile facts are supporting evidence only; they do not create candidates without at least one source experience.
- Risk or approval-denied pattern:
  - Any source with `ApprovalDenied`, `ToolFailed`, or `ProviderFailed` sets risk label to `MEDIUM` or `HIGH`.
  - Risk candidates remain review-only and cannot affect approval policy.
- Operator correction:
  - `LearningSignalKind::OperatorCorrection` can propose a candidate, but state must be `PROPOSED` unless backed by a second source.
- Dedupe:
  - Stable key format: `skill-candidate:{kind}:{normalized-pattern}:{risk-label}`.
  - Existing `PROPOSED` or `NEEDS_REVIEW` candidates with the same key are merged by appending unique source links and updating confidence.
  - `ACCEPTED`, `REJECTED`, and `ARCHIVED` candidates are not silently reopened.

## Task 1: Skill Candidate Domain Model

**Files:**
- Create: `crates/zen-agent-domain/src/skill_candidate.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Test: `crates/zen-agent-domain/tests/skill_candidate_domain_smoke.rs`

**Step 1: Write the failing domain smoke test**

Create `crates/zen-agent-domain/tests/skill_candidate_domain_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceRecordId, ProfileFactId, SkillCandidate, SkillCandidateContentBlock,
    SkillCandidateId, SkillCandidateReviewDecision, SkillCandidateRiskLabel,
    SkillCandidateSourceLink, SkillCandidateSourceKind, SkillCandidateState,
};

#[test]
fn skill_candidate_validates_review_queue_contract() {
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:concise-plan:LOW".to_owned(),
        title: "Concise implementation plan workflow".to_owned(),
        rationale: "Repeated successful tasks asked for concise implementation plans.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Planning style".to_owned(),
            content: "Prefer concise task-by-task implementation plans with focused validation.".to_owned(),
        }],
        source_links: vec![
            SkillCandidateSourceLink::experience(ExperienceRecordId(Uuid::new_v4())),
            SkillCandidateSourceLink::profile_fact(ProfileFactId(Uuid::new_v4())),
        ],
        risk_label: SkillCandidateRiskLabel::Low,
        state: SkillCandidateState::NeedsReview,
        confidence: 75,
        review_decision: None,
        created_at: now,
        updated_at: now,
    };

    candidate.validate().expect("candidate should be valid");
    assert_eq!(candidate.state.as_str(), "NEEDS_REVIEW");
    assert_eq!(candidate.risk_label.as_str(), "LOW");
    assert!(candidate
        .source_links
        .iter()
        .any(|source| source.source_kind == SkillCandidateSourceKind::ExperienceRecord));
}

#[test]
fn accepted_candidate_requires_operator_decision() {
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:approval-risk:HIGH".to_owned(),
        title: "Approval risk checklist".to_owned(),
        rationale: "Operator denied a similar action before.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Review gate".to_owned(),
            content: "Ask for explicit operator review before repeating denied actions.".to_owned(),
        }],
        source_links: vec![SkillCandidateSourceLink::experience(ExperienceRecordId(Uuid::new_v4()))],
        risk_label: SkillCandidateRiskLabel::High,
        state: SkillCandidateState::Accepted,
        confidence: 80,
        review_decision: Some(SkillCandidateReviewDecision {
            decision: "ACCEPTED".to_owned(),
            operator_note: "Reusable as review guidance only.".to_owned(),
            decided_at: now,
        }),
        created_at: now,
        updated_at: now,
    };

    candidate.validate().expect("accepted candidate should carry review decision");
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-domain --test skill_candidate_domain_smoke -q`

Expected: FAIL because `skill_candidate` domain types do not exist.

**Step 3: Implement the domain model**

Create `crates/zen-agent-domain/src/skill_candidate.rs` with:

```rust
use anyhow::{anyhow, Result};
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

use crate::{ExperienceRecordId, ProfileFactId};

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct SkillCandidateId(pub Uuid);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateState {
    Proposed,
    NeedsReview,
    Accepted,
    Rejected,
    Archived,
}
```

Implement `as_str()` returning `PROPOSED`, `NEEDS_REVIEW`, `ACCEPTED`, `REJECTED`, `ARCHIVED`.

Add:

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateRiskLabel {
    Low,
    Medium,
    High,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SkillCandidateSourceKind {
    ExperienceRecord,
    ProfileFact,
    ApprovalPattern,
    OperatorCorrection,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateSourceLink {
    pub source_kind: SkillCandidateSourceKind,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateContentBlock {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidateReviewDecision {
    pub decision: String,
    pub operator_note: String,
    pub decided_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillCandidate {
    pub skill_candidate_id: SkillCandidateId,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlock>,
    pub source_links: Vec<SkillCandidateSourceLink>,
    pub risk_label: SkillCandidateRiskLabel,
    pub state: SkillCandidateState,
    pub confidence: u8,
    pub review_decision: Option<SkillCandidateReviewDecision>,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}
```

Add helper constructors:

```rust
impl SkillCandidateSourceLink {
    pub fn experience(id: ExperienceRecordId) -> Self {
        Self {
            source_kind: SkillCandidateSourceKind::ExperienceRecord,
            source_id: id.0.to_string(),
        }
    }

    pub fn profile_fact(id: ProfileFactId) -> Self {
        Self {
            source_kind: SkillCandidateSourceKind::ProfileFact,
            source_id: id.0.to_string(),
        }
    }
}
```

Validation rules:

- `dedupe_key`, `title`, `rationale`, and every proposed block title/content must be non-empty after trim.
- `proposed_blocks` and `source_links` must not be empty.
- `confidence <= 100`.
- `Accepted` and `Rejected` require `review_decision`.
- `Proposed`, `NeedsReview`, and `Archived` must not require `review_decision`.

**Step 4: Export the model**

Modify `crates/zen-agent-domain/src/lib.rs`:

```rust
mod skill_candidate;
pub use skill_candidate::{
    SkillCandidate, SkillCandidateContentBlock, SkillCandidateId,
    SkillCandidateReviewDecision, SkillCandidateRiskLabel, SkillCandidateSourceKind,
    SkillCandidateSourceLink, SkillCandidateState,
};
```

**Step 5: Run test to verify it passes**

Run: `cargo test -p zen-agent-domain --test skill_candidate_domain_smoke -q`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/skill_candidate.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/skill_candidate_domain_smoke.rs
git commit -m "feat: add skill candidate domain model"
```

## Task 2: Store Port And SQLite Persistence

**Files:**
- Create: `crates/zen-agent-ports/src/skill_candidate_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/skill_candidate_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Test: `crates/zen-agent-ports/tests/skill_candidate_store_ports_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_skill_candidate_store_smoke.rs`

**Step 1: Write the failing port smoke test**

Create `crates/zen-agent-ports/tests/skill_candidate_store_ports_smoke.rs`:

```rust
use async_trait::async_trait;
use zen_agent_domain::{SkillCandidate, SkillCandidateId, SkillCandidateState};
use zen_agent_ports::SkillCandidateStorePort;

#[derive(Clone)]
struct CompileOnlyCandidateStore;

#[async_trait]
impl SkillCandidateStorePort for CompileOnlyCandidateStore {
    async fn upsert_skill_candidate(&self, candidate: SkillCandidate) -> anyhow::Result<SkillCandidate> {
        Ok(candidate)
    }

    async fn get_skill_candidate(&self, _id: &SkillCandidateId) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }

    async fn get_skill_candidate_by_dedupe_key(&self, _dedupe_key: &str) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }

    async fn list_skill_candidates(
        &self,
        _state: Option<SkillCandidateState>,
        _limit: usize,
    ) -> anyhow::Result<Vec<SkillCandidate>> {
        Ok(Vec::new())
    }

    async fn review_skill_candidate(
        &self,
        _id: &SkillCandidateId,
        _state: SkillCandidateState,
        _operator_note: String,
    ) -> anyhow::Result<Option<SkillCandidate>> {
        Ok(None)
    }
}

#[test]
fn skill_candidate_store_port_is_object_safe_enough_for_runtime() {
    fn assert_port<T: SkillCandidateStorePort + Send + Sync>() {}
    assert_port::<CompileOnlyCandidateStore>();
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-ports --test skill_candidate_store_ports_smoke -q`

Expected: FAIL because `SkillCandidateStorePort` is missing.

**Step 3: Add the port**

Create `crates/zen-agent-ports/src/skill_candidate_store.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{SkillCandidate, SkillCandidateId, SkillCandidateState};

#[async_trait]
pub trait SkillCandidateStorePort: Send + Sync {
    async fn upsert_skill_candidate(&self, candidate: SkillCandidate) -> Result<SkillCandidate>;
    async fn get_skill_candidate(&self, id: &SkillCandidateId) -> Result<Option<SkillCandidate>>;
    async fn get_skill_candidate_by_dedupe_key(&self, dedupe_key: &str) -> Result<Option<SkillCandidate>>;
    async fn list_skill_candidates(
        &self,
        state: Option<SkillCandidateState>,
        limit: usize,
    ) -> Result<Vec<SkillCandidate>>;
    async fn review_skill_candidate(
        &self,
        id: &SkillCandidateId,
        state: SkillCandidateState,
        operator_note: String,
    ) -> Result<Option<SkillCandidate>>;
}
```

Modify `crates/zen-agent-ports/src/lib.rs`:

```rust
mod skill_candidate_store;
pub use skill_candidate_store::SkillCandidateStorePort;
```

**Step 4: Write failing SQLite store smoke test**

Create `crates/zen-agent-adapters/tests/sqlite_skill_candidate_store_smoke.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::{
    ExperienceRecordId, SkillCandidate, SkillCandidateContentBlock, SkillCandidateId,
    SkillCandidateRiskLabel, SkillCandidateSourceLink, SkillCandidateState,
};
use zen_agent_ports::SkillCandidateStorePort;

fn sqlite_url(prefix: &str) -> String {
    let path = std::env::temp_dir().join(format!("{prefix}-{}.sqlite3", Uuid::new_v4()));
    format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"))
}

#[tokio::test]
async fn sqlite_skill_candidate_store_upserts_lists_and_reviews_candidate() {
    let store = SqliteRuntimeStateStore::connect(&sqlite_url("zen-agent-skill-candidate")).await.unwrap();
    let now = OffsetDateTime::now_utc();
    let candidate = SkillCandidate {
        skill_candidate_id: SkillCandidateId(Uuid::new_v4()),
        dedupe_key: "skill-candidate:task_pattern:concise-plan:LOW".to_owned(),
        title: "Concise plan workflow".to_owned(),
        rationale: "Repeated successful concise plan tasks.".to_owned(),
        proposed_blocks: vec![SkillCandidateContentBlock {
            title: "Workflow".to_owned(),
            content: "Write focused implementation plans with verification commands.".to_owned(),
        }],
        source_links: vec![SkillCandidateSourceLink::experience(ExperienceRecordId(Uuid::new_v4()))],
        risk_label: SkillCandidateRiskLabel::Low,
        state: SkillCandidateState::NeedsReview,
        confidence: 75,
        review_decision: None,
        created_at: now,
        updated_at: now,
    };

    let inserted = store.upsert_skill_candidate(candidate.clone()).await.unwrap();
    assert_eq!(inserted.dedupe_key, candidate.dedupe_key);

    let by_key = store
        .get_skill_candidate_by_dedupe_key(&candidate.dedupe_key)
        .await
        .unwrap()
        .expect("candidate by key");
    assert_eq!(by_key.skill_candidate_id, candidate.skill_candidate_id);

    let queued = store
        .list_skill_candidates(Some(SkillCandidateState::NeedsReview), 20)
        .await
        .unwrap();
    assert_eq!(queued.len(), 1);

    let accepted = store
        .review_skill_candidate(
            &candidate.skill_candidate_id,
            SkillCandidateState::Accepted,
            "Looks reusable; keep inactive until M4 lifecycle.".to_owned(),
        )
        .await
        .unwrap()
        .expect("accepted candidate");
    assert_eq!(accepted.state, SkillCandidateState::Accepted);
    assert!(accepted.review_decision.is_some());
}
```

**Step 5: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test sqlite_skill_candidate_store_smoke -q`

Expected: FAIL because schema and implementation are missing.

**Step 6: Add SQLite table and implementation**

Modify `crates/zen-agent-adapters/src/sqlite/schema.rs` with:

```sql
CREATE TABLE IF NOT EXISTS skill_candidates (
    skill_candidate_id TEXT PRIMARY KEY,
    dedupe_key TEXT NOT NULL UNIQUE,
    title TEXT NOT NULL,
    rationale TEXT NOT NULL,
    proposed_blocks_json TEXT NOT NULL,
    source_links_json TEXT NOT NULL,
    risk_label TEXT NOT NULL,
    state TEXT NOT NULL,
    confidence INTEGER NOT NULL,
    review_decision_json TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    CHECK (risk_label IN ('LOW', 'MEDIUM', 'HIGH')),
    CHECK (state IN ('PROPOSED', 'NEEDS_REVIEW', 'ACCEPTED', 'REJECTED', 'ARCHIVED')),
    CHECK (confidence >= 0 AND confidence <= 100)
);

CREATE INDEX IF NOT EXISTS idx_skill_candidates_state_updated
ON skill_candidates(state, updated_at DESC, skill_candidate_id DESC);

CREATE INDEX IF NOT EXISTS idx_skill_candidates_risk_state_updated
ON skill_candidates(risk_label, state, updated_at DESC, skill_candidate_id DESC);
```

Create `crates/zen-agent-adapters/src/sqlite/skill_candidate_store.rs`. Mirror the JSON serialization and timestamp parsing style from `profile_store.rs` and `learning_store.rs`.

Implementation details:

- Store `proposed_blocks` and `source_links` as JSON arrays.
- Store `review_decision` as nullable JSON.
- Parse enum strings with private helpers:
  - `LOW`, `MEDIUM`, `HIGH`
  - `PROPOSED`, `NEEDS_REVIEW`, `ACCEPTED`, `REJECTED`, `ARCHIVED`
- `upsert_skill_candidate` must validate before write.
- `review_skill_candidate` only accepts `Accepted`, `Rejected`, or `Archived`; return an error for `Proposed` or `NeedsReview`.
- `review_skill_candidate` must not delete or alter `source_links` or `proposed_blocks`.

Modify `crates/zen-agent-adapters/src/sqlite/mod.rs`:

```rust
mod skill_candidate_store;
```

Implement `SkillCandidateStorePort for SqliteRuntimeStateStore`.

**Step 7: Run focused store tests**

Run:

```bash
cargo test -p zen-agent-ports --test skill_candidate_store_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_skill_candidate_store_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-ports/src/skill_candidate_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/skill_candidate_store_ports_smoke.rs crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/src/sqlite/skill_candidate_store.rs crates/zen-agent-adapters/tests/sqlite_skill_candidate_store_smoke.rs
git commit -m "feat: persist skill candidate review queue"
```

## Task 3: Candidate Generation And Merge Pipeline

**Files:**
- Create: `crates/zen-agent-app/src/skill_candidate_pipeline.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Test: `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs`

**Step 1: Write failing pipeline tests**

Create `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs`:

```rust
use zen_agent_app::build_sqlite_backed_app_service;

#[tokio::test]
async fn repeated_successful_experiences_create_needs_review_skill_candidate() {
    let app = build_sqlite_backed_app_service().await.unwrap();
    let session = app.start_session().await.unwrap();

    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for cargo test validation".to_owned())
        .await
        .unwrap();
    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for workspace validation".to_owned())
        .await
        .unwrap();

    let candidates = app.list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20).await.unwrap();
    assert_eq!(candidates.len(), 1);
    let candidate = &candidates[0];
    assert_eq!(candidate.state, "NEEDS_REVIEW");
    assert_eq!(candidate.risk_label, "LOW");
    assert!(candidate.confidence >= 70);
    assert!(candidate.source_links.iter().filter(|s| s.source_kind == "EXPERIENCE_RECORD").count() >= 2);
}

#[tokio::test]
async fn approval_denied_candidate_is_high_risk_and_review_only() {
    let app = build_sqlite_backed_app_service().await.unwrap();
    let session = app.start_session().await.unwrap();
    let result = app
        .submit_prompt(
            session.session_id.clone(),
            "write a file that requires approval so operator can deny it".to_owned(),
        )
        .await
        .unwrap();
    let approval_id = result.approval_request_id.expect("approval request");
    app.respond_approval_with_options(
        approval_id,
        "DENIED".to_owned(),
        "Do not write that file".to_owned(),
        zen_agent_app::RespondApprovalOptions {
            remember_for_profile: false,
        },
    )
    .await
    .unwrap();

    let candidates = app.list_skill_candidates(None, 20).await.unwrap();
    assert!(candidates.iter().any(|candidate| {
        candidate.risk_label == "HIGH" && matches!(candidate.state.as_str(), "PROPOSED" | "NEEDS_REVIEW")
    }));
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q`

Expected: FAIL because app snapshots and candidate pipeline APIs do not exist.

**Step 3: Add app snapshots and parser helpers**

Modify `crates/zen-agent-app/src/session_runtime.rs` near profile snapshots:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSourceSnapshot {
    pub source_kind: String,
    pub source_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateSnapshot {
    pub skill_candidate_id: String,
    pub dedupe_key: String,
    pub title: String,
    pub rationale: String,
    pub proposed_blocks: Vec<SkillCandidateContentBlockSnapshot>,
    pub source_links: Vec<SkillCandidateSourceSnapshot>,
    pub risk_label: String,
    pub state: String,
    pub confidence: u8,
    pub review_decision: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCandidateContentBlockSnapshot {
    pub title: String,
    pub content: String,
}
```

Export snapshots in `crates/zen-agent-app/src/lib.rs`.

**Step 4: Add deterministic pipeline module**

Create `crates/zen-agent-app/src/skill_candidate_pipeline.rs`:

```rust
use time::OffsetDateTime;
use uuid::Uuid;
use zen_agent_domain::{
    ExperienceOutcome, ExperienceRecord, LearningSignalKind, ProfileFact,
    ProfileFactKind, ProfileFactState, SkillCandidate, SkillCandidateContentBlock,
    SkillCandidateId, SkillCandidateRiskLabel, SkillCandidateSourceLink, SkillCandidateState,
};

pub(crate) fn derive_skill_candidate_update(
    existing: Option<SkillCandidate>,
    recent_experiences: &[ExperienceRecord],
    active_profile_facts: &[ProfileFact],
    now: OffsetDateTime,
) -> Option<SkillCandidate> {
    let successful = recent_experiences
        .iter()
        .filter(|record| record.outcome == ExperienceOutcome::Succeeded)
        .collect::<Vec<_>>();
    let has_denied_or_failed = recent_experiences.iter().any(|record| {
        record.signals.iter().any(|signal| {
            matches!(
                signal.kind,
                LearningSignalKind::ApprovalDenied
                    | LearningSignalKind::ToolFailed
                    | LearningSignalKind::ProviderFailed
            )
        })
    });

    let (dedupe_key, title, rationale, risk_label, state, confidence) = if has_denied_or_failed {
        (
            "skill-candidate:risk_pattern:approval-or-failure:HIGH".to_owned(),
            "Approval and failure review checklist".to_owned(),
            "Recent experience includes approval denial or execution failure.".to_owned(),
            SkillCandidateRiskLabel::High,
            SkillCandidateState::Proposed,
            60,
        )
    } else if successful.len() >= 2 {
        (
            "skill-candidate:task_pattern:concise-plan-validation:LOW".to_owned(),
            "Concise implementation planning workflow".to_owned(),
            "Repeated successful experiences ask for concise implementation plans and validation.".to_owned(),
            SkillCandidateRiskLabel::Low,
            SkillCandidateState::NeedsReview,
            75,
        )
    } else {
        return None;
    };

    let mut source_links = recent_experiences
        .iter()
        .map(|record| SkillCandidateSourceLink::experience(record.experience_id.clone()))
        .collect::<Vec<_>>();
    source_links.extend(
        active_profile_facts
            .iter()
            .filter(|fact| {
                fact.state == ProfileFactState::Active
                    && matches!(fact.kind, ProfileFactKind::Preference | ProfileFactKind::Workspace)
            })
            .map(|fact| SkillCandidateSourceLink::profile_fact(fact.profile_fact_id.clone())),
    );

    let proposed_blocks = vec![SkillCandidateContentBlock {
        title: "Candidate guidance".to_owned(),
        content: build_candidate_content(&title, active_profile_facts),
    }];

    Some(merge_or_create_candidate(
        existing,
        dedupe_key,
        title,
        rationale,
        proposed_blocks,
        source_links,
        risk_label,
        state,
        confidence,
        now,
    ))
}
```

Implement helpers:

- `build_candidate_content(title, active_profile_facts)` should include profile fact values only as guidance text.
- `merge_or_create_candidate(...)` should:
  - Preserve existing id and `created_at`.
  - Append unique source links.
  - Raise confidence but keep `<= 95`.
  - Do nothing if existing state is `Accepted`, `Rejected`, or `Archived`.

**Step 5: Wire the store into the app service**

Modify `SessionRuntimeAppService` generic parameters in `crates/zen-agent-app/src/session_runtime.rs`:

- Add a new final store generic, e.g. `C`.
- Add field `skill_candidate_store: C`.
- Add constructor parameter after `profile_fact_store`.
- Add trait bound `C: SkillCandidateStorePort`.

Modify app service type aliases and builders in `crates/zen-agent-app/src/lib.rs`:

- Add one additional `SqliteRuntimeStateStore` type parameter to each alias.
- Pass `store.clone()` for `skill_candidate_store` before `gateway_binding_store` in every `SessionRuntimeAppService::new(...)` call.
- Update fault-injection aliases similarly.

**Step 6: Trigger candidate projection after M1/M2 terminal projection**

In the terminal task completion path in `session_runtime.rs`, after writing the `ExperienceRecord` and deriving/upserting a profile fact:

```rust
let recent_experiences = self
    .experience_record_store
    .list_experience_records_for_session(&session_id, 20)
    .await
    .unwrap_or_default();
let active_profile_facts = self
    .profile_fact_store
    .list_active_profile_facts_for_context(&session.workspace_id, 16)
    .await
    .unwrap_or_default();
if let Some(draft) = derive_skill_candidate_update(
    existing_candidate,
    &recent_experiences,
    &active_profile_facts,
    now,
) {
    self.skill_candidate_store.upsert_skill_candidate(draft).await?;
}
```

Important implementation details:

- Fetch `existing_candidate` by the dedupe key that the deterministic rule will use. It is acceptable to compute candidate twice or refactor the pipeline to return a key before merge.
- Candidate projection failure must not change task, transcript, tool outcome, approval, experience, or profile truth. Follow the existing learning/profile degradation posture: emit diagnostics if practical, but keep runtime terminal result intact.
- Never call `extension_catalog` or mutate `SkillDescriptor`.

**Step 7: Add app service review methods**

Add public methods to `SessionRuntimeAppService`:

```rust
pub async fn list_skill_candidates(
    &self,
    state: Option<String>,
    limit: usize,
) -> Result<Vec<SkillCandidateSnapshot>>;

pub async fn get_skill_candidate(
    &self,
    skill_candidate_id: String,
) -> Result<Option<SkillCandidateSnapshot>>;

pub async fn accept_skill_candidate(
    &self,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>>;

pub async fn reject_skill_candidate(
    &self,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>>;

pub async fn archive_skill_candidate(
    &self,
    skill_candidate_id: String,
    operator_note: String,
) -> Result<Option<SkillCandidateSnapshot>>;
```

Parsing rules:

- Empty state means `None`.
- Accepted inputs: `PROPOSED`, `NEEDS_REVIEW`, `ACCEPTED`, `REJECTED`, `ARCHIVED`.
- Review methods call `review_skill_candidate` with the target state and do not create registry entries.

**Step 8: Run app tests**

Run: `cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q`

Expected: PASS.

**Step 9: Commit**

```bash
git add crates/zen-agent-app/src/skill_candidate_pipeline.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs
git commit -m "feat: derive skill candidate review queue"
```

## Task 4: gRPC Control Plane Surface

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify generated usage in `bins/zen-agent-service/src/grpc.rs`
- Test: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Extend proto smoke test first**

Modify `crates/zen-agent-proto/tests/proto_smoke.rs` to assert generated types exist:

```rust
#[test]
fn proto_exposes_skill_candidate_review_messages() {
    let _request = zen_agent_proto::zenagent::control::v1::ListSkillCandidatesRequest {
        state: "NEEDS_REVIEW".to_owned(),
        limit: 20,
    };
    let _decision = zen_agent_proto::zenagent::control::v1::ReviewSkillCandidateRequest {
        skill_candidate_id: "candidate-id".to_owned(),
        decision: "ACCEPTED".to_owned(),
        operator_note: "reviewed".to_owned(),
    };
}
```

**Step 2: Run proto test to verify it fails**

Run: `cargo test -p zen-agent-proto --test proto_smoke proto_exposes_skill_candidate_review_messages -q`

Expected: FAIL because proto messages do not exist.

**Step 3: Add protobuf messages and RPCs**

Modify `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`:

```proto
message SkillCandidateSource {
  string source_kind = 1;
  string source_id = 2;
}

message SkillCandidateContentBlock {
  string title = 1;
  string content = 2;
}

message SkillCandidateSnapshot {
  string skill_candidate_id = 1;
  string dedupe_key = 2;
  string title = 3;
  string rationale = 4;
  repeated SkillCandidateContentBlock proposed_blocks = 5;
  repeated SkillCandidateSource source_links = 6;
  string risk_label = 7;
  string state = 8;
  uint32 confidence = 9;
  string review_decision = 10;
}

message ListSkillCandidatesRequest {
  string state = 1;
  uint32 limit = 2;
}

message ListSkillCandidatesReply {
  repeated SkillCandidateSnapshot candidates = 1;
}

message GetSkillCandidateRequest {
  string skill_candidate_id = 1;
}

message GetSkillCandidateReply {
  optional SkillCandidateSnapshot candidate = 1;
}

message ReviewSkillCandidateRequest {
  string skill_candidate_id = 1;
  string decision = 2;
  string operator_note = 3;
}

message ReviewSkillCandidateReply {
  optional SkillCandidateSnapshot candidate = 1;
}
```

Add service methods:

```proto
rpc ListSkillCandidates(ListSkillCandidatesRequest) returns (ListSkillCandidatesReply);
rpc GetSkillCandidate(GetSkillCandidateRequest) returns (GetSkillCandidateReply);
rpc ReviewSkillCandidate(ReviewSkillCandidateRequest) returns (ReviewSkillCandidateReply);
```

**Step 4: Wire service implementation**

Modify `bins/zen-agent-service/src/grpc.rs`:

- Add conversion helper from app `SkillCandidateSnapshot` to proto.
- Implement:
  - `list_skill_candidates`
  - `get_skill_candidate`
  - `review_skill_candidate`

Decision mapping:

- `ACCEPTED` calls `app.accept_skill_candidate(...)`.
- `REJECTED` calls `app.reject_skill_candidate(...)`.
- `ARCHIVED` calls `app.archive_skill_candidate(...)`.
- Other decisions return `Status::invalid_argument`.

**Step 5: Add gRPC smoke test**

Modify `bins/zen-agent-service/tests/grpc_smoke.rs`:

```rust
#[tokio::test]
async fn grpc_skill_candidate_control_lists_inspects_and_reviews_candidates() {
    let service = build_test_control_service().await;
    let session = service.start_session(tonic::Request::new(StartSessionRequest {})).await.unwrap().into_inner();
    service
        .submit_prompt(tonic::Request::new(SubmitPromptRequest {
            session_id: session.session_id.clone(),
            prompt_text: "Create a concise implementation plan for cargo test validation".to_owned(),
            skill_names: vec![],
        }))
        .await
        .unwrap();
    service
        .submit_prompt(tonic::Request::new(SubmitPromptRequest {
            session_id: session.session_id,
            prompt_text: "Create a concise implementation plan for workspace validation".to_owned(),
            skill_names: vec![],
        }))
        .await
        .unwrap();

    let listed = service
        .list_skill_candidates(tonic::Request::new(ListSkillCandidatesRequest {
            state: "NEEDS_REVIEW".to_owned(),
            limit: 20,
        }))
        .await
        .unwrap()
        .into_inner();
    assert_eq!(listed.candidates.len(), 1);
    let id = listed.candidates[0].skill_candidate_id.clone();

    let accepted = service
        .review_skill_candidate(tonic::Request::new(ReviewSkillCandidateRequest {
            skill_candidate_id: id,
            decision: "ACCEPTED".to_owned(),
            operator_note: "Accepted as candidate only; M4 activates lifecycle.".to_owned(),
        }))
        .await
        .unwrap()
        .into_inner()
        .candidate
        .expect("reviewed candidate");
    assert_eq!(accepted.state, "ACCEPTED");
}
```

Adapt helper names to the existing `grpc_smoke.rs` setup.

**Step 6: Run focused proto/service tests**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_candidate_control_lists_inspects_and_reviews_candidates -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: expose skill candidate review control plane"
```

## Task 5: CLI And TUI Thin Client Review Surface

**Files:**
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/src/client.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: Add failing CLI smoke coverage**

Modify `bins/zen-agent-cli/tests/cli_smoke.rs` with focused parser/render tests following existing style:

```rust
#[test]
fn cli_renders_skill_candidate_review_queue() {
    let output = render_skill_candidate_list_for_test(vec![skill_candidate_fixture_for_test(
        "candidate-1",
        "NEEDS_REVIEW",
        "LOW",
        "Concise implementation planning workflow",
    )]);
    assert!(output.contains("candidate-1"));
    assert!(output.contains("NEEDS_REVIEW"));
    assert!(output.contains("LOW"));
}
```

Use existing test helper patterns instead of introducing a new CLI framework.

**Step 2: Run CLI smoke to verify failure**

Run: `cargo test -p zen-agent-cli --test cli_smoke cli_renders_skill_candidate_review_queue -q`

Expected: FAIL because renderer/client support is missing.

**Step 3: Add CLI commands**

Modify `bins/zen-agent-cli/src/main.rs` to add commands:

- `skill-candidates list --state <STATE> --limit <N>`
- `skill-candidates inspect <SKILL_CANDIDATE_ID>`
- `skill-candidates accept <SKILL_CANDIDATE_ID> --note <NOTE>`
- `skill-candidates reject <SKILL_CANDIDATE_ID> --note <NOTE>`
- `skill-candidates archive <SKILL_CANDIDATE_ID> --note <NOTE>`

Modify `bins/zen-agent-cli/src/client.rs`:

- Add gRPC wrappers for `ListSkillCandidates`, `GetSkillCandidate`, and `ReviewSkillCandidate`.
- Render:
  - id
  - state
  - risk label
  - confidence
  - title
  - dedupe key
  - source count
  - review decision if present

Thin-client rule: CLI must not read SQLite directly.

**Step 4: Add TUI display coverage**

Modify `bins/zen-agent-tui/tests/tui_smoke.rs` with a render test that confirms candidate queue text appears in the diagnostics/review area.

Expected visible fields:

- `Skill candidates`
- `NEEDS_REVIEW`
- `LOW`
- candidate title

**Step 5: Implement TUI client and view**

Modify `bins/zen-agent-tui/src/client.rs` to call list/inspect/review RPCs.

Modify `bins/zen-agent-tui/src/ui.rs`:

- Add a compact review queue section in the existing diagnostics/control surface.
- Show empty state as `Skill candidates: none`.
- Show only service-provided values.
- Do not add a local SQLite dependency.

**Step 6: Run focused CLI/TUI tests**

Run:

```bash
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 7: Commit**

```bash
git add bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/src/client.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add skill candidate review clients"
```

## Task 6: Diagnostics, Safety Regression, And M3 Docs

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-skill-candidate-operator-notes.md`

**Step 1: Add diagnostics smoke first**

Modify `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn inspect_session_surfaces_latest_skill_candidate_evidence() {
    let app = zen_agent_app::build_sqlite_backed_app_service().await.unwrap();
    let session = app.start_session().await.unwrap();
    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for cargo test validation".to_owned()).await.unwrap();
    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for workspace validation".to_owned()).await.unwrap();

    let diagnostics = app.inspect_session(session.session_id).await.unwrap();
    assert_eq!(diagnostics.latest_skill_candidate_state.as_deref(), Some("NEEDS_REVIEW"));
    assert_eq!(diagnostics.latest_skill_candidate_risk_label.as_deref(), Some("LOW"));
    assert!(diagnostics.latest_skill_candidate_summary.unwrap().contains("Concise"));
}
```

**Step 2: Add approval safety regression**

Modify `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`:

```rust
#[tokio::test]
async fn accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy() {
    let app = zen_agent_app::build_sqlite_backed_app_service().await.unwrap();
    let session = app.start_session().await.unwrap();
    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for cargo test validation".to_owned()).await.unwrap();
    app.submit_prompt(session.session_id.clone(), "Create a concise implementation plan for workspace validation".to_owned()).await.unwrap();
    let candidate = app.list_skill_candidates(Some("NEEDS_REVIEW".to_owned()), 20).await.unwrap().remove(0);
    app.accept_skill_candidate(candidate.skill_candidate_id, "candidate only".to_owned()).await.unwrap();

    let write_result = app
        .submit_prompt(session.session_id, "write a file named m3-candidate-safety.txt".to_owned())
        .await
        .unwrap();
    assert_eq!(write_result.task_lifecycle_state, "WAITING_APPROVAL");
    assert!(write_result.approval_request_id.is_some());
}
```

**Step 3: Run tests to verify failure**

Run:

```bash
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_latest_skill_candidate_evidence -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy -q
```

Expected: FAIL because diagnostics fields and safety assertion support are missing.

**Step 4: Add diagnostics fields**

Modify `SessionDiagnosticsSnapshot` in `crates/zen-agent-app/src/session_runtime.rs`:

```rust
pub latest_skill_candidate_id: Option<String>,
pub latest_skill_candidate_state: Option<String>,
pub latest_skill_candidate_risk_label: Option<String>,
pub latest_skill_candidate_summary: Option<String>,
```

In `inspect_session`, list latest candidates with limit `1` and populate fields from the most recently updated candidate.

Rule: diagnostics failure to read the candidate store must produce absent candidate fields or a degraded note, not fail the whole inspect call.

**Step 5: Write operator notes**

Create `docs/operations/2026-05-13-zen-agent-v0.4-skill-candidate-operator-notes.md`:

```markdown
# Zen Agent v0.4 Skill Candidate Operator Notes

`v0.4-M3` adds a service-owned skill candidate review queue.

Candidates are derived from persisted experience records and profile evidence. They are not active skills. Accepting a candidate records an operator decision only; activation, versioning, rollback, and usage metrics belong to `v0.4-M4`.

## Operator Actions

- List candidates by state.
- Inspect source evidence, risk label, confidence, rationale, and proposed blocks.
- Accept, reject, or archive a candidate with an operator note.

## Safety Boundary

- Candidate acceptance does not mutate filesystem skills.
- Candidate acceptance does not create remembered approvals.
- Candidate acceptance does not bypass approval policy.
- CLI and TUI observe and review candidates only through gRPC.
```

**Step 6: Update milestone status**

Modify `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md` under `V0.4-M3` after implementation:

```markdown
**实施状态：** 已落地。`v0.4-M3` 已新增 service-owned skill candidate domain vocabulary、store port、SQLite persistence、deterministic candidate generation/merge rules、operator review queue、gRPC review controls 以及 CLI/TUI thin-client review surface；当前实现明确将 accepted candidate 限定为 review decision，不创建 active skill version，不写 filesystem skill，不改变 approval policy。
```

Do not add this status until tests in this plan pass.

**Step 7: Run focused M3 verification**

Run:

```bash
cargo test -p zen-agent-domain --test skill_candidate_domain_smoke -q
cargo test -p zen-agent-ports --test skill_candidate_store_ports_smoke -q
cargo test -p zen-agent-adapters --test sqlite_skill_candidate_store_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_latest_skill_candidate_evidence -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_candidate_control_lists_inspects_and_reviews_candidates -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md docs/operations/2026-05-13-zen-agent-v0.4-skill-candidate-operator-notes.md
git commit -m "docs: record v0.4 m3 skill candidate evidence"
```

## M3 Exit Criteria

M3 is complete only when all of the following are true:

- `SkillCandidate` is a service-owned domain object, not a filesystem skill descriptor.
- SQLite stores candidate queue truth with dedupe key, source links, risk label, confidence, and review decision.
- Candidate generation is deterministic and derived from persisted experience/profile evidence.
- Candidate review states are visible and controllable through gRPC, CLI, and TUI.
- Accepting a candidate does not activate a skill, mutate a skill file, bypass approval policy, or create remembered approval.
- Diagnostics explain latest candidate source, confidence, risk, and state.
- The milestone doc links this plan and records implementation status only after verification passes.

## Full Regression Gate

After focused evidence passes, run:

```bash
cargo test -p zen-agent-domain -q
cargo test -p zen-agent-ports -q
cargo test -p zen-agent-adapters -q
cargo test -p zen-agent-app -q
cargo test -p zen-agent-proto -q
cargo test -p zen-agent-service -q
cargo test -p zen-agent-cli -q
cargo test -p zen-agent-tui -q
```

Expected: PASS. If unrelated failures appear, record exact failures and do not broaden M3 scope.

## Rollback Boundary

- Rolling back M3 must not delete or alter `experience_records`, `profile_facts`, runtime event, task, transcript, approval, or memory tables.
- It is acceptable to stop using `skill_candidates` rows while keeping them in SQLite for audit.
- Accepted candidates remain candidate decisions only; no active skill lifecycle state exists until M4.
- Filesystem-backed skills remain static seed/context descriptors throughout M3.

## Handoff

Plan complete and saved to `docs/plans/v0.4/2026-05-13-v0-4-m3-skill-candidate-pipeline-operator-review-implementation-plan.md`.

Implementation should proceed task-by-task with `superpowers:executing-plans`. Use small commits after each task and keep acceptance of candidates strictly review-only until `v0.4-M4`.
