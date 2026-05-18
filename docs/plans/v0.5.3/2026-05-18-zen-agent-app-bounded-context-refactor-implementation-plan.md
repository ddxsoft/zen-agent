# Zen Agent App Bounded Context Refactor Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Refactor `crates/zen-agent-app` from a flat, session-centric application crate into a bounded-context application layer with explicit ownership for session, task, memory, learning, channel, stewardship, autonomy, extensions, and shared wiring concerns.

**Architecture:** Keep the existing workspace layering (`domain -> ports -> adapters -> app`) intact, but split the `app` crate internally by product/behavioral context instead of accumulating everything inside `session_runtime.rs` and flat `src/` modules. Preserve runtime truth in the service-owned application layer, introduce a top-level composition root plus per-context service facades, and migrate snapshots, workflows, diagnostics, and helpers into context-local modules so orchestration remains explicit and dependency directions stay enforceable.

**Tech Stack:** Rust workspace, Tokio async runtime, `anyhow`, SQLite-backed adapters, `zen-agent-domain`, `zen-agent-ports`, `zen-agent-adapters`, existing smoke/integration tests under `crates/zen-agent-app/tests`, Markdown design/implementation plans, `cargo test`.

## References

- Current app entrypoint: `crates/zen-agent-app/src/lib.rs`
- Current monolith: `crates/zen-agent-app/src/session_runtime.rs`
- Current support modules: `crates/zen-agent-app/src/autonomy_policy.rs`, `crates/zen-agent-app/src/channel_delivery.rs`, `crates/zen-agent-app/src/channel_ingress.rs`, `crates/zen-agent-app/src/context_recovery.rs`, `crates/zen-agent-app/src/follow_up_scheduler.rs`, `crates/zen-agent-app/src/learning_projection.rs`, `crates/zen-agent-app/src/memory_context.rs`, `crates/zen-agent-app/src/profile_projection.rs`, `crates/zen-agent-app/src/prompt_assembly.rs`, `crates/zen-agent-app/src/service_shell.rs`, `crates/zen-agent-app/src/skill_candidate_pipeline.rs`, `crates/zen-agent-app/src/skill_context.rs`, `crates/zen-agent-app/src/stewardship.rs`, `crates/zen-agent-app/src/transcript_projection.rs`
- Main app smoke tests: `crates/zen-agent-app/tests/*.rs`
- Current crate manifest: `crates/zen-agent-app/Cargo.toml`

## Current State Summary

The current `zen-agent-app` crate already has the correct outer architectural layer, but its internal structure has regressed into a single large application-runtime file plus a set of flat support modules:

- `crates/zen-agent-app/src/session_runtime.rs` is roughly 470 KB and mixes request/response DTOs, snapshots, long-running orchestration, state transitions, projection helpers, parsing helpers, diagnostics, and support utilities.
- `crates/zen-agent-app/src/lib.rs` acts as both public export surface and test/service builder host, which couples production API shape to test fixture shape.
- `src/` is organized as a list of loose files rather than as bounded contexts, so methods from stewardship, channel, autonomy, memory, learning, task, and session concerns are all effectively co-owned by `SessionRuntimeAppService`.
- Tests are broad smoke tests, but they are not grouped by bounded context, which raises the blast radius of changes and makes ownership less obvious.

This refactor does not change the workspace-level layering. It changes only the internal structure and ownership model of `zen-agent-app`.

## Target Bounded Context Architecture

The refactored `crates/zen-agent-app/src/` tree should converge to:

```text
crates/zen-agent-app/src/
  lib.rs
  app/
    mod.rs
    runtime.rs
    wiring.rs
    test_builders.rs

  session/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      submit_prompt.rs
      resume_interrupt.rs
      turn_loop.rs
      replay.rs
    diagnostics.rs

  task/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      lifecycle.rs
      tool_calls.rs
      approvals.rs
      background_jobs.rs
    diagnostics.rs

  memory/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      write.rs
      evidence_ingestion.rs
      retrieval.rs
    diagnostics.rs

  learning/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      experience.rs
      intent_routing.rs
      profile_projection.rs
      skill_candidate.rs
    diagnostics.rs

  channel/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      ingress.rs
      binding.rs
      delivery.rs
    diagnostics.rs

  stewardship/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      goals.rs
      follow_ups.rs
      schedules.rs
      watch_triggers.rs
    diagnostics.rs

  autonomy/
    mod.rs
    api.rs
    service.rs
    snapshot.rs
    workflow/
      decisions.rs
      delegation.rs
      audit.rs

  extensions/
    mod.rs
    api.rs
    service.rs
    snapshot.rs

  shared/
    mod.rs
    time.rs
    hashes.rs
    parsing.rs
    formatting.rs
    ids.rs
```

## Context Ownership Rules

### `app`

- Owns composition only.
- Builds concrete services from stores, catalogs, guards, model adapters, and executors.
- Hosts compatibility shims and test builders during the transition.

### `session`

- Owns session lifecycle, prompt entry, transcript replay, interrupt/resume, and session-facing diagnostics.
- May orchestrate other contexts.
- Must not own domain rules for memory, learning, channel, stewardship, or autonomy.

### `task`

- Owns task lifecycle, runtime event append/transition behavior, tool calls, approval flow, background jobs, and task-facing diagnostics.
- Must become the owner of task/tool/approval/background-job snapshots.

### `memory`

- Owns memory writes, memory evidence ingestion, retrieval, prompt enrichment inputs, and memory-specific diagnostics.

### `learning`

- Owns experience extraction, learning intent review/routing, profile fact projection, skill candidate flow, skill registry state, and learning-specific diagnostics.

### `channel`

- Owns channel catalog seeding, transport test/poll, ingress, identity/thread binding, egress queueing, and delivery outcomes.

### `stewardship`

- Owns stewardship goals, follow-ups, schedule intents, recurring triggers, scheduled automation runs, goal memory links, and aggregated stewardship diagnostics.

### `autonomy`

- Owns workspace autonomy level, delegation scopes, autonomy decision flow, and audit event read/write behavior.

### `extensions`

- Owns extension listing and gateway/plugin/skill catalog read models.

### `shared`

- Owns only pure helpers with no store access and no cross-context lifecycle behavior.

## Dependency Rules

The refactor must preserve a directional dependency graph:

- `session` may depend on `task`, `memory`, `learning`, `channel`, `stewardship`, `autonomy`, and `extensions`.
- `task`, `memory`, `learning`, `channel`, `stewardship`, `autonomy`, and `extensions` must not depend on `session`.
- `snapshot.rs` files may depend on `domain` and `shared`, but not on stores.
- `diagnostics.rs` files may query stores but must not mutate runtime truth.
- `workflow/` modules may orchestrate store/service calls.
- `policy` or helper-style modules must remain pure functions.

## File-Level Migration Checklist

### New Files To Create

