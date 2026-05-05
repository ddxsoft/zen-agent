# P1-M1 Workspace 与 Crate 边界基线 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 建立 `zen-agent` 的 Rust workspace、`bins/` / `crates/` 目录骨架、最小 crate 依赖图和文档化边界，使 `P1-M1` 的“可编译、可测试、可扩展”基线成立。

**Architecture:** 本计划只服务于 `P1-M1`，因此只冻结 workspace 结构、crate ownership、依赖方向和 smoke verification，不提前引入 proto 语义、service RPC、聊天 loop、memory、tools 或 scheduler。`service`、`tui`、`cli` 的目录和二进制 ownership 会先占位成立，但真正的 gRPC control-plane 与 runtime shell 留给 `P1-M2`。

**Tech Stack:** Rust workspace, Cargo, tokio, tracing, anyhow, serde, cargo metadata, cargo check, cargo test

**Phase 编号约束：** 本计划采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中阶段编号。

## P1-M1 约束摘要

- 只证明 workspace 与 crate 边界成立，不证明业务能力。
- `domain/core/ports/adapters/app/proto` 的职责必须可解释、可记录、可编译。
- `service`、`tui`、`cli` 必须先作为独立 binary 占位，不能把运行时和 UI 混回一个 crate。
- `zen-agent-proto` crate 只保留边界占位和说明，真正 `.proto` 与 codegen 在 `P1-M2` 建立。
- `P1-M1` 的验收证据必须聚焦在目录结构、依赖方向、workspace smoke test、文档一致性。

## 冻结后的目标目录

```text
zen-agent/
  Cargo.toml
  rust-toolchain.toml
  .cargo/config.toml
  bins/
    zen-agent-service/
      Cargo.toml
      src/main.rs
    zen-agent-tui/
      Cargo.toml
      src/main.rs
    zen-agent-cli/
      Cargo.toml
      src/main.rs
  crates/
    zen-agent-domain/
      Cargo.toml
      src/lib.rs
      tests/domain_smoke.rs
    zen-agent-core/
      Cargo.toml
      src/lib.rs
      tests/core_smoke.rs
    zen-agent-ports/
      Cargo.toml
      src/lib.rs
      tests/ports_smoke.rs
    zen-agent-adapters/
      Cargo.toml
      src/lib.rs
      tests/adapters_smoke.rs
    zen-agent-app/
      Cargo.toml
      src/lib.rs
      tests/app_smoke.rs
    zen-agent-proto/
      Cargo.toml
      src/lib.rs
      tests/proto_smoke.rs
  docs/
    architecture/
      2026-05-04-zen-agent-workspace-crate-boundaries.md
```

## 目标依赖方向

```text
zen-agent-domain   -> no internal crate deps
zen-agent-core     -> zen-agent-domain
zen-agent-ports    -> zen-agent-domain
zen-agent-adapters -> zen-agent-ports
zen-agent-app      -> zen-agent-domain, zen-agent-core, zen-agent-ports
zen-agent-proto    -> no internal crate deps

zen-agent-service  -> zen-agent-app
zen-agent-tui      -> no internal crate deps in P1-M1
zen-agent-cli      -> no internal crate deps in P1-M1
```

`P1-M1` 期间明确禁止的方向：

- `domain` 依赖 `adapters` / `app` / `proto`
- `core` 依赖 `adapters` / `proto`
- `ports` 依赖 `adapters`
- `tui` / `cli` 直接依赖 `domain` 并承载运行时真相
- `service` / `tui` / `cli` 混在同一个 crate

### Task 1: 建立 workspace 根骨架

**Files:**
- Create: `Cargo.toml`
- Create: `rust-toolchain.toml`
- Create: `.cargo/config.toml`
- Create: `.gitignore`

**Step 1: 验证当前仓库还不是 Rust workspace**

Run: `cargo metadata --format-version 1`
Expected: FAIL because root `Cargo.toml` does not exist.

**Step 2: 写最小 workspace manifest**

