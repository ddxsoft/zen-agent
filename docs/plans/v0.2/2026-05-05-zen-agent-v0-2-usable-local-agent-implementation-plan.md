# Zen Agent v0.2 Usable Local Agent Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 将 `zen-agent` 从 `v0.1` 的后端骨架与发布基线，推进到“单用户本地可持续使用”的个人 Agent `v0.2`，使用户能够完成真实聊天、真实模型调用、有限但高频的工具执行、审批处理与会话恢复。

**Architecture:** `v0.2` 不扩张到 Hermes 的完整生态面，而是补齐最短板：真实 LLM turn loop、可用 CLI/TUI 交互面、少量高频原生工具、策略审批闭环与本地技能发现。继续坚持 `zen-agent-service` 为唯一 runtime owner，CLI/TUI 只消费 control-plane，不回退到前端拥有会话真相的模式。

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `sqlx/sqlite`, `clap`, `ratatui`, profile-local JSON config, OpenAI-compatible HTTP adapter, native Rust tool adapters.

### Task 1: Expand The Runtime Contract From Stub Chat To Real Agent Turns

**Files:**
- Modify: `crates/zen-agent-domain/src/llm.rs`
- Modify: `crates/zen-agent-ports/src/chat_model.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-app/tests/submit_prompt_smoke.rs`
- Create: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`

**Step 1: Write the failing test**

Add a smoke test that submits a prompt, receives a model tool request, executes a registered tool, and then produces a final assistant response within the same task.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: FAIL because the current `ChatCompletionResult` only supports a final assistant message and cannot represent tool calls.

**Step 3: Write minimal implementation**

Refactor the LLM domain contract so the model can return either:
- final assistant text
- one or more tool call intents

Then update `SessionRuntimeAppService::submit_prompt_for_session` to drive a bounded tool loop instead of the current single-shot stub completion path.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app tool_turn_loop_smoke -q`
Expected: PASS with runtime events showing tool request, tool completion, and assistant completion.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/llm.rs crates/zen-agent-ports/src/chat_model.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-app/tests/submit_prompt_smoke.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs
git commit -m "feat: add real tool-capable llm turn loop contract"
```

### Task 2: Add Real Provider Configuration And A Production Chat Model Adapter

**Files:**
- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `crates/zen-agent-adapters/src/llm/mod.rs`
- Create: `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs`
- Create: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`

**Step 1: Write the failing test**

Add adapter tests that validate request shaping from internal `ModelMessage` objects into an OpenAI-compatible payload and validate response decoding for final text and tool calls.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters openai_compatible_chat_model_smoke -q`
Expected: FAIL because only `StubChatModel` exists.

**Step 3: Write minimal implementation**

Extend the local profile with model/provider settings, then implement one production adapter with the following scope:
- one OpenAI-compatible endpoint contract
- model name from profile or env
- API key via env var
- deterministic timeout and error classification

Do not add multi-provider abstraction breadth yet; make one path solid first.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters openai_compatible_chat_model_smoke -q`
Expected: PASS with request/response mapping covered.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs bins/zen-agent-service/src/config.rs bins/zen-agent-service/src/lib.rs crates/zen-agent-adapters/src/llm/mod.rs crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md
git commit -m "feat: add profile-driven openai-compatible chat adapter"
```

### Task 3: Replace The Echo-Only Tool Baseline With A Small High-Frequency Native Toolset

**Files:**
- Modify: `crates/zen-agent-adapters/src/tools/registry.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`
- Modify: `crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs`
- Modify: `crates/zen-agent-ports/src/tool_executor.rs`
- Create: `crates/zen-agent-adapters/tests/native_workspace_tools_smoke.rs`
- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`

**Step 1: Write the failing test**

Add tests for three native tools:
- `native.shell.run`
- `native.fs.read`
- `native.fs.write`

Cover approval-required and approval-free paths.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters native_workspace_tools_smoke -q`
Expected: FAIL because the registry and executor currently only support `native.echo`.

**Step 3: Write minimal implementation**

Introduce a narrow, policy-aware native toolset:
- workspace-local shell execution
- file read
- file write

Split sandbox profiles into at least:
- `READ_ONLY`
- `WORKSPACE_WRITE`
- `NO_EXTERNAL_ACCESS`

Keep non-workspace and network access out of `v0.2`.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters native_workspace_tools_smoke -q`
Expected: PASS with policy and sandbox decisions enforced.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/tools/registry.rs crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs crates/zen-agent-adapters/src/policy/static_personal_policy.rs crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs crates/zen-agent-ports/src/tool_executor.rs crates/zen-agent-adapters/tests/native_workspace_tools_smoke.rs docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md
git commit -m "feat: add workspace-native toolset with policy and sandboxing"
```

### Task 4: Expose A Real User Workflow In CLI And TUI

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/ui.rs`
- Create: `bins/zen-agent-cli/tests/cli_chat_smoke.rs`
- Modify: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`

**Step 1: Write the failing test**

Add CLI tests that verify:
- start a session
- submit a prompt
- respond to approval
- inspect transcript after completion

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-cli cli_chat_smoke -q`
Expected: FAIL because the CLI currently exposes diagnostics and gateway ingress commands only.