- `crates/zen-agent-app/src/app/mod.rs`
- `crates/zen-agent-app/src/app/runtime.rs`
- `crates/zen-agent-app/src/app/wiring.rs`
- `crates/zen-agent-app/src/app/test_builders.rs`
- `crates/zen-agent-app/src/session/mod.rs`
- `crates/zen-agent-app/src/session/api.rs`
- `crates/zen-agent-app/src/session/service.rs`
- `crates/zen-agent-app/src/session/snapshot.rs`
- `crates/zen-agent-app/src/session/workflow/submit_prompt.rs`
- `crates/zen-agent-app/src/session/workflow/resume_interrupt.rs`
- `crates/zen-agent-app/src/session/workflow/turn_loop.rs`
- `crates/zen-agent-app/src/session/workflow/replay.rs`
- `crates/zen-agent-app/src/session/diagnostics.rs`
- `crates/zen-agent-app/src/task/mod.rs`
- `crates/zen-agent-app/src/task/api.rs`
- `crates/zen-agent-app/src/task/service.rs`
- `crates/zen-agent-app/src/task/snapshot.rs`
- `crates/zen-agent-app/src/task/workflow/lifecycle.rs`
- `crates/zen-agent-app/src/task/workflow/tool_calls.rs`
- `crates/zen-agent-app/src/task/workflow/approvals.rs`
- `crates/zen-agent-app/src/task/workflow/background_jobs.rs`
- `crates/zen-agent-app/src/task/diagnostics.rs`
- `crates/zen-agent-app/src/memory/mod.rs`
- `crates/zen-agent-app/src/memory/api.rs`
- `crates/zen-agent-app/src/memory/service.rs`
- `crates/zen-agent-app/src/memory/snapshot.rs`
- `crates/zen-agent-app/src/memory/workflow/write.rs`
- `crates/zen-agent-app/src/memory/workflow/evidence_ingestion.rs`
- `crates/zen-agent-app/src/memory/workflow/retrieval.rs`
- `crates/zen-agent-app/src/memory/diagnostics.rs`
- `crates/zen-agent-app/src/learning/mod.rs`
- `crates/zen-agent-app/src/learning/api.rs`
- `crates/zen-agent-app/src/learning/service.rs`
- `crates/zen-agent-app/src/learning/snapshot.rs`
- `crates/zen-agent-app/src/learning/workflow/experience.rs`
- `crates/zen-agent-app/src/learning/workflow/intent_routing.rs`
- `crates/zen-agent-app/src/learning/workflow/profile_projection.rs`
- `crates/zen-agent-app/src/learning/workflow/skill_candidate.rs`
- `crates/zen-agent-app/src/learning/diagnostics.rs`
- `crates/zen-agent-app/src/channel/mod.rs`
- `crates/zen-agent-app/src/channel/api.rs`
- `crates/zen-agent-app/src/channel/service.rs`
- `crates/zen-agent-app/src/channel/snapshot.rs`
- `crates/zen-agent-app/src/channel/workflow/ingress.rs`
- `crates/zen-agent-app/src/channel/workflow/binding.rs`
- `crates/zen-agent-app/src/channel/workflow/delivery.rs`
- `crates/zen-agent-app/src/channel/diagnostics.rs`
- `crates/zen-agent-app/src/stewardship/mod.rs`
- `crates/zen-agent-app/src/stewardship/api.rs`
- `crates/zen-agent-app/src/stewardship/service.rs`
- `crates/zen-agent-app/src/stewardship/snapshot.rs`
- `crates/zen-agent-app/src/stewardship/workflow/goals.rs`
- `crates/zen-agent-app/src/stewardship/workflow/follow_ups.rs`
- `crates/zen-agent-app/src/stewardship/workflow/schedules.rs`
- `crates/zen-agent-app/src/stewardship/workflow/watch_triggers.rs`
- `crates/zen-agent-app/src/stewardship/diagnostics.rs`
- `crates/zen-agent-app/src/autonomy/mod.rs`
- `crates/zen-agent-app/src/autonomy/api.rs`
- `crates/zen-agent-app/src/autonomy/service.rs`
- `crates/zen-agent-app/src/autonomy/snapshot.rs`
- `crates/zen-agent-app/src/autonomy/workflow/decisions.rs`
- `crates/zen-agent-app/src/autonomy/workflow/delegation.rs`
- `crates/zen-agent-app/src/autonomy/workflow/audit.rs`
- `crates/zen-agent-app/src/extensions/mod.rs`
- `crates/zen-agent-app/src/extensions/api.rs`
- `crates/zen-agent-app/src/extensions/service.rs`
- `crates/zen-agent-app/src/extensions/snapshot.rs`
- `crates/zen-agent-app/src/shared/mod.rs`
- `crates/zen-agent-app/src/shared/time.rs`
- `crates/zen-agent-app/src/shared/hashes.rs`
- `crates/zen-agent-app/src/shared/parsing.rs`
- `crates/zen-agent-app/src/shared/formatting.rs`
- `crates/zen-agent-app/src/shared/ids.rs`

### Existing Files To Shrink Or Rehome

- Modify: `crates/zen-agent-app/src/lib.rs`
  - Reduce to module declarations, curated public exports, and temporary compatibility re-exports.
  - Move test service builders and fault-injection fixtures into `app/test_builders.rs`.
- Modify then delete in phases: `crates/zen-agent-app/src/session_runtime.rs`
  - First turn into a forwarding compatibility facade.
  - Eventually remove after call sites and tests stop importing it directly.
- Modify or move:
  - `crates/zen-agent-app/src/autonomy_policy.rs` -> rehome into `autonomy/`
  - `crates/zen-agent-app/src/channel_delivery.rs` -> rehome into `channel/`
  - `crates/zen-agent-app/src/channel_ingress.rs` -> rehome into `channel/`
  - `crates/zen-agent-app/src/context_recovery.rs` -> rehome into `session/workflow/replay.rs`
  - `crates/zen-agent-app/src/follow_up_scheduler.rs` -> rehome into `stewardship/workflow/schedules.rs`
  - `crates/zen-agent-app/src/learning_projection.rs` -> rehome into `learning/workflow/experience.rs`
  - `crates/zen-agent-app/src/memory_context.rs` -> split across `memory/workflow/retrieval.rs` and `session/workflow/submit_prompt.rs`
  - `crates/zen-agent-app/src/profile_projection.rs` -> rehome into `learning/workflow/profile_projection.rs`
  - `crates/zen-agent-app/src/prompt_assembly.rs` -> rehome into `session/workflow/submit_prompt.rs` or `session/workflow/replay.rs`
  - `crates/zen-agent-app/src/service_shell.rs` -> either retain as a thin facade or move under `app/` depending on downstream dependency shape
  - `crates/zen-agent-app/src/skill_candidate_pipeline.rs` -> rehome into `learning/workflow/skill_candidate.rs`
  - `crates/zen-agent-app/src/skill_context.rs` -> rehome into `extensions/` or `session/` depending on attachment semantics
  - `crates/zen-agent-app/src/stewardship.rs` -> rehome into `stewardship/snapshot.rs` and `stewardship/service.rs`
  - `crates/zen-agent-app/src/transcript_projection.rs` -> rehome into `session/workflow/replay.rs`

