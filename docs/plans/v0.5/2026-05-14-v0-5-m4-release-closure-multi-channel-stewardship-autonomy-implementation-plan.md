# v0.5-M4 Release Closure Multi-Channel Stewardship Autonomy Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze the `v0.5` release contract after `V0.5-M1` through `V0.5-M3` have landed: multi-channel ingress, active stewardship, safe autonomy, operator evidence, residual limitations, rollback boundary, and `v0.6` entry criteria.

**Architecture:** `V0.5-M4` is a release-closure milestone, not a new product-surface milestone. It should codify the already landed service-owned `channel`, `stewardship`, and `autonomy` boundaries in docs and smoke tests, proving that `zen-agent-service` remains the only owner of runtime, channel, goal, follow-up, delegation, revocation, and audit truth while CLI/TUI stay thin gRPC clients.

**Tech Stack:** Rust workspace, Tokio, tonic/prost gRPC, existing CLI/TUI helper functions, Markdown architecture/operations docs, `cargo test -p ... --test ... -q` release workflow.

## Source Context

- `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-design.md`
- `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`
- `docs/architecture/v0.4/2026-05-07-zen-agent-gap-analysis-and-v0.4-v0.5-roadmap.md`
- `docs/plans/v0.5/2026-05-13-v0-5-m1-multi-channel-ingress-feishu-email-pilot-implementation-plan.md`
- `docs/plans/v0.5/2026-05-13-v0-5-m2-active-task-stewardship-follow-up-watch-triggers-implementation-plan.md`
- `docs/plans/v0.5/2026-05-13-v0-5-m3-safe-autonomy-contract-delegation-revocation-audit-implementation-plan.md`
- `crates/zen-agent-app/src/service_shell.rs`
- `bins/zen-agent-service/tests/release_closure_smoke.rs`
- `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`

## Current Baseline

The current codebase already contains the runtime surface that `M4` needs to freeze rather than redesign:

- M1 multi-channel ingress is landed:
  - `crates/zen-agent-domain/src/channel.rs`
  - `crates/zen-agent-ports/src/channel_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/channel_store.rs`
  - `crates/zen-agent-app/src/channel_ingress.rs`
  - `crates/zen-agent-app/src/channel_delivery.rs`
  - `crates/zen-agent-app/tests/channel_ingress_smoke.rs`
  - `crates/zen-agent-app/tests/channel_delivery_smoke.rs`
- M2 stewardship is landed:
  - `crates/zen-agent-domain/src/stewardship.rs`
  - `crates/zen-agent-ports/src/stewardship_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/stewardship_store.rs`
  - `crates/zen-agent-app/src/stewardship.rs`
  - `crates/zen-agent-app/src/follow_up_scheduler.rs`
  - `crates/zen-agent-app/tests/stewardship_smoke.rs`
  - `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`