```toml
[workspace]
resolver = "2"
members = [
  "bins/zen-agent-service",
  "bins/zen-agent-tui",
  "bins/zen-agent-cli",
  "crates/zen-agent-domain",
  "crates/zen-agent-core",
  "crates/zen-agent-ports",
  "crates/zen-agent-adapters",
  "crates/zen-agent-app",
  "crates/zen-agent-proto",
]

[workspace.package]
edition = "2021"
license = "MIT"
version = "0.1.0"

[workspace.dependencies]
anyhow = "1"
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["fmt", "env-filter"] }
```

**Step 3: 写统一工具链与 Cargo 别名**

```toml
# rust-toolchain.toml
[toolchain]
channel = "stable"
components = ["rustfmt", "clippy"]
```

```toml
# .cargo/config.toml
[alias]
xtest = "test --workspace"
xcheck = "check --workspace"
```

**Step 4: 运行 workspace 元数据检查**

Run: `cargo metadata --format-version 1`
Expected: FAIL with missing member paths, proving root workspace is now recognized and the next missing piece is crate scaffolding.

**Step 5: Commit**

```bash
git add Cargo.toml rust-toolchain.toml .cargo/config.toml .gitignore
git commit -m "chore: initialize zen-agent rust workspace"
```

### Task 2: 创建六个核心 library crate 占位骨架

**Files:**
- Create: `crates/zen-agent-domain/Cargo.toml`
- Create: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-core/Cargo.toml`
- Create: `crates/zen-agent-core/src/lib.rs`
- Create: `crates/zen-agent-ports/Cargo.toml`
- Create: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-adapters/Cargo.toml`
- Create: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-app/Cargo.toml`
- Create: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-proto/Cargo.toml`
- Create: `crates/zen-agent-proto/src/lib.rs`

**Step 1: 先验证单个 crate 路径缺失**

Run: `cargo check -p zen-agent-domain`
Expected: FAIL because `crates/zen-agent-domain` does not exist yet.

**Step 2: 为每个 crate 写最小 manifest**

Representative manifests:

```toml
# crates/zen-agent-domain/Cargo.toml
[package]
name = "zen-agent-domain"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
serde.workspace = true
```

```toml
# crates/zen-agent-core/Cargo.toml
[package]
name = "zen-agent-core"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
zen-agent-domain = { path = "../zen-agent-domain" }
```

```toml
# crates/zen-agent-proto/Cargo.toml
[package]
name = "zen-agent-proto"
version.workspace = true
edition.workspace = true
license.workspace = true
```

**Step 3: 为每个 crate 写最小职责占位代码**

Representative libraries:

```rust
// crates/zen-agent-domain/src/lib.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceId(pub String);
```

```rust
// crates/zen-agent-core/src/lib.rs
use zen_agent_domain::WorkspaceId;

pub fn bootstrap_workspace(id: &str) -> WorkspaceId {
    WorkspaceId(id.to_owned())
}
```

```rust
// crates/zen-agent-ports/src/lib.rs
use zen_agent_domain::WorkspaceId;

pub trait WorkspacePort {
    fn current_workspace(&self) -> WorkspaceId;
}
```

```rust
// crates/zen-agent-adapters/src/lib.rs
use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

pub struct InMemoryWorkspacePort;

impl WorkspacePort for InMemoryWorkspacePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("default".to_owned())
    }
}
```

```rust
// crates/zen-agent-app/src/lib.rs
use zen_agent_core::bootstrap_workspace;
use zen_agent_domain::WorkspaceId;

pub fn build_bootstrap_workspace() -> WorkspaceId {
    bootstrap_workspace("default")
}
```

```rust
// crates/zen-agent-proto/src/lib.rs
//! P1-M1 only reserves the proto crate boundary.
//! Real protobuf definitions and tonic codegen land in P1-M2.

pub const PROTO_BOUNDARY_PHASE: &str = "p1-m1-placeholder";
```

**Step 4: 运行最小 crate 编译检查**

Run: `cargo check -p zen-agent-domain -p zen-agent-core -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-proto`
Expected: PASS

**Step 5: Commit**

```bash
git add crates
git commit -m "feat: add core workspace library crates"
```

### Task 3: 创建三个 binary crate 占位骨架

**Files:**
- Create: `bins/zen-agent-service/Cargo.toml`
- Create: `bins/zen-agent-service/src/main.rs`
- Create: `bins/zen-agent-tui/Cargo.toml`
- Create: `bins/zen-agent-tui/src/main.rs`
- Create: `bins/zen-agent-cli/Cargo.toml`
- Create: `bins/zen-agent-cli/src/main.rs`