### Tests To Reorganize

- Create:
  - `crates/zen-agent-app/tests/session/`
  - `crates/zen-agent-app/tests/task/`
  - `crates/zen-agent-app/tests/memory/`
  - `crates/zen-agent-app/tests/learning/`
  - `crates/zen-agent-app/tests/channel/`
  - `crates/zen-agent-app/tests/stewardship/`
  - `crates/zen-agent-app/tests/autonomy/`
  - `crates/zen-agent-app/tests/app/`
- Migrate existing top-level tests gradually rather than renaming all at once.

## Method Migration Mapping

The table below is the initial authoritative mapping for methods currently implemented in `crates/zen-agent-app/src/session_runtime.rs`.

| Current method / block | Destination module | Notes |
| --- | --- | --- |
| `start_session` | `session/service.rs` | Session lifecycle entrypoint |
| `create_session_record` | `session/service.rs` | Private session construction helper |
| `get_session` | `session/service.rs` | Read model query |
| `submit_prompt` | `session/workflow/submit_prompt.rs` | Thin entry wrapper over orchestration |
| `submit_prompt_with_skills` | `session/workflow/submit_prompt.rs` | Same workflow with skill attachments |
| `submit_gateway_prompt` | `session/workflow/submit_prompt.rs` | Session-owned ingress adapter path |
| `submit_prompt_for_session` | `session/workflow/submit_prompt.rs` | Internal orchestration root |
| `execute_model_turn_loop` | `session/workflow/turn_loop.rs` | High-value split point; keep orchestration only |
| `persist_assistant_turn_and_complete_task` | `session/workflow/turn_loop.rs` with task calls | Assistant completion orchestration |
| `interrupt_session` | `session/workflow/resume_interrupt.rs` | Session lifecycle control |
| `resume_session` | `session/workflow/resume_interrupt.rs` | Session lifecycle control |
| `get_session_transcript` | `session/workflow/replay.rs` | Transcript read/replay |
| `list_runtime_events_after` | `session/diagnostics.rs` | Session event query surface |
| `list_runtime_events_after_bounded` | `session/diagnostics.rs` | Session event query surface |
| `inspect_session` | `session/diagnostics.rs` | Session-level diagnostics aggregate |
| `inspect_session_diagnostics` | `session/diagnostics.rs` | Session-level diagnostics aggregate |
| `inspect_aggregated_diagnostics` | `session/diagnostics.rs` dispatching to contexts | Keep cross-context query orchestration here |
| `inspect_aggregated_diagnostics_for_session` | `session/diagnostics.rs` | |
| `inspect_aggregated_diagnostics_for_goal` | `stewardship/diagnostics.rs` | Stewardship-owned aggregate details |
| `inspect_aggregated_diagnostics_for_channel` | `channel/diagnostics.rs` | Channel-owned aggregate details |
| `create_stewardship_goal` | `stewardship/service.rs` | Goal command |
| `list_stewardship_goals` | `stewardship/service.rs` | Goal query |
| `get_stewardship_goal` | `stewardship/service.rs` | Goal query |
| `close_stewardship_goal` | `stewardship/service.rs` | Goal state transition |
| `create_follow_up` | `stewardship/service.rs` | Follow-up command |
| `list_follow_ups_for_goal` | `stewardship/service.rs` | Follow-up query |
| `get_follow_up` | `stewardship/service.rs` | Follow-up query |
| `cancel_follow_up` | `stewardship/service.rs` | Follow-up transition |
| `explain_follow_up` | `stewardship/diagnostics.rs` | Read-only explanation path |
| `create_schedule_intent` | `stewardship/service.rs` | Schedule command |
| `list_schedule_intents` | `stewardship/service.rs` | Schedule query |
| `get_schedule_intent` | `stewardship/service.rs` | Schedule query |
| `cancel_schedule_intent` | `stewardship/service.rs` | Schedule transition |
| `approve_schedule_intent` | `stewardship/service.rs` | Schedule transition |
| `activate_schedule_intent` | `stewardship/workflow/schedules.rs` | Activation workflow |
| `create_watch_trigger` | `stewardship/service.rs` | Trigger command |
| `list_watch_triggers_for_goal` | `stewardship/service.rs` | Trigger query |
| `get_watch_trigger` | `stewardship/service.rs` | Trigger query |
| `pause_recurring_trigger` | `stewardship/workflow/watch_triggers.rs` | Trigger transition |
| `resume_recurring_trigger` | `stewardship/workflow/watch_triggers.rs` | Trigger transition |
| `cancel_recurring_trigger` | `stewardship/workflow/watch_triggers.rs` | Trigger transition |
| `evaluate_follow_up_triggers` | `stewardship/workflow/watch_triggers.rs` | Scheduler/trigger evaluation |
| `execute_scheduled_automation_runs` | `stewardship/workflow/watch_triggers.rs` | Scheduled automation owner |
| `manual_resume_follow_up` | `stewardship/workflow/follow_ups.rs` | Manual resume path |
| `draft_resume_follow_up` | `stewardship/workflow/follow_ups.rs` | Draft resume path |
| `list_ready_follow_ups` | `stewardship/service.rs` | Query surface |
| `link_task_to_goal_memory` | `stewardship/service.rs` | Goal-memory linkage |
| `link_experience_to_goal_memory` | `stewardship/service.rs` | Goal-memory linkage |
| `link_memory_evidence_chunk_to_goal_memory` | `stewardship/service.rs` | Goal-memory linkage |
| `link_profile_fact_to_goal_memory` | `stewardship/service.rs` | Goal-memory linkage |
| `link_skill_version_to_goal_memory` | `stewardship/service.rs` | Goal-memory linkage |
| `list_goal_memory_links` | `stewardship/service.rs` | Query surface |
| `set_workspace_autonomy_level` | `autonomy/service.rs` | Command |
| `get_workspace_autonomy_level` | `autonomy/service.rs` | Query |
| `grant_delegation_scope` | `autonomy/service.rs` | Command |
| `revoke_delegation_scope` | `autonomy/service.rs` | Command |
| `list_delegation_scopes` | `autonomy/service.rs` | Query |
| `decide_autonomy` | `autonomy/workflow/decisions.rs` | Decision workflow |
| `list_autonomy_audit_events` | `autonomy/service.rs` | Query |
| `list_extensions` | `extensions/service.rs` | Read-only context |
| `ensure_builtin_channel_seeds` | `channel/service.rs` | Seed/init |
| `list_channels` | `channel/service.rs` | Query |
| `enable_channel_by_adapter_id` | `channel/service.rs` | Command |
| `disable_channel_by_adapter_id` | `channel/service.rs` | Command |
| `set_channel_enabled_by_adapter_id` | `channel/service.rs` | Private command helper |
| `test_channel_transport` | `channel/workflow/delivery.rs` | Adapter/transport diagnostics |
| `poll_channel_transport` | `channel/workflow/ingress.rs` | Ingress collection path |
| `submit_channel_ingress` | `channel/workflow/ingress.rs` | Ingress orchestration |
| `list_channel_identity_bindings` | `channel/service.rs` | Query |
| `approve_channel_binding` | `channel/workflow/binding.rs` | Review workflow |
| `reject_channel_binding` | `channel/workflow/binding.rs` | Review workflow |
| `reset_channel_identity_binding` | `channel/workflow/binding.rs` | Binding reset |
| `reset_channel_thread_binding` | `channel/workflow/binding.rs` | Binding reset |
| `rebind_channel_thread` | `channel/workflow/binding.rs` | Binding update |
| `list_channel_thread_bindings` | `channel/service.rs` | Query |
| `list_channel_binding_decisions` | `channel/service.rs` | Query |
| `list_channel_ingress_diagnostics` | `channel/diagnostics.rs` | Channel diagnostics |
| `queue_channel_assistant_response` | `channel/workflow/delivery.rs` | Egress queue owner |
| `list_channel_delivery_attempts` | `channel/service.rs` | Query |
| `tick_channel_delivery` | `channel/workflow/delivery.rs` | Delivery tick |
| `tick_channel_transport_delivery` | `channel/workflow/delivery.rs` | Delivery transport processing |
| `remember_user_memory` | `memory/service.rs` | Memory command |
| `remember_workspace_memory` | `memory/service.rs` | Memory command |
| `remember_session_memory` | `memory/service.rs` | Memory command |
| `list_memory_evidence_for_session` | `memory/service.rs` | Query |
| `list_memory_evidence_for_goal` | `memory/service.rs` with stewardship-aware filter | Query |
| `list_memory_evidence_for_workspace` | `memory/service.rs` | Query |
| `ingest_memory_evidence_for_test` | `memory/service.rs` or `app/test_builders.rs` | Keep out of public runtime facade if possible |
| `attempt_session_memory_write_for_test` | `app/test_builders.rs` or test-only extension trait | Test helper |
| `retrieve_memory_evidence_for_prompt` | `memory/workflow/retrieval.rs` | Prompt enrichment input |
| `append_memory_evidence_query_results` | `memory/workflow/retrieval.rs` | Runtime evidence append |
| `collect_memory_evidence_diagnostics` | `memory/diagnostics.rs` | Diagnostics |
| `get_experience_record_for_task` | `learning/service.rs` | Query |
| `list_experience_records_for_session` | `learning/service.rs` | Query |
| `list_learning_intents` | `learning/service.rs` | Query |
| `get_learning_intent` | `learning/service.rs` | Query |
| `review_learning_intent` | `learning/service.rs` | Review command |
| `route_learning_intent` | `learning/workflow/intent_routing.rs` | Workflow |
| `list_profile_facts` | `learning/service.rs` | Query |
| `get_profile_fact` | `learning/service.rs` | Query |
| `explain_profile_fact` | `learning/diagnostics.rs` | Read-only explanation |
| `disable_profile_fact` | `learning/service.rs` | Command |
| `reset_profile_facts` | `learning/service.rs` | Command |
| `list_skill_candidates` | `learning/service.rs` | Query |
| `get_skill_candidate` | `learning/service.rs` | Query |
| `accept_skill_candidate` | `learning/service.rs` | Review command |
| `reject_skill_candidate` | `learning/service.rs` | Review command |
| `archive_skill_candidate` | `learning/service.rs` | Review command |
| `import_skill_candidate` | `learning/workflow/skill_candidate.rs` | Import workflow |
| `list_skill_registry_entries` | `learning/service.rs` | Query |
| `get_skill_registry_entry` | `learning/service.rs` | Query |
| `activate_skill_version` | `learning/service.rs` | Rollout command |
| `disable_skill_registry_entry` | `learning/service.rs` | Rollout command |
| `retire_skill_registry_entry` | `learning/service.rs` | Rollout command |
| `rollback_skill_registry_entry` | `learning/service.rs` | Rollout command |
| `get_task` | `task/service.rs` | Query |
| `list_tasks` | `task/service.rs` | Query |
| `list_session_tasks` | `task/service.rs` | Query |
| `list_task_events` | `task/service.rs` | Query |
| `list_task_events_after` | `task/service.rs` | Query |
| `inspect_task` | `task/diagnostics.rs` | Diagnostics |
| `list_task_tool_calls` | `task/service.rs` | Query |
| `get_tool_output_projection` | `task/diagnostics.rs` | Diagnostics |
| `get_background_job` | `task/service.rs` | Query |
| `list_task_background_jobs` | `task/service.rs` | Query |
| `run_due_background_jobs_once` | `task/workflow/background_jobs.rs` | Workflow |
| `get_approval_request` | `task/service.rs` | Query |
| `remember_approval_decision_for_test` | `app/test_builders.rs` or task test helper | Test helper |
| `list_remembered_approvals` | `task/service.rs` | Query |
| `revoke_remembered_approval` | `task/service.rs` | Command |
| `cancel_task` | `task/workflow/lifecycle.rs` | Workflow |
| `respond_approval` | `task/workflow/approvals.rs` | Workflow |
| `respond_approval_with_options` | `task/workflow/approvals.rs` | Workflow |
| `append_runtime_event` | `task/workflow/lifecycle.rs` | Internal runtime event helper |
| `append_task_state_changed_event` | `task/workflow/lifecycle.rs` | Internal helper |
| `transition_task_and_record_runtime_event` | `task/workflow/lifecycle.rs` | Internal helper |
| `append_non_executed_tool_outcome` | `task/workflow/tool_calls.rs` | Tool path helper |
| `execute_model_requested_tool_call` | `task/workflow/tool_calls.rs` | Tool execution orchestration |
| `persist_invalid_model_tool_call` | `task/workflow/tool_calls.rs` | Tool error path |
| `execute_registered_tool_request` | `task/workflow/tool_calls.rs` | Tool path |
| `execute_tool_prompt` | `task/workflow/tool_calls.rs` | Tool path |
| `create_policy_tool_approval` | `task/workflow/approvals.rs` | Approval creation |
| `execute_allowed_tool_request` | `task/workflow/tool_calls.rs` | Tool path |
| `execute_approval_prompt` | `task/workflow/approvals.rs` | Approval prompt path |
| `register_background_prompt` | `task/workflow/background_jobs.rs` | Background-job registration |
| `execute_background_job` | `task/workflow/background_jobs.rs` | Background-job execution |
| `build_task_runtime_snapshot` | `task/snapshot.rs` | Snapshot builder |
| `transition_task` | `task/workflow/lifecycle.rs` | Core transition helper |
| `project_terminal_experience_for_task` | `learning/workflow/experience.rs` | Learning projection |
| `update_skill_effectiveness_for_terminal_task` | `learning/workflow/skill_candidate.rs` | Learning projection |
| `project_profile_for_experience` | `learning/workflow/profile_projection.rs` | Learning projection |
| `project_skill_candidate_for_experience` | `learning/workflow/skill_candidate.rs` | Learning projection |
| `submit_prompt_and_capture_messages` | `session/workflow/submit_prompt.rs` | Test-facing orchestration wrapper |