- M3 autonomy is landed:
  - `crates/zen-agent-domain/src/autonomy.rs`
  - `crates/zen-agent-ports/src/autonomy_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/autonomy_store.rs`
  - `crates/zen-agent-app/src/autonomy_policy.rs`
  - `crates/zen-agent-app/tests/autonomy_policy_smoke.rs`
  - `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
  - `crates/zen-agent-app/tests/autonomy_channel_delivery_smoke.rs`
- Public control surfaces already expose the releaseable contract:
  - `bins/zen-agent-service/src/grpc.rs`
  - `bins/zen-agent-cli/src/main.rs`
  - `bins/zen-agent-cli/src/lib.rs`
  - `bins/zen-agent-tui/src/client.rs`
  - `bins/zen-agent-tui/src/ui.rs`
- `crates/zen-agent-app/src/service_shell.rs` already advertises:
  - `ListChannels`, `SetChannelEnabled`, `TestChannel`, `SubmitChannelIngress`, `ListChannelThreadBindings`, `ListChannelDeliveryAttempts`
  - `CreateStewardshipGoal`, `ListStewardshipGoals`, `CreateFollowUp`, `ListFollowUps`, `CreateWatchTrigger`, `EvaluateFollowUpTriggers`, `ManualResumeFollowUp`, `ListGoalMemoryLinks`
  - `SetAutonomyLevel`, `GetAutonomyLevel`, `GrantDelegationScope`, `ListDelegationScopes`, `RevokeDelegationScope`, `DecideAutonomy`, `ListAutonomyAuditEvents`

`M4` should only freeze and verify this contract. It must not add browser, voice, ACP, MCP, plugin marketplace, multi-tenant governance, or unbounded autonomous execution.

## M4 Scope

In scope:

- Add a `v0.5` release closure document.
- Add a `v0.5` operator guide and known limitations document.
- Update the Hermes compatibility matrix for `v0.5` multi-channel ingress, active stewardship, and safe autonomy.
- Extend release smoke coverage so public service/CLI/TUI surfaces prove the `v0.5` contract.
- Extend docs contract smoke coverage so design, milestones, release closure, operator guide, known limitations, and compatibility matrix stay aligned.
- Update the `v0.5` milestones document only after focused release checks pass.

Out of scope:

- No new channel adapters beyond the already-landed Feishu/Email contract surfaces.
- No real network webhook/mail transport implementation if it is not already present.
- No new goal/follow-up semantics.
- No new autonomy levels or delegation state transitions.
- No moving runtime truth into CLI/TUI.
- No changes to `v0.4` learning/profile/skill lifecycle ownership boundaries.

## Release Closure Contract

`M4` should freeze these statements:

- `zen-agent-service` remains the only owner of runtime, channel, stewardship, autonomy, learning, profile, and skill lifecycle truth.
- Channel adapters only translate ingress/egress payloads and delivery state; they do not own session, task, goal, approval, profile, or autonomy truth.
- Channel delivery failure does not rewrite task terminal state, experience records, profile facts, or skill lifecycle evidence.
- Active stewardship only works inside explicit goals, follow-up state, watch triggers, and manual/operator-visible resume paths.
- `SCOPED_AUTO_ACTION` still requires active delegation scope coverage and does not bypass approval policy, remembered approvals, tool safety, or channel risk policy.
- Audit write failure blocks autonomous action.
- Revocation blocks new autonomous action immediately.
- CLI/TUI remain thin clients and only inspect or invoke service-owned facts through gRPC.
- `v0.5` is not Hermes parity and does not include browser, voice, ACP, MCP, plugin marketplace, or multi-tenant governance.

## Task 1: Add v0.5 Release Closure Document

**Files:**

- Create: `docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md`

**Step 1: Create the release closure document**

Create `docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md` with these required sections:

```markdown
# Zen Agent v0.5 Release Closure

## Purpose

Freeze `zen-agent v0.5` as the multi-channel stewardship and safe autonomy release after `V0.5-M1` through `V0.5-M3` have landed.

## Closed Release Contract

- `zen-agent-service` owns runtime, channel, stewardship, autonomy, learning, profile, and skill lifecycle truth.
- Feishu/Email channel surfaces bind external user/thread identity to service-owned sessions instead of creating channel-local runtime truth.
- Channel delivery degraded state does not rewrite task terminal state or learning/profile/skill evidence.
- Follow-up and watch trigger execution stays inside explicit goals and explainable ready/resume workflows.
- Autonomy level, delegation scope, revocation, approval policy, and audit trail are enforced before autonomous action.
- Audit write failure blocks autonomous action.
- CLI/TUI consume gRPC and do not read SQLite directly.
- `v0.5` does not add browser, voice, ACP, MCP, plugin marketplace, multi-tenant governance, or unbounded autonomous execution.

## Milestone Evidence

| Milestone | Closed Contract | Required Evidence |
|------|------|------|
| `V0.5-M1` | Multi-channel ingress, identity binding, idempotency, and delivery diagnostics | `cargo test -p zen-agent-app --test channel_ingress_smoke -q`; `cargo test -p zen-agent-app --test channel_delivery_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_channel_control_lists_binds_and_tests_channels -q` |
| `V0.5-M2` | Goal, follow-up, watch trigger, and goal memory link stewardship substrate | `cargo test -p zen-agent-app --test stewardship_smoke -q`; `cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_stewardship_control_lists_explains_and_cancels_followups -q` |
| `V0.5-M3` | Autonomy level, delegation scope, revocation, and audit trail | `cargo test -p zen-agent-app --test autonomy_policy_smoke -q`; `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q`; `cargo test -p zen-agent-service --test grpc_smoke grpc_autonomy_control_grants_revokes_and_audits_delegations -q` |
| `V0.5-M4` | Release docs, operator evidence, limitations, compatibility matrix, and final smoke closure | `cargo test -p zen-agent-service --test release_closure_smoke -q`; `cargo test -p zen-agent-service --test phase5_release_contract_smoke -q`; `cargo test -q` |

## Operator Evidence

List the releaseable channel, stewardship, and autonomy CLI/TUI checks.

## Residual Limitations

State explicitly that `v0.5` is still a local single-user release and does not claim Hermes parity.

## Rollback Boundary

