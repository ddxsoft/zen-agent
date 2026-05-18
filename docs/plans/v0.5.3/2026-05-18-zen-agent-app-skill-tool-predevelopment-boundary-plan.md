# Zen Agent App Skill Tool Predevelopment Boundary Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Establish a stable bounded-context boundary for `skill` and `tool` development inside `crates/zen-agent-app` so future feature work stops accumulating inside `session_runtime.rs`.

**Architecture:** Keep the existing `zen-agent-app` bounded-context structure, but force `tool execution` to converge on `task`, `skill lifecycle` to converge on `learning`, `catalog/discovery` to converge on `extensions`, and `runtime skill injection` to remain only a `session` concern. This is a predevelopment boundary plan, not a full app rewrite, so it intentionally trims only the code paths that would otherwise keep pushing new feature logic back into the legacy runtime.

**Tech Stack:** Rust workspace, Tokio async runtime, `anyhow`, `zen-agent-domain`, `zen-agent-ports`, `zen-agent-adapters`, SQLite-backed app tests, `cargo test`, Markdown plans.

## References

- App crate root: `crates/zen-agent-app/src/lib.rs`
- Legacy runtime: `crates/zen-agent-app/src/session_runtime.rs`
- Session orchestration: `crates/zen-agent-app/src/session/service.rs`, `crates/zen-agent-app/src/session/workflow/submit_prompt.rs`, `crates/zen-agent-app/src/session/workflow/replay.rs`, `crates/zen-agent-app/src/session/workflow/turn_loop.rs`
- Task bounded context: `crates/zen-agent-app/src/task/service.rs`, `crates/zen-agent-app/src/task/workflow/tool_calls.rs`, `crates/zen-agent-app/src/task/workflow/approvals.rs`, `crates/zen-agent-app/src/task/workflow/background_jobs.rs`
- Learning bounded context: `crates/zen-agent-app/src/learning/service.rs`, `crates/zen-agent-app/src/learning/workflow/experience.rs`, `crates/zen-agent-app/src/learning/workflow/skill_candidate.rs`
- Extensions bounded context: `crates/zen-agent-app/src/extensions/service.rs`, `crates/zen-agent-app/src/extensions/snapshot.rs`
- Current flat skill helper: `crates/zen-agent-app/src/skill_context.rs`
- Main smoke tests: `crates/zen-agent-app/tests/*.rs`

## Problem Statement

The bounded-context refactor created the right module tree, but `skill` and `tool` ownership is still not fully closed:

- `tool` snapshots and façade APIs already live under `task`, but core tool execution helpers still remain inside `session_runtime.rs`.
- `skill` lifecycle snapshots and façades already live under `learning`, but registry/version state changes are still partly owned by the legacy runtime.
- `session` still contains legitimate runtime assembly logic for memory, transcript, and active skill blocks, but there is no explicit red line separating "session consumes skill context" from "session owns skill lifecycle".
- `skill_context.rs` still exists as a crate-top flat file, which keeps runtime skill injection visually outside the `session` bounded context.

If future `skill` and `tool` features are implemented before tightening these boundaries, new code will continue landing in `session_runtime.rs` and `session` orchestration modules, recreating the coupling the refactor was meant to remove.

## Predevelopment Boundary Line

This plan establishes a "good enough to build safely" boundary, not a theoretical end-state for the whole crate.

### Tool Boundary

All new logic for the following concerns must live in `task`:

- tool call lifecycle
- tool execution
- approval flow
- background jobs triggered by tool execution
- tool result persistence
- tool diagnostics and projections

`session` may invoke tool-related flows through `task`, but must not own their business rules.

### Skill Lifecycle Boundary

All new logic for the following concerns must live in `learning`:

- learning intent to skill candidate conversion
- skill candidate dedupe and update rules
- candidate review and state transitions
- registry entry creation
- skill version activation, rollback, disable, retire

`session` may read active skill context, but must not own any skill lifecycle state mutation logic.

