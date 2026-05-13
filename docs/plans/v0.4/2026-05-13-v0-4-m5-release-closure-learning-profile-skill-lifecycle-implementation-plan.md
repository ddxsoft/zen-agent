# V0.4-M5 Release Closure Learning Profile Skill Lifecycle Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze the `v0.4` learning/profile/skill lifecycle release contract, operator evidence, known limitations, rollback boundary, and `v0.5` entry criteria after `v0.4-M1` through `v0.4-M4` have landed.

**Architecture:** M5 is a release-closure milestone, not a new feature milestone. It should add release documentation and contract smoke coverage that proves the service remains the owner of learning, profile, skill candidate, and skill lifecycle truth while CLI/TUI remain thin clients. Existing M1-M4 runtime, gRPC, CLI, TUI, SQLite, diagnostics, and safety behavior should be referenced and validated, not redesigned.

**Tech Stack:** Rust workspace, `tonic` gRPC service smoke tests, CLI/TUI helper functions, docs contract smoke tests, existing `cargo test -p ... --test ... -q` workflow, Markdown architecture/operations docs.

## Source Context

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`
- `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m1-learning-event-schema-experience-record-projection-implementation-plan.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m2-user-profile-substrate-stable-update-rules-implementation-plan.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m3-skill-candidate-pipeline-operator-review-implementation-plan.md`
- `docs/plans/v0.4/2026-05-13-v0-4-m4-skill-lifecycle-registry-versioning-rollback-implementation-plan.md`
- `docs/operations/2026-05-13-zen-agent-v0.4-learning-event-operator-notes.md`
- `docs/operations/2026-05-13-zen-agent-v0.4-profile-operator-notes.md`
- `docs/operations/2026-05-13-zen-agent-v0.4-skill-candidate-operator-notes.md`
- `docs/operations/2026-05-13-zen-agent-v0.4-skill-lifecycle-operator-notes.md`
- M4 commit: `89cb82c feat: implement skill lifecycle registry`

## Current Baseline

- `v0.4-M1` is implemented: terminal tasks generate service-owned experience records and diagnostics expose latest extraction status.
- `v0.4-M2` is implemented: profile facts are persisted separately from runtime memory, stable update rules exist, active profile facts can be injected into prompts, and safety tests prove profile facts do not bypass approval policy.
- `v0.4-M3` is implemented: skill candidates are generated, deduped, reviewed, accepted/rejected/archived through service-owned APIs, and accepted candidates do not activate skills.
- `v0.4-M4` is implemented: accepted candidates can be imported into inactive versioned lifecycle entries, explicit operator activation controls prompt injection, rollback preserves history, diagnostics expose active version evidence, and effectiveness metrics update.
- Existing release tests already cover older release contracts in:
  - `bins/zen-agent-service/tests/release_closure_smoke.rs`
  - `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

## M5 Scope

In scope:

- Add a `v0.4` release closure document.
- Add `v0.4` known limitations and operator guide documents or versioned sections that freeze the learning/profile/skill lifecycle operator surface.
- Update the Hermes compatibility matrix so `v0.4` dynamic learning/profile/skill lifecycle surfaces are distinguished from older filesystem/static skill support.
- Add docs contract smoke coverage for release closure, design, milestones, operations docs, compatibility matrix, and M5 implementation plan links.
- Add release validation smoke coverage that exercises the M1-M4 happy path through public service/CLI control surfaces.
- Update the v0.4 milestones document so M5 is marked landed only after release closure tests pass.

Out of scope:

- No new learning projection rules.
- No new profile update semantics.
- No new skill candidate generation heuristics.
- No new skill lifecycle state transitions.
- No ACP, MCP, browser, voice, persistent shell, full provider router, plugin marketplace, multi-channel ingress, multi-tenant profile, or autonomous scheduler expansion.
- No CLI/TUI direct SQLite reads.

## Release Closure Contract

M5 should freeze these statements:

