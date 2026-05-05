# P1-M4 Phase 1 Closure And Phase 2 Entry Freeze Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 把 `Phase 1` 已成立的 workspace、binary ownership、proto/control-plane、thin client 基本假设正式收口，并冻结 `Phase 2` 可以直接复用的入口 contract。

**Architecture:** `P1-M4` 不新增 `Phase 2` 运行时能力，而是把 `P1-M1`、`P1-M2`、`P1-M3` 已落地的事实整合为两类产物：一类是正式的收口/交接文档，另一类是可执行的 contract smoke tests。这样 `Phase 2` 可以在不重新打开 workspace、proto、binary ownership 假设的前提下，直接扩展 session/event/chat runtime。

**Tech Stack:** Rust workspace, Cargo, std filesystem assertions in integration tests, Markdown docs, rg

**Phase 编号约束：** 本计划采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中阶段编号。

## P1-M4 约束摘要

- 只冻结 `Phase 1` 已成立的边界，不提前实现 `Phase 2` 的会话闭环。
- 不重开 `P1-M1` 的 workspace/crate 拆分，不重开 `P1-M2` 的 proto package 与最小 RPC surface，不重开 `P1-M3` 的 thin client ownership。
- 所有收口结论都必须能回链到现有代码和现有基线文档，而不是抽象描述。
- `P1-M4` 的验收证据必须同时包含文档和可执行 smoke tests。

## 当前代码与文档基线

截至 `P1-M3` 已实现：

- `P1-M1` 已冻结 workspace 目录树与 crate 边界
- `P1-M2` 已冻结 `zenagent.control.v1`、`HealthControl`、`RuntimeControl`、`SessionControl.GetSessionShell`
- `P1-M3` 已让 `zen-agent-cli` / `zen-agent-tui` 成为真实 thin client
- `cargo fmt --check`、`cargo check --workspace`、`cargo test --workspace` 均已通过

因此，`P1-M4` 的真实缺口是：

- 缺少单一的 `Phase 1` 收口文档，明确 binary ownership、crate DAG、doc map 和进入 `Phase 2` 时不必重开的假设
- 缺少单一的 `Phase 2` 入口文档，明确 `Phase 2` 应在什么 surfaces 上做增量扩展
- 缺少可执行的 contract smoke tests，用来防止 workspace / manifest / doc handoff 漂移
- 路线图、`Phase 1` 里程碑、`Phase 2` 里程碑之间还没有形成完整回链

## 推荐切片

推荐把 `P1-M4` 落成以下最小闭环：

- 新建 `Phase 1` 收口文档
- 新建 `Phase 2` 入口冻结文档
- 用一个 service 侧 integration test 文件冻结 manifest 依赖、binary ownership 和 doc handoff
- 回写 roadmap / `Phase 1` / `Phase 2` 里程碑文档

不推荐在 `P1-M4` 做以下路线：

- 直接新增 `StartSession` / `SubmitPrompt`
  原因：这是明确的 `Phase 2` 能力，不属于收口阶段。
- 为了测试方便新建通用 contracts crate
  原因：`P1-M4` 的目标是冻结既有骨架，不是新增 Phase 1 结构层。
- 把 `P1-M4` 变成“大而全的总设计重写”
  原因：已有设计文档已存在，当前任务是收口与交接，不是重写顶层方案。

### Task 1: 建立 P1-M4 contract smoke harness 与 Phase 1 收口文档

**Files:**
- Create: `bins/zen-agent-service/tests/phase1_contract_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md`

**Step 1: 先写失败的收口文档 smoke tests**

```rust
// bins/zen-agent-service/tests/phase1_contract_smoke.rs
use std::{fs, path::{Path, PathBuf}};

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

fn read_workspace_file(relative: &str) -> String {
    fs::read_to_string(workspace_root().join(relative)).expect(relative)
}

#[test]
fn phase1_closure_doc_freezes_runtime_owner_and_binary_roles() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(doc.contains("`zen-agent-service` 是唯一运行时真相源"));
    assert!(doc.contains("`zen-agent-cli` 与 `zen-agent-tui` 只消费 control-plane"));
    assert!(doc.contains("## Frozen Binary Ownership"));
    assert!(doc.contains("## Phase 2 Entry Preconditions"));
}

#[test]
fn phase1_closure_doc_records_phase1_acceptance_evidence() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(doc.contains("`P1-M1`"));
    assert!(doc.contains("`P1-M2`"));
    assert!(doc.contains("`P1-M3`"));
    assert!(doc.contains("`cargo test --workspace`"));
}
```