### Skill Runtime Injection Boundary

`session` is allowed to own only:

- prompt assembly
- replay assembly
- memory plus transcript plus skill context composition
- active skill block injection into model inputs

`session` is not allowed to own:

- skill candidate generation rules
- registry entry transition rules
- rollout policy rules

### Catalog and Discovery Boundary

`extensions` owns only:

- external capability listing
- gateway, plugin, and skill catalog read models
- metadata used to discover available tools or skills

`extensions` must not take over runtime execution or lifecycle mutation logic.

## Target File Ownership

### `task`

- `crates/zen-agent-app/src/task/service.rs`
- `crates/zen-agent-app/src/task/snapshot.rs`
- `crates/zen-agent-app/src/task/workflow/lifecycle.rs`
- `crates/zen-agent-app/src/task/workflow/tool_calls.rs`
- `crates/zen-agent-app/src/task/workflow/approvals.rs`
- `crates/zen-agent-app/src/task/workflow/background_jobs.rs`
- `crates/zen-agent-app/src/task/diagnostics.rs`

### `learning`

- `crates/zen-agent-app/src/learning/service.rs`
- `crates/zen-agent-app/src/learning/snapshot.rs`
- `crates/zen-agent-app/src/learning/workflow/experience.rs`
- `crates/zen-agent-app/src/learning/workflow/intent_routing.rs`
- `crates/zen-agent-app/src/learning/workflow/profile_projection.rs`
- `crates/zen-agent-app/src/learning/workflow/skill_candidate.rs`
- `crates/zen-agent-app/src/learning/workflow/skill_registry.rs`
- `crates/zen-agent-app/src/learning/workflow/skill_rollout.rs`

### `session`

- `crates/zen-agent-app/src/session/service.rs`
- `crates/zen-agent-app/src/session/snapshot.rs`
- `crates/zen-agent-app/src/session/workflow/submit_prompt.rs`
- `crates/zen-agent-app/src/session/workflow/replay.rs`
- `crates/zen-agent-app/src/session/workflow/turn_loop.rs`
- `crates/zen-agent-app/src/session/workflow/resume_interrupt.rs`
- `crates/zen-agent-app/src/session/workflow/skill_context.rs`

### `extensions`

- `crates/zen-agent-app/src/extensions/service.rs`
- `crates/zen-agent-app/src/extensions/api.rs`
- `crates/zen-agent-app/src/extensions/snapshot.rs`

## Non-Goals

- Do not split additional crates.
- Do not rename every snapshot or request type in the app crate.
- Do not attempt to empty `session_runtime.rs` completely in this pass.
- Do not reorganize the full test tree unless required by the touched feature surface.
- Do not let this plan expand into a generic "finish all refactoring" program.

## Task Plan

### Task 1: Move Runtime Skill Context Into `session`

**Files:**
- Create: `crates/zen-agent-app/src/session/workflow/skill_context.rs`
- Modify: `crates/zen-agent-app/src/session/workflow/submit_prompt.rs`
- Modify: `crates/zen-agent-app/src/session/mod.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Delete: `crates/zen-agent-app/src/skill_context.rs`
- Test: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: Write the failing test**

Add or extend a focused assertion in `crates/zen-agent-app/tests/submit_prompt_smoke.rs` that exercises prompt assembly with active skill blocks through the public session entrypoint.

**Step 2: Run test to verify baseline behavior**

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke -q`

Expected: PASS before the move, giving a safety check for behavior preservation.

**Step 3: Create the session-local skill context module**

Move the contents of `crates/zen-agent-app/src/skill_context.rs` into `crates/zen-agent-app/src/session/workflow/skill_context.rs` with the same behavior and visibility narrowed to the session context where possible.

**Step 4: Update session imports**

Change `crates/zen-agent-app/src/session/workflow/submit_prompt.rs` to import the renderer from `session::workflow::skill_context` instead of the crate-top flat module.

**Step 5: Update module declarations**