**Step 1: 验证 binary 成员仍然缺失**

Run: `cargo check -p zen-agent-service`
Expected: FAIL because the binary crate is still missing.

**Step 2: 写三个二进制的最小 manifest**

```toml
# bins/zen-agent-service/Cargo.toml
[package]
name = "zen-agent-service"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
anyhow.workspace = true
tokio.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true
zen-agent-app = { path = "../../crates/zen-agent-app" }
```

```toml
# bins/zen-agent-tui/Cargo.toml
[package]
name = "zen-agent-tui"
version.workspace = true
edition.workspace = true
license.workspace = true
```

```toml
# bins/zen-agent-cli/Cargo.toml
[package]
name = "zen-agent-cli"
version.workspace = true
edition.workspace = true
license.workspace = true
```

**Step 3: 写最小 binary 入口，先占位 ownership，不提前做业务**

```rust
// bins/zen-agent-service/src/main.rs
use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    let workspace = zen_agent_app::build_bootstrap_workspace();
    tracing::info!(workspace = workspace.0.as_str(), "zen-agent-service bootstrap placeholder");
    Ok(())
}
```

```rust
// bins/zen-agent-tui/src/main.rs
fn main() {
    println!("zen-agent-tui placeholder; grpc client lands in P1-M2/P1-M3");
}
```

```rust
// bins/zen-agent-cli/src/main.rs
fn main() {
    println!("zen-agent-cli placeholder; command surface lands in P1-M2/P1-M3");
}
```

**Step 4: 运行二进制编译检查**

Run: `cargo check -p zen-agent-service -p zen-agent-tui -p zen-agent-cli`
Expected: PASS

**Step 5: Commit**

```bash
git add bins
git commit -m "feat: add service tui cli binary placeholders"
```

### Task 4: 冻结 crate 职责与依赖方向文档

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-workspace-crate-boundaries.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 先找出文档缺口**

Run: `rg -n "crate 边界|workspace 结构|依赖方向" docs/architecture`
Expected: Existing docs describe principles, but no single file freezes the `P1-M1` dependency DAG.

**Step 2: 新建专用边界文档**

Document sections to include:

- workspace 目录树
- 每个 crate 的单句职责
- allowed dependency edges
- forbidden dependency edges
- why `zen-agent-proto` is placeholder-only in `P1-M1`
- why `tui` and `cli` stay thin even before gRPC lands

**Step 3: 回链到 Phase 1 里程碑文档**

在 `P1-M1` 段落下补一条实现入口链接，例如：

```md
- 实施计划：`docs/plans/v0.1/2026-05-04-p1-m1-workspace-crate-baseline-implementation-plan.md`
- 边界冻结：`docs/architecture/v0.1/2026-05-04-zen-agent-workspace-crate-boundaries.md`
```

**Step 4: 运行文档链接检查**

Run: `rg -n "workspace-crate-boundaries|p1-m1-workspace-crate-baseline-implementation-plan" docs`
Expected: PASS with both new links discoverable.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-workspace-crate-boundaries.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md
git commit -m "docs: freeze p1 m1 workspace crate boundaries"
```

### Task 5: 为每个核心 crate 增加最小 smoke tests

**Files:**
- Create: `crates/zen-agent-domain/tests/domain_smoke.rs`
- Create: `crates/zen-agent-core/tests/core_smoke.rs`
- Create: `crates/zen-agent-ports/tests/ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/adapters_smoke.rs`
- Create: `crates/zen-agent-app/tests/app_smoke.rs`
- Create: `crates/zen-agent-proto/tests/proto_smoke.rs`

**Step 1: 先写失败的 smoke tests**

Representative tests:

```rust
// crates/zen-agent-domain/tests/domain_smoke.rs
use zen_agent_domain::WorkspaceId;

#[test]
fn workspace_id_holds_value() {
    assert_eq!(WorkspaceId("zen".to_owned()).0, "zen");
}
```

```rust
// crates/zen-agent-core/tests/core_smoke.rs
#[test]
fn core_bootstrap_creates_workspace_id() {
    let workspace = zen_agent_core::bootstrap_workspace("zen");
    assert_eq!(workspace.0, "zen");
}
```

```rust
// crates/zen-agent-ports/tests/ports_smoke.rs
use zen_agent_domain::WorkspaceId;
use zen_agent_ports::WorkspacePort;