- `zen-agent-service` owns runtime, learning, profile, skill candidate, and skill lifecycle truth.
- CLI/TUI are thin clients that call gRPC and render service-owned facts.
- Experience records are derived from terminal runtime/task/tool/approval/provider evidence and do not rewrite runtime truth.
- Profile facts are separated from runtime memory and cannot create remembered approvals or bypass approval policy.
- Skill candidates require operator review and cannot quietly activate behavior.
- Skill lifecycle activation, disable, retire, and rollback are explicit service-owned operations.
- Active lifecycle skill prompt injection leaves diagnostics/runtime event evidence.
- Filesystem skills remain static descriptors and are not mutated by lifecycle registry operations.
- Rollback preserves v0.3.3 runtime tables, runtime event replay, transcript truth, approval truth, profile fact history, candidate history, and skill version history.

## Task 1: Add v0.4 Release Closure Document

**Files:**
- Create: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md`

**Step 1: Create the release closure document**

Create `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md` with these required sections:

```markdown
# Zen Agent v0.4 Release Closure

## Purpose

Freeze `zen-agent v0.4` as the learning runtime release after M1-M4 have landed.

## Closed Release Contract

- `zen-agent-service` is the owner of runtime, learning, profile, skill candidate, and skill lifecycle truth.
- Terminal tasks can generate experience records with source session/task/event evidence.
- Profile facts are separate from runtime memory and have source experience, confidence, state, and explanation.
- Skill candidates are generated from service-owned learning/profile evidence and require operator review.
- Accepted skill candidates can be imported into inactive lifecycle versions.
- Active skill versions are injected only after explicit operator activation.
- Skill lifecycle rollback switches to existing versions without deleting history.
- CLI/TUI use gRPC and do not own learning/profile/skill truth.
- `v0.4` does not add ACP, MCP, browser, voice, persistent shell, full provider router, plugin runtime, or multi-channel ingress.

## Milestone Evidence

| Milestone | Closed Contract | Required Evidence |
|------|------|------|
| `V0.4-M1` | Learning event schema and experience record projection | `cargo test -p zen-agent-app --test learning_projection_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_latest_experience_extraction_status -q` |
| `V0.4-M2` | Profile substrate and stable update rules | `cargo test -p zen-agent-app --test profile_projection_smoke -q`; `cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_surfaces_profile_context_state -q` |
| `V0.4-M3` | Skill candidate pipeline and operator review queue | `cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_skill_candidate_control_lists_inspects_and_reviews_candidates -q` |
| `V0.4-M4` | Skill lifecycle registry, activation, rollback, diagnostics, and metrics | `cargo test -p zen-agent-app --test skill_lifecycle_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_skill_lifecycle_imports_activates_and_rolls_back_versions -q` |
| `V0.4-M5` | Release docs, operator evidence, limitations, compatibility matrix, and final smoke closure | `cargo test -p zen-agent-service --test release_closure_smoke -q`; `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`; `cargo test -q` |

## Operator Evidence

List the CLI commands an operator can use to verify learning diagnostics, profile facts, skill candidates, and skill lifecycle entries.

## Residual Limitations

State explicitly that v0.4 is not Hermes parity and does not include multi-platform ingress or autonomous task stewardship.

## Rollback Boundary

Document that rollback must preserve existing runtime event replay, task/transcript/approval truth, learning records, profile facts, skill candidates, and skill versions.

## v0.5 Entry Criteria

Define that v0.5 may start only after the v0.4 learning/profile/skill lifecycle release contract is stable.

## Verification Status

Leave status as `Pending` until the final M5 verification commands pass.
```

**Step 2: Review for scope drift**

Check that the document does not promise:

- multi-channel ingress
- ACP/MCP/browser/voice
- persistent shell
- plugin runtime/marketplace
- full provider router
- automatic skill mutation without operator review

**Step 3: Commit**

```bash
git add docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md
git commit -m "docs: add v0.4 release closure contract"
```

## Task 2: Add v0.4 Operator Guide And Known Limitations

**Files:**
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md`
- Create: `docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md`

**Step 1: Create the operator guide**

Create `docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md` with these sections:

```markdown
# Zen Agent v0.4 Operator Guide

## Purpose

Explain how operators inspect and control the v0.4 learning runtime through service-owned CLI/TUI/gRPC surfaces.

## Learning Evidence

Use:

```bash
zen-agent-cli inspect-session <session-id>
```

Verify fields:

- `latest_experience_extraction_status`
- `latest_experience_outcome`
- `latest_experience_summary`

## Profile Evidence

Use:

```bash
zen-agent-cli profile list
zen-agent-cli profile inspect <profile-fact-id>
zen-agent-cli profile explain <profile-fact-id>
zen-agent-cli profile disable <profile-fact-id> --reason "<reason>"
zen-agent-cli profile reset
```

Verify profile facts include source evidence, confidence, state, and explanation.

## Skill Candidate Review

Use:

```bash
zen-agent-cli skill-candidate list --state NEEDS_REVIEW
zen-agent-cli skill-candidate inspect <skill-candidate-id>
zen-agent-cli skill-candidate accept <skill-candidate-id> --note "<note>"
zen-agent-cli skill-candidate reject <skill-candidate-id> --note "<note>"
zen-agent-cli skill-candidate archive <skill-candidate-id> --note "<note>"
```

Accepted candidates do not activate runtime behavior.

## Skill Lifecycle Control

Use:

```bash
zen-agent-cli skill-lifecycle import <skill-candidate-id> --note "<note>"
zen-agent-cli skill-lifecycle list --state ACTIVE --limit 20
zen-agent-cli skill-lifecycle activate <entry-id> <version-id>
zen-agent-cli skill-lifecycle disable <entry-id>
zen-agent-cli skill-lifecycle retire <entry-id>
zen-agent-cli skill-lifecycle rollback <entry-id> <target-version-id>
```

Verify prompt context uses only active lifecycle versions and diagnostics show version evidence.

## Safety Boundary

- Profile facts do not create remembered approvals.
- Accepted candidates do not activate skills.
- Active lifecycle skills do not bypass approval policy.
- Rollback does not delete version history.
- CLI/TUI do not read SQLite directly.

## Release Validation Commands

List the focused M1-M5 commands from the release closure document plus `cargo test -q`.
```

**Step 2: Create known limitations**

Create `docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md` with these required limitations:

```markdown
# Zen Agent v0.4 Known Limitations

## Purpose

Freeze the v0.4 residual limitations so the release is not misread as Hermes parity or v0.5 multi-channel work.

## Limitations

- v0.4 is a local learning runtime release, not a multi-platform assistant release.
- Experience extraction is deterministic/coarse and does not add model-generated long-term reasoning.
- Profile facts are local single-user facts, not a multi-tenant identity/profile service.
- Profile facts can influence prompt context but cannot bypass approval policy.
- Skill candidates require operator review and cannot quietly activate behavior.
- Skill lifecycle registry does not mutate filesystem skill descriptors.
- Effectiveness metrics are coarse counters, not full skill evaluation or A/B rollout infrastructure.
- CLI/TUI remain thin clients and do not own learning/profile/skill truth.
- ACP, MCP, browser, voice, persistent shell, provider router, plugin marketplace, and multi-channel ingress are deferred to v0.5+.
- Active task stewardship and safe autonomy levels are v0.5 entry topics, not v0.4 release scope.
```

**Step 3: Commit**

```bash
git add docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md
git commit -m "docs: add v0.4 operator guide and limitations"
```

## Task 3: Update Hermes Compatibility Matrix For v0.4