Expose the new module in `crates/zen-agent-app/src/session/mod.rs`, remove the old `skill_context` declaration from `crates/zen-agent-app/src/lib.rs`, and delete `crates/zen-agent-app/src/skill_context.rs`.

**Step 6: Run the targeted test**

Run: `cargo test -p zen-agent-app --test submit_prompt_smoke -q`

Expected: PASS

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/session/workflow/skill_context.rs crates/zen-agent-app/src/session/workflow/submit_prompt.rs crates/zen-agent-app/src/session/mod.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs
git commit -m "refactor: move runtime skill context into session workflow"
```

### Task 2: Close Tool Execution Ownership Under `task`

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/task/service.rs`
- Modify: `crates/zen-agent-app/src/task/workflow/tool_calls.rs`
- Modify: `crates/zen-agent-app/src/task/workflow/approvals.rs`
- Modify: `crates/zen-agent-app/src/task/workflow/background_jobs.rs`
- Modify: `crates/zen-agent-app/src/task/diagnostics.rs`
- Test: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`

**Step 1: Write the failing test**

Add focused assertions in the existing task-facing smoke tests so each one depends on the public `task()` façade entrypoint rather than calling the legacy runtime path directly where possible.

**Step 2: Run targeted tests to capture the baseline**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
```

Expected: PASS before migration.

**Step 3: Move tool execution helpers**

Move `session_runtime.rs` private helpers related to tool execution, tool result projection, and tool outcome shaping into `task/workflow/tool_calls.rs`.

**Step 4: Move approval helpers**

Move approval-specific helpers and state-transition support into `task/workflow/approvals.rs`.

**Step 5: Move background job helpers**

Move due-job execution and job-specific orchestration helpers into `task/workflow/background_jobs.rs`.

**Step 6: Make `task/service.rs` the sole app entrypoint**

Ensure the task façade owns the app-facing methods for tool calls, approvals, background jobs, and related diagnostics. `session` must call those paths rather than carrying their business rules.

**Step 7: Keep `session_runtime.rs` as a compatibility façade only**

Leave forwarding calls or narrow bridge methods in `session_runtime.rs`, but remove ownership of the migrated helpers.

**Step 8: Run targeted tests**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
```

Expected: PASS

**Step 9: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/task/service.rs crates/zen-agent-app/src/task/workflow/tool_calls.rs crates/zen-agent-app/src/task/workflow/approvals.rs crates/zen-agent-app/src/task/workflow/background_jobs.rs crates/zen-agent-app/src/task/diagnostics.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/background_job_runtime_smoke.rs
git commit -m "refactor: move tool execution ownership into task"
```

### Task 3: Close Skill Lifecycle Ownership Under `learning`

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/learning/service.rs`
- Modify: `crates/zen-agent-app/src/learning/workflow/experience.rs`
- Modify: `crates/zen-agent-app/src/learning/workflow/skill_candidate.rs`
- Create: `crates/zen-agent-app/src/learning/workflow/skill_registry.rs`
- Create: `crates/zen-agent-app/src/learning/workflow/skill_rollout.rs`
- Test: `crates/zen-agent-app/tests/learning_projection_smoke.rs`
- Test: `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs`

**Step 1: Write the failing test**

Add or extend focused tests that prove skill candidate review and registry version transitions are reachable through `learning()` façade APIs.

**Step 2: Run targeted tests to capture the baseline**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
```

Expected: PASS before migration.

**Step 3: Move candidate and registry rules**

Move remaining `skill candidate`, `registry entry`, and `version transition` helper logic out of `session_runtime.rs` into `learning/workflow/skill_candidate.rs`, `learning/workflow/skill_registry.rs`, and `learning/workflow/skill_rollout.rs`.

**Step 4: Keep experience extraction inside `learning`**

Ensure any skill-related learning-signal extraction remains owned by `learning/workflow/experience.rs`, not `session`.

**Step 5: Make `learning/service.rs` the sole lifecycle entrypoint**