struct FakePort;

impl WorkspacePort for FakePort {
    fn current_workspace(&self) -> WorkspaceId {
        WorkspaceId("ports".to_owned())
    }
}

#[test]
fn workspace_port_contract_is_implementable() {
    assert_eq!(FakePort.current_workspace().0, "ports");
}
```

```rust
// crates/zen-agent-adapters/tests/adapters_smoke.rs
use zen_agent_ports::WorkspacePort;

#[test]
fn adapter_implements_workspace_port() {
    let port = zen_agent_adapters::InMemoryWorkspacePort;
    assert_eq!(port.current_workspace().0, "default");
}
```

```rust
// crates/zen-agent-app/tests/app_smoke.rs
#[test]
fn app_bootstrap_stays_above_core() {
    let workspace = zen_agent_app::build_bootstrap_workspace();
    assert_eq!(workspace.0, "default");
}
```

```rust
// crates/zen-agent-proto/tests/proto_smoke.rs
#[test]
fn proto_crate_is_placeholder_only() {
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p1-m1-placeholder");
}
```

**Step 2: 运行单 crate 测试验证失败原因清晰**

Run: `cargo test -p zen-agent-app app_bootstrap_stays_above_core -- --exact`
Expected: FAIL until all upstream crates and functions are wired.

**Step 3: 补齐最小实现直到测试通过**

重点检查：

- `app` 只通过 `core` 和 `domain` 组合，不直接引入 `adapters`
- `adapters` 只实现 `ports`，不反向依赖 `app`
- `proto` 只保留占位常量，不提前引入 tonic/prost codegen

**Step 4: 运行 workspace smoke**

Run: `cargo test --workspace`
Expected: PASS

**Step 5: Commit**

```bash
git add crates
git commit -m "test: add p1 m1 workspace smoke coverage"
```

### Task 6: 做一次 P1-M1 验收对齐与最终 smoke

**Files:**
- Modify: `Cargo.toml`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-workspace-crate-boundaries.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 按里程碑验收项逐条对照**

Checklist:

- `bins/` 与 `crates/` 目录是否齐全
- `domain/core/ports/adapters/app/proto` 职责是否一眼可解释
- workspace 是否能 `cargo check` / `cargo test`
- 文档声明的目录结构是否与实际代码一致
- 是否仍然没有提前引入 gRPC、tools、memory、scheduler

**Step 2: 运行最终验证命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

**Step 3: 记录验收结论**

在边界文档或里程碑文档补一段 `P1-M1 acceptance evidence`，列出：

- 通过的命令
- 冻结的依赖 DAG
- 明确后移到 `P1-M2` 的内容

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "tonic|prost|proto/.*\\.proto|memory|scheduler|tool orchestration" bins crates docs/architecture`
Expected: No accidental `P1-M2+` scope leakage except explanatory docs.

**Step 5: Commit**

```bash
git add Cargo.toml crates bins docs/architecture
git commit -m "docs: close p1 m1 workspace baseline"
```

## 交付定义

完成本计划后，`P1-M1` 应具备以下可验收结果：

- Rust workspace 根骨架已成立
- 六个核心 library crate 与三个 binary crate 已可编译
- crate 依赖方向被代码和文档同时冻结
- `service` / `tui` / `cli` ownership 已占位，但未提前进入 `P1-M2`
- workspace smoke test 可作为后续 `P1-M2` 的安全起点

## 非目标

- 不在本计划中引入 `.proto` 文件、tonic codegen 或 RPC handler
- 不在本计划中实现聊天 loop、session store、event store、tool registry
- 不在本计划中实现 TUI/CLI 真正 client 行为
- 不在本计划中设计数据库 schema、memory substrate、scheduler 或 plugin system

## 执行方式建议

- 同会话逐任务执行：按 `superpowers:executing-plans` 的要求逐条落地、逐条验证，并在任务之间做人工复核。
- 新会话批量执行：在独立工作会话中按 `superpowers:executing-plans` 批量推进，并保留阶段性检查点。