**Step 2: 运行测试确认收口文档还不存在**

Run: `cargo test -p zen-agent-service phase1_closure_doc_freezes_runtime_owner_and_binary_roles -- --exact`
Expected: FAIL because `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md` does not exist yet.

**Step 3: 新建 Phase 1 收口文档**

Document sections to include:

- `Purpose` / `Scope`
- `Frozen Binary Ownership`
- `Frozen Crate Dependency DAG`
- `Frozen Control-Plane And Thin-Client Boundary`
- `Phase 2 Entry Preconditions`
- `Still Deferred Beyond Phase 1`
- `P1-M4 Acceptance Evidence`

Document content should include explicit statements such as:

```md
## Frozen Binary Ownership

- `zen-agent-service` 是唯一运行时真相源
- `zen-agent-cli` 与 `zen-agent-tui` 只消费 control-plane
- `zen-agent-cli` 是最小非交互入口
- `zen-agent-tui` 是最小交互式状态面板入口
```

```md
## Phase 2 Entry Preconditions

- `Phase 2` 必须复用既有 `zenagent.control.v1` package
- `Phase 2` 必须在既有 service-owned runtime 假设上增量扩展
- `Phase 2` 不应重新把 session/runtime 事实塞回前端
```

**Step 4: 重新运行文档 smoke**

Run: `cargo test -p zen-agent-service phase1_closure_doc_records_phase1_acceptance_evidence -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase1_contract_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md
git commit -m "docs: add p1 m4 phase1 closure baseline"
```

### Task 2: 冻结 crate dependency DAG 与 Phase 2 入口文档

**Files:**
- Modify: `bins/zen-agent-service/tests/phase1_contract_smoke.rs`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md`
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md`

**Step 1: 先写失败的依赖图 / 交接面 smoke tests**

```rust
// append to bins/zen-agent-service/tests/phase1_contract_smoke.rs
#[test]
fn workspace_dependency_dag_matches_phase1_closure_contract() {
    let workspace = read_workspace_file("Cargo.toml");
    let service = read_workspace_file("bins/zen-agent-service/Cargo.toml");
    let cli = read_workspace_file("bins/zen-agent-cli/Cargo.toml");
    let tui = read_workspace_file("bins/zen-agent-tui/Cargo.toml");
    let app = read_workspace_file("crates/zen-agent-app/Cargo.toml");
    let proto = read_workspace_file("crates/zen-agent-proto/Cargo.toml");
    let closure = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md");

    assert!(workspace.contains("\"bins/zen-agent-service\""));
    assert!(workspace.contains("\"bins/zen-agent-tui\""));
    assert!(workspace.contains("\"bins/zen-agent-cli\""));
    assert!(workspace.contains("\"crates/zen-agent-proto\""));

    assert!(service.contains("zen-agent-app = { path = \"../../crates/zen-agent-app\" }"));
    assert!(service.contains("zen-agent-proto = { path = \"../../crates/zen-agent-proto\" }"));

    assert!(cli.contains("zen-agent-proto = { path = \"../../crates/zen-agent-proto\" }"));
    assert!(!cli.contains("../../crates/zen-agent-app"));

    assert!(tui.contains("zen-agent-proto = { path = \"../../crates/zen-agent-proto\" }"));
    assert!(!tui.contains("../../crates/zen-agent-app"));

    assert!(app.contains("zen-agent-core = { path = \"../zen-agent-core\" }"));
    assert!(app.contains("zen-agent-domain = { path = \"../zen-agent-domain\" }"));
    assert!(app.contains("zen-agent-ports = { path = \"../zen-agent-ports\" }"));

    assert!(!proto.contains("../zen-agent-"));
    assert!(closure.contains("zen-agent-service -> zen-agent-app, zen-agent-proto"));
    assert!(closure.contains("zen-agent-cli -> zen-agent-proto"));
    assert!(closure.contains("zen-agent-tui -> zen-agent-proto"));
}

#[test]
fn phase2_entry_surface_doc_freezes_additive_extension_path() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md");

    assert!(doc.contains("`zenagent.control.v1`"));
    assert!(doc.contains("`HealthControl.Check`"));
    assert!(doc.contains("`RuntimeControl.GetVersion`"));
    assert!(doc.contains("`SessionControl.GetSessionShell`"));
    assert!(doc.contains("`StartSession`"));
    assert!(doc.contains("`SubmitPrompt`"));
    assert!(doc.contains("`ResumeSession`"));
    assert!(doc.contains("`InterruptSession`"));
}
```