## Snapshot And DTO Migration Mapping

### Session

- Move `SessionRuntimeSnapshot`, `SubmitPromptResult`, `InterruptSessionResult`, `ResumeSessionResult`, `SessionTranscriptItemSnapshot`, `SessionTranscriptSnapshot`, `RuntimeEventDeltaSnapshot`, `BudgetUsageAppSnapshot`, `SessionDiagnosticsSnapshot` into `crates/zen-agent-app/src/session/snapshot.rs` or `session/api.rs` as appropriate.

### Task

- Move `TaskRuntimeSnapshot`, `TaskEventDeltaSnapshot`, `TaskDiagnosticsSnapshot`, `ToolCallSnapshot`, `ApprovalRequestSnapshot`, `ApprovalResponseResult`, `RespondApprovalOptions`, `BackgroundJobSnapshot`, `SchedulerTickResult` into `crates/zen-agent-app/src/task/snapshot.rs` and `task/api.rs`.

### Memory

- Move `MemorySnapshot`, `MemoryEvidenceSnapshot` into `crates/zen-agent-app/src/memory/snapshot.rs`.

### Learning

- Move `ExperienceRecordSnapshot`, `LearningIntentSourceSnapshot`, `LearningIntentRouteResultSnapshot`, `LearningIntentSnapshot`, `ProfileFactSnapshot`, `SkillCandidateSourceSnapshot`, `SkillCandidateContentBlockSnapshot`, `SkillCandidateSnapshot`, `SkillVersionSnapshot`, `SkillRegistryEntrySnapshot` into `crates/zen-agent-app/src/learning/snapshot.rs`.