All candidate review, import, activation, rollback, disable, and retire app APIs must flow through `learning/service.rs`.

**Step 6: Reduce `session_runtime.rs` to forwarding behavior**

Leave only narrow compatibility forwarding paths in the legacy runtime for the migrated skill lifecycle methods.

**Step 7: Run targeted tests**

Run:

```bash
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
```

Expected: PASS

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/learning/service.rs crates/zen-agent-app/src/learning/workflow/experience.rs crates/zen-agent-app/src/learning/workflow/skill_candidate.rs crates/zen-agent-app/src/learning/workflow/skill_registry.rs crates/zen-agent-app/src/learning/workflow/skill_rollout.rs crates/zen-agent-app/tests/learning_projection_smoke.rs crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs
git commit -m "refactor: move skill lifecycle ownership into learning"
```

### Task 4: Tighten Root Exports and Context Boundaries

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session/service.rs`
- Modify: `crates/zen-agent-app/src/task/service.rs`
- Modify: `crates/zen-agent-app/src/learning/service.rs`
- Modify: `crates/zen-agent-app/src/extensions/service.rs`
- Test: `crates/zen-agent-app/tests/app_smoke.rs`
- Test: `crates/zen-agent-app/tests/session_runtime_smoke.rs`

**Step 1: Write the failing test**

Add or extend assertions that the public crate API is still usable through bounded-context façades and that no new feature surface is exposed only through `SessionRuntimeAppService`.

**Step 2: Run targeted tests to capture the baseline**

Run:

```bash
cargo test -p zen-agent-app --test app_smoke -q
cargo test -p zen-agent-app --test session_runtime_smoke -q
```

Expected: PASS before cleanup.

**Step 3: Trim root exports**

Keep `SessionRuntimeAppService` for compatibility, but do not add or preserve new `skill` or `tool` app-facing exports from `session_runtime.rs` when the same types already belong to `task`, `learning`, `session`, or `extensions`.

**Step 4: Audit service dependencies**

Check that:

- `task` does not depend on `session`
- `learning` does not depend on `session`
- `session` may depend on `task`, `learning`, and `extensions`

If a reverse dependency exists, replace it with a bounded-context façade call or move the helper to the owning context.

**Step 5: Run targeted tests**

Run:

```bash
cargo test -p zen-agent-app --test app_smoke -q
cargo test -p zen-agent-app --test session_runtime_smoke -q
```