Document that rollback must preserve `v0.4` runtime replay, learning/profile/skill lifecycle history, channel bindings, delivery attempts, stewardship records, delegation scopes, and autonomy audit evidence.

## v0.6 Entry Criteria

State that `v0.6` may only expand to richer connectors or higher autonomy on top of the frozen `v0.5` ownership and audit boundary.

## Verification Status

Leave status as `Pending` until the final focused and full commands pass.
```

**Step 2: Review for scope drift**

Check that the document does not promise:

- real browser control
- voice or ACP/MCP connectors
- plugin marketplace/runtime reopening
- multi-tenant operator governance
- silent autonomous external execution outside explicit delegation scope

**Step 3: Commit**

```bash
git add docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md
git commit -m "docs: add v0.5 release closure contract"
```

## Task 2: Add v0.5 Operator Guide And Known Limitations

**Files:**

- Create: `docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md`
- Create: `docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md`

**Step 1: Create the operator guide**

Create `docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md` with these sections:

```markdown
# Zen Agent v0.5 Operator Guide

## Purpose

Explain how operators inspect and control the `v0.5` channel, stewardship, and autonomy surfaces through service-owned CLI/TUI/gRPC entry points.

## Channel Control

Use:

```bash
zen-agent-cli channel list
zen-agent-cli channel test feishu.default
zen-agent-cli channel test email.default
zen-agent-cli channel submit feishu.default msg-1 thread-1 user-1 "hello from channel"
zen-agent-cli channel threads
zen-agent-cli channel delivery 20
```

Verify:

- channel state remains service-owned
- thread binding points to a service-owned session
- delivery attempts show diagnostics rather than mutating task truth

## Stewardship Control

Use:

```bash
zen-agent-cli stewardship goal create "Track reply" "Prepare a draft after response" "Draft only in explicit scope"
zen-agent-cli stewardship goal list --limit 20
zen-agent-cli stewardship follow-up create <goal_id> <session_id> "Prepare draft"
zen-agent-cli stewardship follow-up explain <follow_up_id>
zen-agent-cli stewardship trigger create-time <goal_id> <follow_up_id> 2026-05-14T09:00:00Z
zen-agent-cli stewardship trigger tick --limit 20
zen-agent-cli stewardship trigger resume <follow_up_id> --reason "operator resumed"
zen-agent-cli stewardship memory list <goal_id> --limit 20
```

Verify follow-ups become ready/explainable through service-owned state and do not auto-send channel messages or auto-run tools on their own.

## Autonomy Control

Use:

```bash
zen-agent-cli autonomy level set default ASK_BEFORE_ACTION
zen-agent-cli autonomy level get default
zen-agent-cli autonomy delegation grant default <goal_id> SCOPED_AUTO_ACTION --action DRAFT_RESPONSE --channel feishu.default --expires-at 2026-05-14T10:00:00Z --reason "bounded draft delegation"
zen-agent-cli autonomy decide default DRAFT_RESPONSE --goal-id <goal_id> --channel feishu.default --reason "release validation"
zen-agent-cli autonomy audit list default --limit 20
zen-agent-cli autonomy delegation revoke <delegation_scope_id> --reason "operator revoked"
```

Verify:

- `ASK_BEFORE_ACTION` escalates to approval
- `SCOPED_AUTO_ACTION` still requires active delegation coverage
- revocation blocks new autonomous action
- audit evidence is visible and precedes autonomous action

## Thin Client Boundary

- CLI/TUI do not read SQLite directly.
- Channel adapters do not create runtime truth directly.
- Follow-up resume and autonomy decisions remain service-owned.

## Release Validation Commands

List the focused `v0.5` commands from the release closure document plus `cargo test -q`.
```

**Step 2: Create known limitations**

Create `docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md` with at least these limitations:

```markdown
# Zen Agent v0.5 Known Limitations

## Purpose

Freeze the `v0.5` residual limitations so the release is not misread as full Hermes parity or unrestricted autonomous assistant behavior.

## Limitations