**Files:**
- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`

**Step 1: Extend the matrix**

Add rows that distinguish v0.4 learning runtime support from older v0.3 local runtime support:

```markdown
| continuous learning | terminal task experience records + diagnostics | Narrow local replacement in v0.4 | Inspect `latest_experience_*`; do not treat transcript as learning truth | `crates/zen-agent-app/tests/learning_projection_smoke.rs` |
| user profile | service-owned profile facts | Narrow local replacement in v0.4 | Use `profile list/inspect/explain/disable/reset`; do not edit SQLite directly | `crates/zen-agent-app/tests/profile_projection_smoke.rs` |
| skill candidate generation | service-owned review queue | Narrow local replacement in v0.4 | Review candidates through gRPC/CLI/TUI; acceptance is not activation | `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs` |
| dynamic skill lifecycle | versioned skill lifecycle registry | Narrow local replacement in v0.4 | Import accepted candidates, then explicitly activate/disable/rollback versions | `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs` |
| multi-platform assistant | deferred v0.5 multi-channel ingress | Deferred | Do not claim Hermes parity from v0.4 learning runtime | `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md` |
```

**Step 2: Update migration notes**

Add notes:

- Filesystem skills remain static descriptors.
- Skill lifecycle registry is service-owned runtime state.
- Accepted candidate is not active skill behavior.
- v0.4 still does not claim Hermes parity.

**Step 3: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md
git commit -m "docs: update hermes matrix for v0.4 learning runtime"
```

## Task 4: Add Docs Contract Smoke For v0.4 Closure

**Files:**
- Modify: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

**Step 1: Write the failing docs smoke test**

Append this test:

```rust
#[test]
fn v0_4_release_closure_links_learning_profile_skill_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md",
    );
    let design =
        read_workspace_file("docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md");
    let matrix =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.4-M1"));
    assert!(closure.contains("V0.4-M5"));
    assert!(closure.contains("latest_experience"));
    assert!(closure.contains("profile facts"));
    assert!(closure.contains("skill candidates"));
    assert!(closure.contains("skill lifecycle"));
    assert!(closure.contains("v0.5 Entry Criteria"));

    assert!(milestones.contains(
        "2026-05-13-v0-4-m5-release-closure-learning-profile-skill-lifecycle-implementation-plan.md"
    ));
    assert!(milestones.contains("2026-05-13-zen-agent-v0.4-release-closure.md"));
    assert!(design.contains("`v0.4` 的 release closure"));
    assert!(operator.contains("Learning Evidence"));
    assert!(operator.contains("Skill Lifecycle Control"));
    assert!(limitations.contains("multi-platform assistant"));
    assert!(limitations.contains("ACP, MCP, browser, voice"));
    assert!(matrix.contains("continuous learning"));
    assert!(matrix.contains("dynamic skill lifecycle"));
}
```

**Step 2: Run test to verify it fails before all docs updates**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_4_release_closure_links_learning_profile_skill_evidence_limitations_and_contracts -q
```

Expected: FAIL until Tasks 1-3 and Task 6 are complete.

**Step 3: Keep the assertion strings stable**

If a document section uses different wording, prefer updating the document to the contract terms above instead of weakening the test. This smoke test is the release-docs guardrail.

**Step 4: Commit after passing**

```bash
git add bins/zen-agent-service/tests/phase5_release_contract_smoke.rs
git commit -m "test: add v0.4 release docs contract smoke"
```

## Task 5: Add Runtime Release Validation Smoke For M1-M4 End-To-End Evidence

**Files:**
- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Step 1: Write the failing release validation smoke**

Append a test that uses public service/CLI helper surfaces and proves M1-M4 release evidence is observable from a local profile. Keep the test compact; it should validate release wiring, not duplicate all focused milestone tests.

```rust
#[tokio::test]
async fn v0_4_release_validation_covers_learning_profile_candidate_and_lifecycle_evidence() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");

    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "Create a concise implementation plan for cargo test validation".to_owned(),
    )
    .await?;
    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "Create a concise implementation plan for workspace validation".to_owned(),
    )
    .await?;

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id.clone(), 0, 64)
            .await?;
    assert!(diagnostics.contains("latest_experience"));
    assert!(diagnostics.contains("profile context:"));
    assert!(diagnostics.contains("latest_skill_candidate"));

    let profiles = zen_agent_cli::run_profile_list_command(endpoint.clone(), None, 20).await?;
    assert!(profiles.contains("profile_fact_id:"));

    let candidates =
        zen_agent_cli::run_skill_candidate_list_command(endpoint.clone(), Some("NEEDS_REVIEW".to_owned()), 20)
            .await?;
    let candidate_id = extract_field(&candidates, "skill_candidate_id");
    let accepted = zen_agent_cli::run_skill_candidate_review_command(
        endpoint.clone(),
        candidate_id,
        "ACCEPTED".to_owned(),
        "release validation".to_owned(),
    )
    .await?;
    let accepted_candidate_id = extract_field(&accepted, "skill_candidate_id");

    let imported = zen_agent_cli::run_skill_lifecycle_import_command(
        endpoint.clone(),
        accepted_candidate_id,
        "release import".to_owned(),
    )
    .await?;
    assert!(imported.contains("rollout_state: INACTIVE"));
    let entry_id = extract_field(&imported, "skill_registry_entry_id");
    let version_id = extract_field(&imported, "skill_version_id");

    let activated = zen_agent_cli::run_skill_lifecycle_activate_command(
        endpoint.clone(),
        entry_id.clone(),
        version_id.clone(),
    )
    .await?;
    assert!(activated.contains("active_version_id:"));
    assert!(activated.contains(&version_id));

    zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "use active lifecycle release evidence".to_owned(),
    )
    .await?;
    let lifecycle_diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(lifecycle_diagnostics.contains("active skill versions:"));
    assert!(lifecycle_diagnostics.contains(&version_id));
    assert!(lifecycle_diagnostics.contains("skill context: OK"));

    let lifecycle = zen_agent_cli::run_skill_lifecycle_list_command(
        endpoint.clone(),
        Some("ACTIVE".to_owned()),
        20,
    )
    .await?;
    assert!(lifecycle.contains("usage_count:"));
    assert!(lifecycle.contains(&entry_id));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