### Channel

- Move `ChannelSnapshot`, `ChannelIdentityBindingSnapshot`, `ChannelThreadBindingSnapshot`, `ChannelBindingDecisionSnapshot`, `ChannelIngressDiagnosticSnapshot`, `ChannelPromptEvidenceSnapshot`, `ChannelTransportPollSnapshot`, `ChannelTransportTestSnapshot`, `QueuedChannelDeliverySnapshot`, `ChannelDeliveryAttemptSnapshot`, `ChannelDeliveryTickResult`, `GatewaySubmitPromptResult` into `crates/zen-agent-app/src/channel/snapshot.rs` and `channel/api.rs`.

### Stewardship

- Move `FollowUpTaskSnapshot`, `StewardshipGoalSnapshot`, `WatchTriggerSnapshot`, `ScheduleIntentSnapshot`, `ScheduledAutomationRunSnapshot`, `GoalMemoryLinkSnapshot`, `DraftFollowUpResumeSnapshot`, `FollowUpSchedulerTickResult`, `ScheduledAutomationTickResult`, `AggregatedDiagnosticsSnapshot` into `crates/zen-agent-app/src/stewardship/snapshot.rs` and `stewardship/api.rs`.

### Autonomy

- Move `AutonomyAuditEventSnapshot`, `AutonomyDecisionSnapshot`, `AutonomyLevelSnapshot`, `DelegationScopeSnapshot`, `AutonomyDecisionRequest`, `GrantDelegationScopeRequest` into `crates/zen-agent-app/src/autonomy/snapshot.rs` and `autonomy/api.rs`.

### Extensions

- Move `GatewaySnapshot`, `PluginSnapshot`, `SkillSnapshot`, `ExtensionsCatalogSnapshot` into `crates/zen-agent-app/src/extensions/snapshot.rs`.

## Helper And Pure Function Migration Mapping

Move pure helpers out of `session_runtime.rs` so they stop anchoring unrelated contexts together:

- `build_*_snapshot` helpers -> each context's `snapshot.rs`
- `format_rfc3339`, `parse_optional_rfc3339`, `format_optional_timestamp` -> `shared/time.rs`
- `compute_channel_payload_hash`, `compute_payload_hash`, `derive_skill_version_content_hash` -> `shared/hashes.rs`
- `parse_*_state_value`, `parse_note_token`, `parse_projection_state`, `non_empty_string` -> `shared/parsing.rs`
- `build_operator_explanation`, `build_policy_approval_safety_context`, `build_approval_pattern_key` -> `task/workflow/approvals.rs` or `shared/formatting.rs` if truly generic
- `execute_deterministic_background_job`, `parse_background_*` helpers -> `task/workflow/background_jobs.rs`
- `latest_*` projection helpers -> move beside the workflow or diagnostics code that uses them instead of preserving them as global runtime utilities

## Transition Strategy

### Phase 1: Introduce Composition Root Without Behavior Change

- Create `app/`, `session/`, `task/`, `memory/`, `learning/`, `channel/`, `stewardship/`, `autonomy/`, `extensions/`, and `shared/`.
- Add `mod.rs` stubs and route `lib.rs` through new module declarations.
- Keep the current `SessionRuntimeAppService` public API intact.
- Compile without moving behavior yet.

### Phase 2: Move Snapshots, Requests, Results, And Pure Helpers

- Move DTOs and snapshot builders first.
- Re-export from old locations temporarily.
- Keep methods in `session_runtime.rs`, but make them call new snapshot/helper modules.
- This phase should reduce merge pain before workflow extraction begins.

### Phase 3: Extract Clear-Cut Contexts

- Move `autonomy`, `channel`, and `stewardship` next.
- These are the most self-contained bounded contexts in the current file.
- Introduce dedicated service facades and keep `session_runtime.rs` forwarding to them.

### Phase 4: Extract `memory` And `learning`

- Move memory write/retrieval/evidence code into `memory/`.
- Move experience, intent, profile, skill candidate, and skill registry code into `learning/`.
- Ensure learning projections are invoked from task/session orchestration rather than owning task lifecycle.

### Phase 5: Split `task` From `session`

- Move task lifecycle, tool execution, approvals, and background jobs into `task/`.
- Reduce `session` to orchestration and transcript/session lifecycle responsibilities.
- This is the highest-risk phase and should be done only after all supporting contexts are already local.

### Phase 6: Collapse `session_runtime.rs` To Facade

- Replace large internal implementation with a thin forwarding wrapper or compatibility type alias.
- Update tests and external callers to prefer new services.
- Delete `session_runtime.rs` after API compatibility is no longer required.

## Task 1: Scaffold Context Modules And Preserve Public API

**Files:**

- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/src/app/*`
- Create: `crates/zen-agent-app/src/session/*`
- Create: `crates/zen-agent-app/src/task/*`
- Create: `crates/zen-agent-app/src/memory/*`
- Create: `crates/zen-agent-app/src/learning/*`
- Create: `crates/zen-agent-app/src/channel/*`
- Create: `crates/zen-agent-app/src/stewardship/*`
- Create: `crates/zen-agent-app/src/autonomy/*`
- Create: `crates/zen-agent-app/src/extensions/*`
- Create: `crates/zen-agent-app/src/shared/*`
- Test: `cargo test -p zen-agent-app --lib -q`

**Step 1: Write a compile-only smoke guard**

Add or update a lightweight library smoke test that imports the current public `zen_agent_app` surface and verifies the crate still compiles and exposes `SessionRuntimeAppService`.

**Step 2: Run the smoke guard**

Run:

```bash
cargo test -p zen-agent-app --lib -q
```

Expected: PASS before moving any behavior.

**Step 3: Create bounded-context module scaffolding**

Add the new directory/module tree with placeholder `mod.rs`, `api.rs`, `service.rs`, `snapshot.rs`, and `workflow/` files. Do not move behavior yet.

**Step 4: Rewire `lib.rs`**

Add the new module declarations and keep current re-exports unchanged.

**Step 5: Run the smoke guard again**

Run:

```bash
cargo test -p zen-agent-app --lib -q
```

Expected: PASS with no runtime behavior changes.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src
git commit -m "refactor: scaffold bounded-context app modules"
```

## Task 2: Extract Snapshots, Requests, Results, And Test Builders

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create/Modify: `crates/zen-agent-app/src/*/snapshot.rs`
- Create/Modify: `crates/zen-agent-app/src/*/api.rs`
- Create: `crates/zen-agent-app/src/app/test_builders.rs`
- Test: `cargo test -p zen-agent-app --test session_runtime_smoke -q`

**Step 1: Freeze snapshot compatibility with a smoke test**

Use the existing runtime smoke to protect public snapshot shapes and ensure the moved types still serialize/compare the same way.

**Step 2: Move snapshot structs and request/result structs**

Rehome `*Snapshot`, `*Request`, `*Result`, and test-builder types into their new context files. Re-export them from `lib.rs` and, if needed, from `session_runtime.rs` during transition.

**Step 3: Move snapshot builders and pure helper functions**

Split `build_*_snapshot`, time formatting, state parsing, hash helpers, and deterministic formatting helpers into the new files listed above.

**Step 4: Move fault-injection services and builder functions**

Relocate test-only builders and fault-injection stores from `lib.rs` into `app/test_builders.rs`, then keep stable public re-exports if tests depend on them.

**Step 5: Re-run the smoke test**

Run:

```bash
cargo test -p zen-agent-app --test session_runtime_smoke -q
```

Expected: PASS with no behavioral delta.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests
git commit -m "refactor: extract app snapshots and test builders"
```

## Task 3: Extract `autonomy`, `channel`, And `stewardship`

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify/Create: `crates/zen-agent-app/src/autonomy/*`
- Modify/Create: `crates/zen-agent-app/src/channel/*`
- Modify/Create: `crates/zen-agent-app/src/stewardship/*`
- Migrate from: `crates/zen-agent-app/src/autonomy_policy.rs`
- Migrate from: `crates/zen-agent-app/src/channel_delivery.rs`
- Migrate from: `crates/zen-agent-app/src/channel_ingress.rs`
- Migrate from: `crates/zen-agent-app/src/follow_up_scheduler.rs`
- Migrate from: `crates/zen-agent-app/src/stewardship.rs`
- Tests: `crates/zen-agent-app/tests/autonomy_policy_smoke.rs`, `crates/zen-agent-app/tests/channel_ingress_smoke.rs`, `crates/zen-agent-app/tests/channel_delivery_smoke.rs`, `crates/zen-agent-app/tests/stewardship_smoke.rs`, `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`, `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`

**Step 1: Move autonomy methods and snapshots**

Build `autonomy/service.rs` and `autonomy/workflow/decisions.rs` first because they have a compact boundary and low fan-out.

**Step 2: Move channel paths**

Extract channel seed/list/enable/disable, transport test/poll, ingress submission, binding review/reset, queueing, and delivery ticks into `channel/`.

**Step 3: Move stewardship paths**

Extract goal/follow-up/schedule/watch-trigger/scheduled-automation/goal-memory-link logic into `stewardship/`.

**Step 4: Keep `session_runtime.rs` as a forwarding layer**

Forward old methods into the new context services to preserve external compatibility.

**Step 5: Run bounded-context smoke tests**

Run:

```bash
cargo test -p zen-agent-app --test autonomy_policy_smoke -q
cargo test -p zen-agent-app --test channel_ingress_smoke -q
cargo test -p zen-agent-app --test channel_delivery_smoke -q
cargo test -p zen-agent-app --test stewardship_smoke -q
cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q
```

Expected: PASS with no externally visible contract change.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests
git commit -m "refactor: extract autonomy channel and stewardship contexts"
```

## Task 4: Extract `memory` And `learning`

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify/Create: `crates/zen-agent-app/src/memory/*`
- Modify/Create: `crates/zen-agent-app/src/learning/*`
- Migrate from: `crates/zen-agent-app/src/learning_projection.rs`
- Migrate from: `crates/zen-agent-app/src/memory_context.rs`
- Migrate from: `crates/zen-agent-app/src/profile_projection.rs`
- Migrate from: `crates/zen-agent-app/src/skill_candidate_pipeline.rs`
- Tests: `crates/zen-agent-app/tests/memory_context_smoke.rs`, `crates/zen-agent-app/tests/compression_recovery_smoke.rs`, `crates/zen-agent-app/tests/learning_projection_smoke.rs`, `crates/zen-agent-app/tests/profile_projection_smoke.rs`, `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs`, `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`, `crates/zen-agent-app/tests/stewardship_memory_link_smoke.rs`

**Step 1: Extract memory write/retrieval/evidence flow**

Move `remember_*`, evidence ingest/retrieval, prompt retrieval, diagnostics helpers, and test-only ingestion helpers into `memory/`.

**Step 2: Extract learning flow**

Move experience extraction, learning intent review/routing, profile projection, skill candidate, and skill registry behavior into `learning/`.

**Step 3: Re-route projection hooks**

Ensure task/session paths call into `learning` rather than embedding projection logic in monolithic runtime code.

**Step 4: Run memory/learning smoke tests**

Run:

```bash
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
cargo test -p zen-agent-app --test skill_lifecycle_smoke -q
```

Expected: PASS with no regression in learning/memory semantics.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests
git commit -m "refactor: extract memory and learning contexts"
```

## Task 5: Split `task` From `session`

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify/Create: `crates/zen-agent-app/src/session/*`
- Modify/Create: `crates/zen-agent-app/src/task/*`
- Migrate from: `crates/zen-agent-app/src/prompt_assembly.rs`
- Migrate from: `crates/zen-agent-app/src/context_recovery.rs`
- Migrate from: `crates/zen-agent-app/src/transcript_projection.rs`
- Tests: `crates/zen-agent-app/tests/task_runtime_smoke.rs`, `crates/zen-agent-app/tests/task_control_runtime_smoke.rs`, `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`, `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`, `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`, `crates/zen-agent-app/tests/background_job_runtime_smoke.rs`, `crates/zen-agent-app/tests/submit_prompt_smoke.rs`, `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`, `crates/zen-agent-app/tests/session_runtime_smoke.rs`

**Step 1: Extract task lifecycle and snapshots**

Move task/tool/approval/background-job types and builders into `task/snapshot.rs`, then move task command/query methods into `task/service.rs`.

**Step 2: Extract task workflows**

Move runtime-event append, task transition, tool execution, approval response, and background-job execution into `task/workflow/*`.

**Step 3: Reduce `session` to orchestration**

Move submit-prompt, transcript/replay, recovery, and interrupt/resume orchestration into `session/`. `session` may call `task`, `memory`, and `learning`, but may not own their internals.

**Step 4: Run critical runtime tests**

Run:

```bash
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test task_runtime_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
cargo test -p zen-agent-app --test resume_interrupt_smoke -q
```

Expected: PASS with identical runtime semantics.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests
git commit -m "refactor: split task runtime from session orchestration"
```

## Task 6: Convert `session_runtime.rs` Into Compatibility Facade And Reorganize Tests

**Files:**

- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify/Create: `crates/zen-agent-app/tests/**`
- Optional delete after callers are migrated: `crates/zen-agent-app/src/session_runtime.rs`

**Step 1: Collapse old runtime implementation**

Replace old internal code with a small compatibility layer that forwards to the new composition root/services and re-exports legacy names.

**Step 2: Reorganize tests by context**

Introduce `tests/session/`, `tests/task/`, `tests/memory/`, `tests/learning/`, `tests/channel/`, `tests/stewardship/`, `tests/autonomy/`, and `tests/app/` gradually, moving smoke tests when stable.

**Step 3: Run full app regression**

Run:

```bash
cargo test -p zen-agent-app -q
```

Expected: PASS.

**Step 4: Delete the compatibility facade only if downstreams are clean**

Do not remove `session_runtime.rs` until all internal and downstream imports have moved to the new modules or top-level re-exports.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests
git commit -m "refactor: collapse legacy session runtime facade"
```

## Phase 7: Legacy Support File Elimination

Phase 1 through Phase 6 established the bounded-context structure and moved the public app surface onto context facades and a composition root. What remains is a second-stage cleanup: delete the old support files that are still being used indirectly through bridge re-exports or compatibility wrappers.

This phase is intentionally split from the earlier structural refactor because the remaining files are not equal-risk:

- some are pure helper/workflow files and can be inlined directly into the new context modules
- some still own DTO or snapshot definitions and must be migrated before the old file can disappear
- some are still referenced by `lib.rs` or `session_runtime.rs` compatibility exports and must be replaced carefully

### Legacy File Inventory

The following old support files must be fully rehomed or explicitly retained with a documented reason:

- `crates/zen-agent-app/src/transcript_projection.rs`
- `crates/zen-agent-app/src/context_recovery.rs`
- `crates/zen-agent-app/src/prompt_assembly.rs`
- `crates/zen-agent-app/src/memory_context.rs`
- `crates/zen-agent-app/src/learning_projection.rs`
- `crates/zen-agent-app/src/profile_projection.rs`
- `crates/zen-agent-app/src/skill_candidate_pipeline.rs`
- `crates/zen-agent-app/src/channel_ingress.rs`
- `crates/zen-agent-app/src/channel_delivery.rs`
- `crates/zen-agent-app/src/autonomy_policy.rs`
- `crates/zen-agent-app/src/follow_up_scheduler.rs`
- `crates/zen-agent-app/src/stewardship.rs`

The following files are not part of this elimination pass unless a concrete dependency requires touching them:

- `crates/zen-agent-app/src/service_shell.rs`
- `crates/zen-agent-app/src/skill_context.rs`
- `crates/zen-agent-app/src/session_runtime.rs`

## Task 7: Eliminate Session/Memory/Learning Helper Bridge Files

**Files:**

- Delete after migration: `crates/zen-agent-app/src/transcript_projection.rs`
- Delete after migration: `crates/zen-agent-app/src/context_recovery.rs`
- Delete after migration: `crates/zen-agent-app/src/prompt_assembly.rs`
- Delete after migration: `crates/zen-agent-app/src/memory_context.rs`
- Delete after migration: `crates/zen-agent-app/src/learning_projection.rs`
- Delete after migration: `crates/zen-agent-app/src/profile_projection.rs`
- Delete after migration: `crates/zen-agent-app/src/skill_candidate_pipeline.rs`
- Modify: `crates/zen-agent-app/src/session/workflow/replay.rs`
- Modify: `crates/zen-agent-app/src/session/workflow/submit_prompt.rs`
- Modify: `crates/zen-agent-app/src/session/workflow/turn_loop.rs`
- Modify: `crates/zen-agent-app/src/session/diagnostics.rs`
- Modify: `crates/zen-agent-app/src/task/diagnostics.rs`
- Modify: `crates/zen-agent-app/src/memory/workflow/retrieval.rs`
- Modify: `crates/zen-agent-app/src/memory/workflow/evidence_ingestion.rs`
- Modify: `crates/zen-agent-app/src/learning/workflow/experience.rs`
- Modify: `crates/zen-agent-app/src/learning/workflow/profile_projection.rs`
- Modify: `crates/zen-agent-app/src/learning/workflow/skill_candidate.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Tests: `crates/zen-agent-app/tests/transcript_smoke.rs`, `crates/zen-agent-app/tests/compression_recovery_smoke.rs`, `crates/zen-agent-app/tests/memory_context_smoke.rs`, `crates/zen-agent-app/tests/learning_projection_smoke.rs`, `crates/zen-agent-app/tests/profile_projection_smoke.rs`, `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs`, `crates/zen-agent-app/tests/submit_prompt_smoke.rs`

**Step 1: Inline transcript projection into `session/workflow/replay.rs`**

Move `project_transcript` and its private helper into `session/workflow/replay.rs`. Remove bridge re-exports from `session/diagnostics.rs` and `task/diagnostics.rs`.

**Step 2: Inline context recovery into `session/workflow/replay.rs`**

Move `SessionPromptContext` and `load_or_rebuild_session_prompt_context` into the same file so replay and prompt recovery are colocated.

**Step 3: Inline prompt assembly into `session/workflow/submit_prompt.rs`**

Move `PromptAssemblyTrace`, `RecoveryPromptInputs`, `render_channel_prompt_evidence`, and all assembly helpers into the session workflow file. Keep imports from `channel::snapshot`, `memory::workflow`, and `skill_context` explicit.

**Step 4: Split memory context helpers into `memory/workflow/*`**

Move rendering and evidence-ingest helpers into `memory/workflow/retrieval.rs` and `memory/workflow/evidence_ingestion.rs`. Keep `RecordingChatModel` and `CapturedMessagesPort` in the bounded context that actually owns that test-only behavior.

**Step 5: Inline learning/profile/skill-candidate projections**

Move `build_experience_record_from_terminal_task`, `extract_learning_intents_from_terminal_task`, `derive_profile_fact_update`, `derive_skill_candidate_update`, and `derive_skill_candidate_dedupe_key` into the `learning/workflow/*` files that now own them.

**Step 6: Delete the bridge files**

Remove the seven legacy helper files only after all crate imports point at the bounded-context modules.

**Step 7: Run focused regression**

Run:

```bash
cargo test -p zen-agent-app --test transcript_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-app --test memory_context_smoke -q
cargo test -p zen-agent-app --test learning_projection_smoke -q
cargo test -p zen-agent-app --test profile_projection_smoke -q
cargo test -p zen-agent-app --test skill_candidate_pipeline_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
```

Expected: PASS, with no remaining imports from those deleted support files.

## Task 8: Eliminate Channel/Autonomy/Stewardship Legacy Snapshot And API Owners

**Files:**

- Delete after migration: `crates/zen-agent-app/src/channel_ingress.rs`
- Delete after migration: `crates/zen-agent-app/src/channel_delivery.rs`
- Delete after migration: `crates/zen-agent-app/src/autonomy_policy.rs`
- Delete after migration: `crates/zen-agent-app/src/follow_up_scheduler.rs`
- Delete after migration: `crates/zen-agent-app/src/stewardship.rs`
- Modify: `crates/zen-agent-app/src/channel/api.rs`
- Modify: `crates/zen-agent-app/src/channel/snapshot.rs`
- Modify: `crates/zen-agent-app/src/channel/service.rs`
- Modify: `crates/zen-agent-app/src/autonomy/api.rs`
- Modify: `crates/zen-agent-app/src/autonomy/snapshot.rs`
- Modify: `crates/zen-agent-app/src/autonomy/service.rs`
- Modify: `crates/zen-agent-app/src/stewardship/api.rs`
- Modify: `crates/zen-agent-app/src/stewardship/snapshot.rs`
- Modify: `crates/zen-agent-app/src/stewardship/service.rs`
- Modify: `crates/zen-agent-app/src/stewardship/mod.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Tests: `crates/zen-agent-app/tests/autonomy_policy_smoke.rs`, `crates/zen-agent-app/tests/channel_ingress_smoke.rs`, `crates/zen-agent-app/tests/channel_delivery_smoke.rs`, `crates/zen-agent-app/tests/stewardship_smoke.rs`, `crates/zen-agent-app/tests/follow_up_scheduler_smoke.rs`, `crates/zen-agent-app/tests/phase3_closure_runtime_smoke.rs`

**Step 1: Move channel DTOs and snapshots into `channel/api.rs` and `channel/snapshot.rs`**

Eliminate `pub use crate::channel_ingress::*` and `pub use crate::channel_delivery::*` by moving the actual types into the bounded-context files.

**Step 2: Move autonomy request/snapshot types into `autonomy/*`**

Eliminate `pub use crate::autonomy_policy::*` by moving the actual request and snapshot definitions into the bounded-context files.

**Step 3: Move stewardship request/snapshot types into `stewardship/*`**

Eliminate `pub use crate::follow_up_scheduler::*` and `pub use crate::stewardship::*` by moving those types into bounded-context files and keeping the old file only until imports are removed.

**Step 4: Delete the legacy files**

Remove the old channel/autonomy/stewardship support files only after their exports are no longer referenced by the bounded-context modules or by `lib.rs`.

**Step 5: Run focused regression**

Run:

```bash
cargo test -p zen-agent-app --test autonomy_policy_smoke -q
cargo test -p zen-agent-app --test channel_ingress_smoke -q
cargo test -p zen-agent-app --test channel_delivery_smoke -q
cargo test -p zen-agent-app --test stewardship_smoke -q
cargo test -p zen-agent-app --test follow_up_scheduler_smoke -q
```

Expected: PASS, with no remaining bounded-context re-exports from deleted legacy files.

## Task 9: Final Legacy Surface Trim

**Files:**

- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/stewardship/mod.rs`
- Delete if unused: any remaining legacy support file removed by Task 7 and Task 8
- Tests: `cargo test -p zen-agent-app --lib -q`, `cargo test -p zen-agent-app -q`

**Step 1: Remove obsolete module declarations**

Delete `mod` declarations in `lib.rs` for files that no longer exist. Replace old top-level exports with exports from the bounded-context modules.

**Step 2: Trim compatibility shims**

Reduce any leftover forwarding `pub use` inside `session_runtime.rs` or context `mod.rs` files that were only needed during the bridge phase.

**Step 3: Run crate-wide grep verification**

Run a code search to verify there are no remaining imports from deleted legacy files.

**Step 4: Run full regression**

Run:

```bash
cargo test -p zen-agent-app --lib -q
cargo test -p zen-agent-app -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src crates/zen-agent-app/tests docs/plans
git commit -m "refactor: eliminate legacy app support files"
```

## Verification Matrix

- Library compile safety: `cargo test -p zen-agent-app --lib -q`
- Session/task runtime core: `cargo test -p zen-agent-app --test submit_prompt_smoke -q`
- Tool/approval/background-job paths: `cargo test -p zen-agent-app --test tool_turn_loop_smoke -q`
- Memory/learning paths: `cargo test -p zen-agent-app --test memory_context_smoke -q`
- Stewardship/scheduler paths: `cargo test -p zen-agent-app --test stewardship_smoke -q`
- Channel paths: `cargo test -p zen-agent-app --test channel_ingress_smoke -q`
- Autonomy paths: `cargo test -p zen-agent-app --test autonomy_policy_smoke -q`
- Full crate regression: `cargo test -p zen-agent-app -q`

## Highest-Risk Areas

- The `submit_prompt -> task -> tool -> approval -> background job -> learning projection` chain is the most coupled workflow and must be split only after other contexts have already been extracted.
- Aggregated diagnostics currently depend on helpers and projections spread across the monolith; they will regress if diagnostics ownership is not moved deliberately.
- `lib.rs` test builders currently expose a lot of runtime construction detail. Moving them too late keeps the public surface noisy; moving them too early can break tests. Preserve re-exports until the smoke suite is green.
- Do not create cyclical service dependencies. `session` can orchestrate `task`, but `task` must not route back through `session`.

## Acceptance Criteria

- `crates/zen-agent-app/src/session_runtime.rs` is no longer the implementation owner of all app behavior.
- Each bounded context has its own `service.rs`, `snapshot.rs`, and `workflow/` modules.
- `lib.rs` becomes a composition/export surface instead of a runtime and test-fixture dumping ground.
- Existing `zen-agent-app` smoke tests still pass after each phase.
- Public runtime behavior is preserved while internal ownership becomes explicit.
- Legacy support files that are still only acting as bridge layers are either deleted or retained with an explicit documented reason.
- Bounded-context modules no longer rely on `pub use crate::<legacy_file>::...` as a steady-state structure.

Plan complete and saved to `docs/plans/v0.5.3/2026-05-18-zen-agent-app-bounded-context-refactor-implementation-plan.md`. Two execution options:

1. Subagent-Driven (this session) - I dispatch fresh subagent per task, review between tasks, fast iteration
2. Parallel Session (separate) - Open new session with executing-plans, batch execution with checkpoints

Which approach?