Expected: PASS

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session/service.rs crates/zen-agent-app/src/task/service.rs crates/zen-agent-app/src/learning/service.rs crates/zen-agent-app/src/extensions/service.rs crates/zen-agent-app/tests/app_smoke.rs crates/zen-agent-app/tests/session_runtime_smoke.rs
git commit -m "refactor: tighten skill and tool context boundaries"
```

### Task 5: Full Verification And Acceptance Gate

**Files:**
- Modify: `docs/plans/v0.5.3/2026-05-18-zen-agent-app-skill-tool-predevelopment-boundary-plan.md`
- Test: `crates/zen-agent-app/tests/*.rs`

**Step 1: Run focused regression**

Run:

```bash
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
cargo test -p zen-agent-app --test app_smoke -q
cargo test -p zen-agent-app --test session_runtime_smoke -q
```

Expected: PASS

**Step 2: Run full crate verification**

Run:

```bash
cargo test -p zen-agent-app --lib -q
cargo test -p zen-agent-app -q
```

Expected: PASS

**Step 3: Update the plan with outcomes**

Record any deviations, follow-up debt, or intentionally deferred cleanup in this plan file before closing the effort.

**Step 4: Commit**

```bash
git add docs/plans/v0.5.3/2026-05-18-zen-agent-app-skill-tool-predevelopment-boundary-plan.md
git commit -m "docs: record skill tool boundary verification results"
```

## Acceptance Criteria

The predevelopment boundary line is considered established only when all of the following are true:

- New `tool` feature work can be implemented under `task` without adding new business-rule helpers to `session_runtime.rs`.
- New `skill lifecycle` feature work can be implemented under `learning` without adding new business-rule helpers to `session_runtime.rs`.
- `session` owns only runtime orchestration, prompt assembly, replay assembly, and active skill context injection.
- `skill_context` no longer exists as a crate-top flat module.
- `extensions` remains a discovery and catalog surface, not a lifecycle or execution owner.
- The crate root does not introduce new `skill` or `tool` exports sourced from `session_runtime.rs` when a bounded-context owner already exists.
- `cargo test -p zen-agent-app -q` passes after the cleanup.

## Defer List

These items may still be valuable later, but must not block this predevelopment boundary effort:

- splitting `learning` registry and rollout logic into deeper submodules beyond the minimum needed for ownership clarity
- replacing all compatibility façade methods in `session_runtime.rs`
- regrouping every smoke test by bounded context directory
- additional workspace-level crate splits

## Recommended Execution Order

1. Task 1
2. Task 2
3. Task 3
4. Task 4
5. Task 5

This order minimizes risk by first moving the smallest flat skill helper, then closing the `tool` execution boundary, then closing the `skill lifecycle` boundary, and only then tightening exports and running the full acceptance gate.

## Execution Outcomes

### 2026-05-18 implementation notes

Completed:

- `Task 1` moved the runtime skill context renderer from crate-top `skill_context.rs` into `session/workflow/skill_context.rs`, updated `submit_prompt` imports, removed the flat module, and added façade coverage in `submit_prompt_smoke.rs`.
- `Task 2` moved task-owned helper functions and snapshot builders for tool calls, approvals, and background jobs into `task/workflow/tool_calls.rs`, `task/workflow/approvals.rs`, and `task/workflow/background_jobs.rs`. The focused tool and approval smoke tests were also shifted toward the `task()` façade.
- `Task 3` moved skill candidate and registry helper ownership into `learning/workflow/skill_candidate.rs`, `learning/workflow/skill_registry.rs`, and `learning/workflow/skill_rollout.rs`. The focused learning and skill candidate smoke tests were shifted toward the `learning()` façade.
- `Task 4` tightened boundary verification by extending `app_smoke.rs` and `session_runtime_smoke.rs` so the composition root and compatibility runtime are both covered while keeping façade usage explicit.

Focused verification completed successfully:

```text
cargo test -p zen-agent-app --test submit_prompt_smoke -q
9 passed

cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
10 passed

cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
23 passed

cargo test -p zen-agent-app --test background_job_runtime_smoke -q
7 passed

cargo test -p zen-agent-app --test learning_projection_smoke -q
8 passed

cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
3 passed

cargo test -p zen-agent-app --test skill_lifecycle_smoke -q
4 passed

cargo test -p zen-agent-app --test app_smoke -q
3 passed

cargo test -p zen-agent-app --test session_runtime_smoke -q
4 passed
```

Additional verification:

```text
cargo test -p zen-agent-app --lib -q
1 passed
```

Full crate verification was completed after clearing workspace build artifacts and freeing disk space:

```text
cargo test -p zen-agent-app -q
PASS
```

Verification note:

- Earlier reruns in this implementation pass were blocked by Windows linker and disk-space failures (`LNK1318`, `LNK1108`, and `no space on device`) caused by saturated workspace build directories.
- After clearing workspace-local precompiled outputs and temporary target directories, the full crate rerun completed successfully.

Current boundary state:

- New runtime skill-context work now belongs under `session/workflow`.
- New tool execution helper logic can be added under `task/workflow/*` without extending the legacy helper surface in `session_runtime.rs`.
- New skill lifecycle helper logic can be added under `learning/workflow/*` without extending the legacy helper surface in `session_runtime.rs`.
- `ZenAgentApp` exposes bounded-context façades from the composition root, but `start_session` still begins from the compatibility runtime rather than the `session()` façade. That is an acceptable current-state compatibility choice, but it remains follow-up debt if a stricter façade-only public surface is desired later.