**Step 2: 运行测试确认交接面文档还不存在**

Run: `cargo test -p zen-agent-service phase2_entry_surface_doc_freezes_additive_extension_path -- --exact`
Expected: FAIL because `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md` does not exist yet.

**Step 3: 冻结 dependency DAG 与 Phase 2 入口文档**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md`, add an explicit DAG block such as:

```text
## Frozen Crate Dependency DAG

zen-agent-domain   -> no internal crate deps
zen-agent-core     -> zen-agent-domain
zen-agent-ports    -> zen-agent-domain
zen-agent-adapters -> zen-agent-domain, zen-agent-ports
zen-agent-app      -> zen-agent-core, zen-agent-domain, zen-agent-ports
zen-agent-proto    -> no internal crate deps

zen-agent-service  -> zen-agent-app, zen-agent-proto
zen-agent-cli      -> zen-agent-proto
zen-agent-tui      -> zen-agent-proto
```

Create `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md` with sections:

- `Purpose` / `Scope`
- `Surfaces Reused From Phase 1`
- `Additive Expansion Path For Phase 2`
- `Frontends Remain Thin`
- `Still Deferred To Phase 3+`

Document content should include exact entry points such as:

```md
## Additive Expansion Path For Phase 2

- 在既有 `SessionControl` 之上增量扩展 `StartSession`
- 在既有 `SessionControl` 之上增量扩展 `SubmitPrompt`
- 为恢复/中断引入 `ResumeSession` 与 `InterruptSession`
- 为 transcript / streaming 建立 read-model / event-stream surface
```

**Step 4: 运行 DAG / handoff smoke**

Run: `cargo test -p zen-agent-service workspace_dependency_dag_matches_phase1_closure_contract -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service phase2_entry_surface_doc_freezes_additive_extension_path -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase1_contract_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md
git commit -m "docs: freeze p1 m4 dependency dag and phase2 entry"
```

### Task 3: 回链 roadmap、Phase 1 与 Phase 2 里程碑文档

**Files:**
- Modify: `bins/zen-agent-service/tests/phase1_contract_smoke.rs`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`

**Step 1: 先写失败的文档回链 smoke tests**

```rust
// append to bins/zen-agent-service/tests/phase1_contract_smoke.rs
#[test]
fn roadmap_and_phase_milestones_link_phase1_closure_artifacts() {
    let roadmap = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md");
    let phase1 = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md");
    let phase2 = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md");

    assert!(roadmap.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(roadmap.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));

    assert!(phase1.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(phase1.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));

    assert!(phase2.contains("2026-05-04-zen-agent-phase-1-closure.md"));
    assert!(phase2.contains("2026-05-04-zen-agent-phase-2-entry-surface.md"));
}
```

**Step 2: 运行测试确认当前文档还没形成完整回链**

Run: `cargo test -p zen-agent-service roadmap_and_phase_milestones_link_phase1_closure_artifacts -- --exact`
Expected: FAIL because roadmap / milestone docs do not all link the new `P1-M4` closure artifacts yet.

**Step 3: 回写文档关系**

Required doc updates:

- In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
  add `P1-M4` closure artifacts under `Phase 1` key outputs or current structure.