**Step 2: Run the focused smoke**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke v0_4_release_validation_covers_learning_profile_candidate_and_lifecycle_evidence -q
```

Expected: FAIL until any helper formatting or exact output strings are aligned. Do not broaden product scope to make this pass.

**Step 3: Adjust only test strings or release output formatting if needed**

Allowed adjustments:

- Use the actual stable CLI output labels if they differ from the sample.
- Add missing release-oriented formatting only if the underlying service facts already exist.

Not allowed:

- Reading SQLite directly in the test.
- Adding new app-only shortcuts that bypass gRPC/CLI.
- Changing candidate acceptance to auto-activate lifecycle versions.

**Step 4: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs
git commit -m "test: add v0.4 release validation smoke"
```

## Task 6: Update v0.4 Design And Milestones For Closure Links

**Files:**
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`
- Modify: `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`

**Step 1: Update design document**

In `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md`, add a short release-closure note near `Release Gate` or after it:

```markdown
`v0.4` 的 release closure freezes the service-owned learning/profile/skill lifecycle boundary, operator evidence, residual limitations, rollback boundary, and v0.5 entry criteria in `2026-05-13-zen-agent-v0.4-release-closure.md`.
```

Keep the design as a version contract; do not add M5 implementation details here.

**Step 2: Update M5 milestone status**

In `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md`, under `V0.4-M5`, change implementation status after verification to:

```markdown
**实施状态：** 已落地。`v0.4-M5` 已新增 release closure、operator guide、known limitations、Hermes compatibility matrix 更新、docs contract smoke 和 release validation smoke；当前实现冻结 learning/profile/skill lifecycle 的 service-owned 边界、operator evidence、rollback boundary 和 v0.5 entry criteria，不引入 multi-channel ingress、ACP、MCP、browser、voice、persistent shell、plugin runtime 或 full provider router。
```

**Step 3: Add release closure link**

Add `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md` to Related Documents.

**Step 4: Run docs contract smoke**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_4_release_closure_links_learning_profile_skill_evidence_limitations_and_contracts -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-design.md docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-development-milestones.md
git commit -m "docs: link v0.4 release closure from design and milestones"
```

## Task 7: Final Focused Release Verification

**Files:**
- No code changes expected.

**Step 1: Run M1 focused evidence**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_reports_latest_experience_extraction_status -q
```

Expected: PASS.

**Step 2: Run M2 focused evidence**

Run:

```bash
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test profile_prompt_assembly_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_session_diagnostics_surfaces_profile_context_state -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke active_profile_fact_does_not_create_remembered_approval_or_bypass_policy -q
```

Expected: PASS.

If the exact safety test name differs, use:

```bash
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