- `v0.5` is a local single-user multi-channel/stewardship/autonomy baseline, not a multi-tenant assistant platform.
- Feishu and Email are frozen as bounded adapter contracts; if real network transport is absent, document them as no-network pilot/contract surfaces rather than production integrations.
- Channel adapter failure affects delivery diagnostics only and does not repair or rewrite task truth.
- Attachment handling remains minimal; unsupported payloads should be skipped or escalated rather than interpreted as rich multimodal support.
- Active stewardship is bounded by explicit goals, follow-ups, watch triggers, and manual/operator-visible resume semantics.
- `SCOPED_AUTO_ACTION` is still constrained by approval policy, channel scope, tool scope, time scope, and audit-write success.
- `v0.5` does not add browser, voice, ACP, MCP, plugin marketplace, enterprise governance, or unbounded recurring autonomous workflows.
- CLI/TUI remain thin clients and do not own channel/stewardship/autonomy truth.
```

**Step 3: Commit**

```bash
git add docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md
git commit -m "docs: add v0.5 operator guide and limitations"
```

## Task 3: Update Compatibility Matrix And v0.5 Milestone Backlinks

**Files:**

- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- Modify: `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`

**Step 1: Update the compatibility matrix for v0.5 reality**

In `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`, update the matrix so `v0.5` is no longer described as simply deferred. Add or revise rows to cover:

- `multi-platform assistant` -> narrow local replacement in `v0.5` via Feishu/Email multi-channel ingress, thread binding, and delivery diagnostics
- `active task stewardship` -> narrow local replacement in `v0.5` via explicit goals, follow-ups, watch triggers, and goal memory links
- `safe autonomy contract` -> narrow local replacement in `v0.5` via autonomy levels, delegation scopes, revocation, and audit trail
- `browser/voice/ACP/MCP` -> still deferred
- `plugin marketplace` / enterprise governance -> still deferred

Use wording that keeps parity claims conservative:

```markdown
| active task stewardship | explicit goal/follow-up/watch-trigger substrate | Narrow local replacement in v0.5 | Use service-owned stewardship controls; no unbounded autonomous scheduler | `crates/zen-agent-app/tests/stewardship_smoke.rs` |
| safe autonomy contract | autonomy level + delegation scope + revocation + audit trail | Narrow local replacement in v0.5 | Use bounded delegation and audit-backed action checks; do not claim unrestricted autonomy | `crates/zen-agent-app/tests/autonomy_policy_smoke.rs` |
```

**Step 2: Update the v0.5 milestone document after docs/tests are ready**

In `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`:

- replace `V0.5-M4` status `未开始` with a landed summary only after Tasks 4 and 5 pass
- replace the placeholder implementation-plan-only section with links to:
  - `docs/plans/v0.5/2026-05-14-v0-5-m4-release-closure-multi-channel-stewardship-autonomy-implementation-plan.md`
  - `docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md`
  - `docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md`
  - `docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md`
- keep the M4 scope limited to release closure and validation

**Step 3: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md
git commit -m "docs: link v0.5 release closure artifacts"
```

## Task 4: Extend v0.5 Release Validation Smoke

**Files:**

- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Step 1: Write the failing v0.5 release smoke test**

Add a new test to `bins/zen-agent-service/tests/release_closure_smoke.rs`:

```rust
#[tokio::test]
async fn v0_5_release_validation_covers_channel_stewardship_and_autonomy_surfaces() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    assert!(status.contains("ListChannels"));
    assert!(status.contains("CreateStewardshipGoal"));
    assert!(status.contains("SetAutonomyLevel"));

    let channels = zen_agent_cli::run_channel_list_command(endpoint.clone()).await?;
    assert!(channels.contains("feishu.default"));
    assert!(channels.contains("email.default"));

    let test = zen_agent_cli::run_channel_test_command(endpoint.clone(), "feishu.default".to_owned()).await?;
    assert!(test.contains("CONTRACT_READY"));

    let submit = zen_agent_cli::run_channel_submit_command(
        endpoint.clone(),
        "feishu.default".to_owned(),
        "msg-1".to_owned(),
        "thread-1".to_owned(),
        "user-1".to_owned(),
        "hello from release validation".to_owned(),
    ).await?;
    let session_id = extract_field(&submit, "session_id");

    let goal = zen_agent_cli::run_stewardship_goal_create_command(
        endpoint.clone(),
        "Track reply".to_owned(),
        "Draft after follow-up".to_owned(),
        "Draft only".to_owned(),
    ).await?;
    let goal_id = extract_field(&goal, "goal_id");

    let level = zen_agent_cli::run_autonomy_level_set_command(
        endpoint.clone(),
        "default".to_owned(),
        "ASK_BEFORE_ACTION".to_owned(),
    ).await?;
    assert!(level.contains("ASK_BEFORE_ACTION"));

    let tui = zen_agent_tui::run_autonomy_status_once_for_test(
        endpoint.clone(),
        "default".to_owned(),
    ).await?;
    assert!(tui.contains("ASK_BEFORE_ACTION"));

    let audit = zen_agent_cli::run_autonomy_audit_list_command(
        endpoint,
        "default".to_owned(),
        20,
    ).await?;
    assert!(audit.contains("LEVEL_SET"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

**Step 2: Run the test to verify it fails**

Run: `cargo test -p zen-agent-service --test release_closure_smoke v0_5_release_validation_covers_channel_stewardship_and_autonomy_surfaces -q`

Expected: FAIL because the `v0.5` validation coverage and/or helper assertions are not present yet.

**Step 3: Implement the minimal release validation coverage**

Refine the test until it validates the public release contract without introducing new runtime behavior:

- status shell includes v0.5 control-plane RPCs
- channel list/test/submit surfaces work from CLI helpers
- stewardship goal creation/listing works against the service-owned store
- autonomy level/audit surfaces work and remain explainable
- optional TUI snapshot confirms thin-client rendering of autonomy facts

Keep the test conservative: do not simulate unsupported real network delivery or undocumented autonomous background work.

**Step 4: Run the focused release smoke test**

Run: `cargo test -p zen-agent-service --test release_closure_smoke -q`

Expected: PASS with older release-closure tests still green and the new `v0.5` release validation test passing.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs
git commit -m "test: add v0.5 release validation smoke"
```

