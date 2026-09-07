# Context budget tool-schema Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Unblock first-turn chat under a 128k operator window, ship that window as init-profile default, and let unused tool schemas drop instead of fail-closing.

**Architecture:** Keep missing-provider 8k fallback. Profile/init defaults become 128k. Tool schema candidates are optional unless the name is on the active tool chain. Planner required-sum still fail-closes.

**Tech Stack:** Rust workspace, existing context-planning tests.

## Global Constraints

- Do not change `LEGACY_DEFAULT_MAX_CONTEXT_UNITS`.
- Do not mix unrelated uncommitted skill diffs into this work except by leaving them untouched.
- No commit unless the user asks.

---

## File map

- `.zen-agent/service.json` — live A
- `crates/zen-agent-core/src/local_profile.rs` + `lib.rs` — B constant and init-profile
- `crates/zen-agent-core/tests/local_profile_smoke.rs` — B assertion
- `bins/zen-agent-service/src/config.rs` — omitted-field fallbacks
- `crates/zen-agent-app/src/session/context_planning/candidate.rs` — C adapter
- `crates/zen-agent-app/src/session/context_planning/preparation.rs` — C seed + error display
- `crates/zen-agent-app/src/session/workflow/frontier/validation.rs` — pass active names
- tests: `context_candidate_adapter_smoke`, `global_context_planner_smoke`, `provider_attempt_preparation_smoke`

## Task 1: C adapter — unused tools are not required

- [ ] Write failing adapter tests: unused tools `required == false`; in-use names `required == true`.
- [ ] Run `context_candidate_adapter_smoke` and watch the unused-tool assertion fail.
- [ ] Change `candidates_from_tools` to take active names; default unused → not required.
- [ ] Wire `provider_seed` and frontier validation.
- [ ] Re-run adapter + planner + provider-attempt tests.

## Task 2: C planner — drop unused tools instead of fail-close

- [ ] Write failing planner test: required user/system under budget, two optional tool schemas, capacity for one → plan Ok, one dropped `budget_exhausted`.
- [ ] Write test: required in-use tool schema over capacity → `CriticalInputExceedsBudget`.
- [ ] Confirm existing optional DropUnusedTools path already implements this once required is false.
- [ ] Include unit counts in preparation error Display; extend preparation smoke.

## Task 3: B init-profile default 128k

- [ ] Failing `local_profile_smoke` expecting `DEFAULT_PROFILE_MAX_CONTEXT_UNITS`.
- [ ] Add constant, switch init-profile and service omitted-field fallbacks.
- [ ] Run `local_profile_smoke` and `service_config_smoke` focused cases that load omitted capabilities.

## Task 4: A live profile

- [ ] Set both `8000` fields in `.zen-agent/service.json` to `128000`.
- [ ] Remind operator to restart the service.