**Step 3: Write minimal implementation**

Add first-class user commands:
- `start-session`
- `prompt`
- `approve`
- `deny`
- `session`

For TUI, add one interactive chat-oriented screen before polishing advanced UX. Prefer a usable single-pane transcript + prompt composer over multiple static dashboards.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-cli cli_chat_smoke -q`
Expected: PASS with an end-to-end local conversation path.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-tui/src/main.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/src/ui.rs bins/zen-agent-cli/tests/cli_chat_smoke.rs docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md
git commit -m "feat: add interactive user workflow to cli and tui"
```

### Task 5: Make Approval, Recovery, And Background Execution Operationally Useful

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/resume_interrupt_smoke.rs`
- Create: `crates/zen-agent-app/tests/approval_and_scheduler_smoke.rs`
- Modify: `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`

**Step 1: Write the failing test**

Add a test that creates an approval-required tool request, resolves it through control-plane RPC, and then validates that a due background job can be executed by the service without manual internal wiring.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app approval_and_scheduler_smoke -q`
Expected: FAIL because the current workflow is only partially exposed to user-facing clients and scheduling is still mostly baseline behavior.

**Step 3: Write minimal implementation**

Make approval and scheduler behavior operational:
- ensure approval resolution is reachable from CLI/TUI
- make background job execution invokable from the long-running service loop
- preserve interrupt/resume semantics during waiting and execution states

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-app approval_and_scheduler_smoke -q`
Expected: PASS with visible task/session state transitions.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/src/lib.rs crates/zen-agent-app/tests/resume_interrupt_smoke.rs crates/zen-agent-app/tests/approval_and_scheduler_smoke.rs docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md
git commit -m "feat: operationalize approval and scheduler flows"
```

### Task 6: Add Local Skill Discovery And Tighten The v0.2 Product Contract

**Files:**
- Modify: `crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs`
- Create: `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs`
- Modify: `crates/zen-agent-app/src/skill_context.rs`
- Create: `crates/zen-agent-adapters/tests/filesystem_skill_catalog_smoke.rs`
- Create: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-scope.md`
- Create: `docs/operations/2026-05-05-zen-agent-v0.2-operator-guide.md`

**Step 1: Write the failing test**

Add tests that read skill context blocks from a workspace-local directory and expose them through `ListExtensions` and gateway prompt attachment.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters filesystem_skill_catalog_smoke -q`
Expected: FAIL because extension and skill descriptors are currently static in code.

**Step 3: Write minimal implementation**

Replace the static skill subset with filesystem-backed discovery for local skills only. Keep plugin execution and marketplace concerns out of scope. Then freeze the `v0.2` operator contract in a dedicated architecture and operations doc pair.

**Step 4: Run test to verify it passes**

Run: `cargo test -p zen-agent-adapters filesystem_skill_catalog_smoke -q`
Expected: PASS with discovered skill descriptors and injected context blocks.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs crates/zen-agent-app/src/skill_context.rs crates/zen-agent-adapters/tests/filesystem_skill_catalog_smoke.rs docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-scope.md docs/operations/2026-05-05-zen-agent-v0.2-operator-guide.md
git commit -m "feat: add local skill discovery and freeze v0.2 scope"
```

## Release Gate For v0.2

`v0.2` should only ship when all of the following are true:

- user can initialize profile, configure one real model path, and complete a local conversation
- service can drive at least one real tool-calling turn with approval and budget accounting
- CLI offers session creation, prompt submission, approval handling, and transcript retrieval
- TUI offers at least one real interactive chat workflow
- local skill descriptors can be discovered from disk
- `cargo test -q` passes across the workspace

## Explicitly Out Of Scope For v0.2

- multi-platform gateway parity with Hermes `gateway/`
- dynamic plugin execution or plugin marketplace
- MCP, WASM, ACP adapter, web dashboard
- full Hermes toolset parity
- batch runner and RL environments
- multi-user, multi-tenant, operator cockpit, namespace governance