## Task 5: Extend Docs Contract Smoke And Freeze M4 Verification

**Files:**

- Modify: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`
- Modify: `docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md`
- Modify: `docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md`

**Step 1: Write the failing docs contract smoke test**

Add a new test to `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`:

```rust
#[test]
fn v0_5_release_closure_links_channel_stewardship_autonomy_evidence_limitations_and_contracts() {
    let closure =
        read_workspace_file("docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md");
    let milestones = read_workspace_file(
        "docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md",
    );
    let design = read_workspace_file("docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-design.md");
    let operator =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5-operator-guide.md");
    let limitations =
        read_workspace_file("docs/operations/2026-05-14-zen-agent-v0.5-known-limitations.md");
    let matrix =
        read_workspace_file("docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md");

    assert!(closure.contains("## Closed Release Contract"));
    assert!(closure.contains("## Milestone Evidence"));
    assert!(closure.contains("V0.5-M1"));
    assert!(closure.contains("V0.5-M4"));
    assert!(closure.contains("channel"));
    assert!(closure.contains("stewardship"));
    assert!(closure.contains("autonomy"));
    assert!(closure.contains("v0.6 Entry Criteria"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-release-closure.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-operator-guide.md"));
    assert!(milestones.contains("2026-05-14-zen-agent-v0.5-known-limitations.md"));
    assert!(design.contains("release closure"));
    assert!(operator.contains("## Channel Control"));
    assert!(operator.contains("## Stewardship Control"));
    assert!(operator.contains("## Autonomy Control"));
    assert!(limitations.contains("browser, voice, ACP, MCP"));
    assert!(matrix.contains("active task stewardship"));
    assert!(matrix.contains("safe autonomy contract"));
}
```

**Step 2: Run the docs contract smoke to verify it fails**

Run: `cargo test -p zen-agent-service --test phase5_release_contract_smoke v0_5_release_closure_links_channel_stewardship_autonomy_evidence_limitations_and_contracts -q`

Expected: FAIL because the new docs and matrix links are not fully aligned yet.

**Step 3: Make docs consistent and freeze verification status**

- finish Task 1 and Task 2 documents
- finish Task 3 matrix/milestone backlinks
- update `docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md` `Verification Status` section from `Pending` to a dated passed summary after all focused and full commands succeed
- in the milestones doc, mark `V0.5-M4` landed with a concise summary of release closure, operator guide, known limitations, compatibility matrix, release smoke, and docs contract smoke

Recommended verification summary:

```markdown
2026-05-14 release verification passed:

- focused M1-M3 channel/stewardship/autonomy tests passed
- v0.5 release validation smoke passed
- docs contract smoke passed
- full workspace smoke passed: `cargo test -q`
```

**Step 4: Run the focused and full verification commands**

Run:

```bash
cargo test -p zen-agent-app --test channel_ingress_smoke -q
cargo test -p zen-agent-app --test stewardship_smoke -q
cargo test -p zen-agent-app --test autonomy_policy_smoke -q
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test phase5_release_contract_smoke -q
cargo test -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase5_release_contract_smoke.rs docs/architecture/v0.5/2026-05-14-zen-agent-v0.5-release-closure.md docs/architecture/v0.5/2026-05-13-zen-agent-v0.5-development-milestones.md
git commit -m "docs: freeze v0.5 release closure baseline"
```

