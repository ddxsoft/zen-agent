# App Crate Boundaries Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development or superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Give runtime queries, scheduling, and context planning independent compilation boundaries.

**Architecture:** Keep composition in zen-agent-app. Construct concrete query services from existing storage ports and connect worker behavior through the existing scheduler runtime trait.

**Tech Stack:** Rust, Cargo workspace, Tokio, tonic.

## Global Constraints

Preserve public application methods and transport behavior. Dependencies point from the composition crate to business crates.

## Implementation

- [x] Add an architecture regression check in `crates/zen-agent-app/tests/business_crate_boundaries.rs` and observe it fail against the original tree.
- [x] Move session and task query projections to `crates/zen-agent-runtime-query`. Inject query references at `app/runtime.rs` and remove the migrated methods from `app/boundaries`. Run the session-list and task-runtime smoke tests.
- [x] Move scheduling from `crates/zen-agent-app/src/scheduler` to `crates/zen-agent-scheduler`. Keep the ZenAgentApp implementation of SchedulerWorkerRuntime at the app integration boundary. Run the scheduler test targets.
- [x] Extract independent session context calculations to `crates/zen-agent-context`. Preserve existing app re-exports. Run the context planning and replay smoke tests.
- [x] Remove coordinator forwarding from `app/composition` and `app/runtime_architecture_session_delegates.rs`. Preserve prompt dispatch, cleanup and diagnostic compatibility. Run the architecture, app and service checks.