**Step 3: Run M3 focused evidence**

Run:

```bash
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_candidate_control_lists_inspects_and_reviews_candidates -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke accepted_skill_candidate_does_not_create_remembered_approval_or_bypass_policy -q
```

Expected: PASS.

**Step 4: Run M4 focused evidence**

Run:

```bash
cargo test -p zen-agent-app --test skill_lifecycle_smoke -q
cargo test -p zen-agent-service --test grpc_smoke grpc_skill_lifecycle_imports_activates_and_rolls_back_versions -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke inspect_session_surfaces_active_skill_version_evidence -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke active_skill_version_does_not_create_remembered_approval_or_bypass_policy -q
```

Expected: PASS.

**Step 5: Run M5 release closure evidence**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
```

Expected: PASS.

**Step 6: Run workspace verification**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 7: Record verification status**

Update `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md` under `Verification Status`:

```markdown
2026-05-13 release verification passed:

- focused M1-M4 learning/profile/skill tests passed
- v0.4 release validation smoke passed
- docs contract smoke passed
- full workspace smoke passed: `cargo test -q`
- residual limitations remain documented in `docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md`
```

**Step 8: Commit**

```bash
git add docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md
git commit -m "docs: record v0.4 release verification evidence"
```

## Task 8: Final Release Closure Commit Check

**Files:**
- No code changes expected unless verification exposed a narrow release-test issue.

**Step 1: Confirm clean test state**

Run:

```bash
git status --short
git log --oneline -5
```

Expected:

- no unstaged/untracked release files
- recent commits correspond to M5 docs/tests

**Step 2: If changes remain, inspect them**

Run:

```bash
git diff --stat
git diff --cached --stat
```

Expected: no output. If output exists, either commit the intended M5 change or remove accidental generated files only after confirming they are unrelated.

**Step 3: Do not tag inside M5 unless explicitly requested**

M5 freezes the release contract. Creating a git tag, pushing, or opening a PR is a separate operator action.

## M5 Exit Criteria

M5 is complete only when all of the following are true:

- `docs/architecture/v0.4/2026-05-13-zen-agent-v0.4-release-closure.md` exists and freezes the v0.4 contract.
- `docs/operations/2026-05-13-zen-agent-v0.4-operator-guide.md` exists and documents learning/profile/skill operator workflows.
- `docs/operations/2026-05-13-zen-agent-v0.4-known-limitations.md` exists and explicitly defers v0.5 surfaces.
- Hermes compatibility matrix distinguishes v0.4 learning runtime support from Hermes parity.
- v0.4 design and milestones link the release closure artifact.
- Docs contract smoke validates closure/operator/limitations/matrix consistency.
- Release validation smoke exercises learning diagnostics, profile facts, skill candidate review, lifecycle import/activation, active version diagnostics, and metrics through public surfaces.
- Focused M1-M4 release evidence commands pass.
- `cargo test -p zen-agent-service --test release_closure_smoke -q` passes.
- `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q` passes.
- `cargo test -q` passes.

## Rollback Notes

- Reverting M5 docs/tests must not remove M1-M4 runtime tables, store ports, proto messages, CLI/TUI commands, or service-owned lifecycle behavior.
- Runtime rollback from v0.4 to v0.3.3 must preserve existing v0.3.3 runtime event replay, task/transcript/approval truth, diagnostics, and SQLite runtime tables.
- If v0.4 learning/profile/skill tables already exist, downgrade paths may leave them inert; do not delete operator evidence or historical versions as part of release closure rollback.
- Do not bypass a failed release gate by moving learning/profile/skill truth into CLI/TUI or by direct SQLite reads.

## Suggested Implementation Order

1. Add release closure document.
2. Add operator guide and known limitations.
3. Update Hermes compatibility matrix.
4. Add docs contract smoke.
5. Add release validation smoke.
6. Update design and milestones links/status.
7. Run focused release verification.
8. Record verification status and finish with a clean git state.