- In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`
  add `P1-M4` implementation-plan / closure-doc / phase2-entry-doc links under `主要验收证据`.
- In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md`
  add a short prerequisite section clarifying Phase 2 starts from the frozen `P1-M4` closure and entry docs.

Suggested Phase 1 milestone addition:

```md
- 实施计划：`docs/plans/v0.1/2026-05-04-p1-m4-phase-1-closure-and-phase-2-entry-freeze-implementation-plan.md`
- Phase 1 收口：`docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md`
- Phase 2 入口：`docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md`
```

**Step 4: 运行回链 smoke**

Run: `cargo test -p zen-agent-service roadmap_and_phase_milestones_link_phase1_closure_artifacts -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase1_contract_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md
git commit -m "docs: link p1 m4 closure across roadmap and milestones"
```

### Task 4: 做一次 P1-M4 收口验收与最终回归

**Files:**
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md`

**Step 1: 按里程碑验收项逐条对照**

Checklist:

- `Phase 1` 之后是否不需要重新打开 binary ownership 假设
- control-plane、workspace、crate 边界是否已经被单点记录
- `Phase 2` 是否已经有明确的可复用入口，而不是重新设计基础边界
- 路线图、`Phase 1`、`Phase 2` 文档是否已经形成回链
- 可执行 smoke tests 是否覆盖 manifest / doc / handoff 三类漂移风险

**Step 2: 运行最终验证命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test -p zen-agent-service phase1_closure_doc_freezes_runtime_owner_and_binary_roles -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service workspace_dependency_dag_matches_phase1_closure_contract -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service roadmap_and_phase_milestones_link_phase1_closure_artifacts -- --exact`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

Run: `rg -n "phase-1-closure|phase-2-entry-surface" docs/architecture`
Expected: PASS with roadmap / `Phase 1` / `Phase 2` docs all discoverable.

**Step 3: 记录 P1-M4 acceptance evidence**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md` or `docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md`, add:

- passed commands
- frozen binary ownership summary
- frozen dependency DAG summary
- reusable Phase 2 entry surface summary
- explicit “still deferred beyond Phase 2 entry” list

Suggested acceptance section:

```md
## P1-M4 Acceptance Evidence

- `cargo fmt --check`
- `cargo check --workspace`
- `cargo test -p zen-agent-service --test phase1_contract_smoke`
- `cargo test --workspace`
```

**Step 4: 检查没有把收口阶段膨胀成 Phase 2 实现**

Run: `rg -n "StartSession\\(|SubmitPrompt\\(|ResumeSession\\(|InterruptSession\\(" bins crates`
Expected: No actual `Phase 2` runtime implementation in code yet; only docs may reference these names.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase1_contract_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-development-milestones.md
git commit -m "docs: close phase1 and freeze phase2 entry"
```

## 交付定义

完成本计划后，`P1-M4` 应具备以下可验收结果：

- `Phase 1` 已有正式收口文档，明确 binary ownership、crate DAG、control-plane 边界与 Phase 1 验收结论
- `Phase 2` 已有正式入口文档，明确哪些 surfaces 可直接复用、哪些能力按增量方式扩展
- roadmap、`Phase 1`、`Phase 2` 里程碑文档已经形成回链
- 至少一组可执行 smoke tests 可防止 manifest / doc / handoff contract 漂移
- `Phase 2` 可以直接在既有 workspace、proto、thin client 假设上启动，而不需要回头返工 `Phase 1`

## 非目标

- 不在本计划中实现 `StartSession`、`SubmitPrompt`、`ResumeSession`、`InterruptSession`
- 不在本计划中实现 transcript read model 或 event streaming runtime
- 不在本计划中新增数据库、session store、runtime event store
- 不在本计划中重开 workspace/crate 结构设计
- 不在本计划中进入 `Phase 3+` 的任务/审批/后台 job 语义实现

## 执行方式建议

- 同会话逐任务执行：按 `superpowers:executing-plans` 逐条收口，并在每个文档/测试任务完成后复核是否过度前置了 `Phase 2`。
- 新会话批量执行：在独立工作会话中按 `superpowers:executing-plans` 批量推进，并把最终收口验证作为单独检查点。
