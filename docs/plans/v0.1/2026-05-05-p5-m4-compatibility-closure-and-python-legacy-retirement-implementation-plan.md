# P5-M4 Compatibility Closure And Python Legacy Retirement Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经完成 `P5-M1` gateway/plugin/skills 基线、`P5-M2` diagnostics 产品面和 `P5-M3` packaging/deployment baseline 的基础上，把仍然保留的 Hermes 兼容路径收口成明确、可查询、可执行的 v0.1 退休策略，使 `zen-agent` 不再隐式接受历史 alias 或依赖未文档化的旧单体语义。

**Architecture:** `P5-M4` 采用“static compatibility catalog + read-only compatibility control-plane + explicit legacy boundary tightening + operator-facing compatibility matrix”这条最短闭环。它不重新打开 runtime ownership、gateway/plugin/skills ingress、diagnostics surface 或 profile/deployment contract；相反，它复用已经稳定的 control-plane 和文档基线，把现有兼容层从“代码里默默保留的 fallback”提升为“产品级可见边界 + 明确退休动作”。第一版只覆盖当前仓库已经物化出来的兼容对象：`echo` alias、`legacy.echo` compatibility adapter，以及架构文档中已经明确映射过的 Hermes/Python 旧模块替换关系。

**Tech Stack:** Rust workspace, tonic gRPC, clap, serde, sqlx/sqlite, cargo test, markdown docs

---

## 当前代码基线

截至 `P5-M3` 已完成后的仓库状态，`P5-M4` 的真实前置条件已经成立：

- `crates/zen-agent-app/src/service_shell.rs` 已经把 service phase marker 冻结到 `p5-m3`，且 `supported_rpcs` 已包含：
  - `ListExtensions`
  - `SubmitGatewayPrompt`
  - `GetSessionDiagnostics`
  - `GetTaskDiagnostics`
- `P5-M1` 的外围入口已经产品化：
  - `crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs` 冻结了 `gateway.loopback`、`plugin.control-plane-observer`、`skill.safe-execution` / `skill.workspace-research`
  - `bins/zen-agent-service/src/grpc.rs` 已暴露 `ExtensionControl`
  - `bins/zen-agent-cli/src/main.rs` 已具备 `extensions`、`gateway-send`
- `P5-M2` 的 diagnostics 产品面已经成立：
  - `crates/zen-agent-app/src/session_runtime.rs` 已能聚合 session/task diagnostics
  - `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` 已具备 `DiagnosticsControl`
  - `bins/zen-agent-cli/src/main.rs` 已具备 `inspect-session`、`inspect-task`
- `P5-M3` 的 packaging/deployment baseline 已成立：
  - `bins/zen-agent-service/src/main.rs` 已具备 `serve` / `init-profile`
  - `bins/zen-agent-cli/src/config.rs` 与 `bins/zen-agent-tui/src/config.rs` 已收口到 profile-aware endpoint resolution
  - `docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md` 已冻结本地 self-host contract
- 当前仓库已经没有实际 `.py` 运行时代码残留；`rg --files -g "*.py"` 返回空结果。这意味着：
  - `P5-M4` 的重点不是“删除 Python 文件”
  - 真正需要收口的是 Rust 侧仍然保留的 Hermes 兼容语义、fallback alias 和未产品化的退休说明

当前最明确、仍然处于运行时主路径中的兼容点有：

1. `crates/zen-agent-app/src/session_runtime.rs` 中 `parse_tool_prompt(...)` 仍然接受 `tool:echo ...` 和 `tool:legacy.echo ...`
2. `crates/zen-agent-adapters/src/tools/registry.rs` 仍然把 `get_tool("echo")` 解析为 `legacy.echo`
3. `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs` 仍然把 `echo` 与 `legacy.*` 一起路由到 compatibility executor
4. `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs` 仍然接受 `"legacy.echo" | "echo"`，并输出 `"compatibility_adapter":"p4-m3"`
5. `crates/zen-agent-adapters/src/policy/static_personal_policy.rs` 仍然对 `"legacy.echo" | "echo"` 一并走 approval policy
6. `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` 已经给出 Hermes 模块到 Rust 落点的映射，但目前还没有一份产品化 compatibility matrix 来冻结：
  - 哪些旧路径已经被替代
  - 哪些仅作为 v0.1 兼容桥保留
  - 哪些已经明确退休
  - 用户/operator 应该如何迁移

因此，`P5-M4` 的真实缺口不是“再做一轮大迁移”，而是：

1. 兼容边界还停留在代码细节里，没有正式 read-only compatibility surface
2. `echo` 这种隐式 alias 仍能进入主路径，v0.1 边界不够清晰
3. Hermes/Python 旧模块与当前 Rust 产品面的替代关系还没有收口成正式 compatibility matrix
4. operator 还无法通过 CLI/gRPC 查询兼容保留/退休状态
5. `Phase 5` 文档还没有冻结 `P5-M4` 的 compatibility retirement baseline

## P5-M4 约束摘要

- 不重新引入 Python runtime、Python subprocess bridge 或 hermes 单体 fallback
- 不扩张 compatibility layer；只能收紧和显式化当前已经存在的兼容点
- 不重新打开 `P5-M1` gateway/plugin/skills ownership，不新增动态 marketplace / MCP / WASM
- 不重新打开 `P5-M2` diagnostics 的 runtime truth model；compatibility surface 只做 read-only release/retirement 状态，不造第二套运行时
- 不重新打开 `P5-M3` profile/layout/deployment contract；compatibility matrix 必须建立在现有单用户部署姿态之上
- `P5-M4` 第一版只覆盖已经有明确代码落点的兼容对象：
  - `tool:echo` alias
  - `tool:legacy.echo` compatibility bridge
  - `cli.py`
  - `ui-tui/`
  - `tui_gateway/`
  - `hermes_state.py`
  - `gateway/`
  - `plugins/`
- 不在 `P5-M4` 新增自动迁移器；第一版先冻结 matrix、read-only status surface 和显式退休动作

## 推荐切片

推荐把 `P5-M4` 压成 5 个窄任务：

1. 用失败测试冻结 compatibility matrix、read-only surface 和 `echo` alias retirement contract
2. 在 domain / ports / adapters / app 层建立静态 compatibility catalog 与 read model
3. 暴露 `CompatibilityControl` gRPC surface，并补齐 CLI compatibility 命令
4. 收紧 legacy tool compatibility 边界：退休隐式 `echo` alias，仅保留显式 `legacy.echo`
5. 升级 phase marker、冻结 compatibility baseline 与 operator matrix，并回链 milestones/roadmap

额外执行约束：

- `legacy.echo` 可以继续作为 v0.1 compatibility bridge 保留，但必须是显式名称，不能再由裸 `echo` 隐式进入
- compatibility surface 优先表达“产品/发布边界”，不要把它做成 runtime metrics 系统
- `P5-M4` 的 matrix 与 code boundary 必须保持一致；文档不能宣称已退休，而代码仍悄悄接受
- 所有 operator-facing 输出都要给出迁移动作：
  - 用 `tool:native.echo {"text":"..."}` 走正式 native path
  - 用 `tool:legacy.echo ...` 走临时 approval-gated compatibility bridge
- 历史里程碑/计划文档可以保留历史事实，但当前 baseline、matrix、CLI/gRPC surface 必须明确“现行 v0.1 边界”

### Task 1: 冻结 P5-M4 compatibility / retirement 失败测试

**Files:**
- Create: `crates/zen-agent-app/tests/compatibility_runtime_smoke.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: 写 app 失败测试，冻结 compatibility matrix 基本条目**

Create `crates/zen-agent-app/tests/compatibility_runtime_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn compatibility_snapshot_lists_retained_replaced_and_retired_surfaces() -> Result<()> {
    let snapshot = zen_agent_app::build_compatibility_snapshot_for_p5_m4().await?;

    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "tool.echo_alias"
            && entry.status == "RETIRED"
            && entry.operator_action.contains("tool:native.echo")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "tool.legacy.echo"
            && entry.status == "RETAINED_COMPAT"
            && entry.operator_action.contains("approval")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "module.tui_gateway"
            && entry.status == "REPLACED"
            && entry.replacement_surface.contains("zen-agent-service")
    }));
    assert!(snapshot.entries.iter().any(|entry| {
        entry.entry_id == "module.hermes_state"
            && entry.status == "REPLACED"
            && entry.replacement_surface.contains("sqlite")
    }));
    Ok(())
}
```

This test intentionally freezes the first `P5-M4` scope to the current, already-materialized compatibility surfaces.

**Step 2: 写 proto 失败测试**

In `crates/zen-agent-proto/tests/proto_smoke.rs`, add:

```rust
#[test]
fn proto_exposes_phase5_compatibility_contract() {
    use zen_agent_proto::control::{
        compatibility_control_client::CompatibilityControlClient, CompatibilityEntry,
        ListCompatibilityReply, ListCompatibilityRequest,
    };

    let _client = std::any::type_name::<CompatibilityControlClient<tonic::transport::Channel>>();
    let reply = ListCompatibilityReply {
        entries: vec![CompatibilityEntry {
            entry_id: "tool.echo_alias".to_owned(),
            legacy_surface: "tool:echo".to_owned(),
            replacement_surface: "tool:native.echo".to_owned(),
            status: "RETIRED".to_owned(),
            operator_action: "use tool:native.echo {\"text\":\"...\"}".to_owned(),
            evidence_ref: "crates/zen-agent-adapters/src/tools/registry.rs".to_owned(),
        }],
    };

    assert_eq!(reply.entries[0].status, "RETIRED");
    let _ = ListCompatibilityRequest {};
}
```

**Step 3: 写 gRPC / CLI 失败测试**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add:

```rust
#[tokio::test]
async fn grpc_list_compatibility_returns_retirement_matrix() -> Result<()> {
    use zen_agent_proto::control::{
        compatibility_control_client::CompatibilityControlClient, ListCompatibilityRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut compatibility = CompatibilityControlClient::connect(endpoint.clone()).await?;
    let reply = compatibility
        .list_compatibility(ListCompatibilityRequest {})
        .await?
        .into_inner();

    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.echo_alias" && entry.status == "RETIRED"));
    assert!(reply
        .entries
        .iter()
        .any(|entry| entry.entry_id == "tool.legacy.echo" && entry.status == "RETAINED_COMPAT"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[tokio::test]
async fn compatibility_command_renders_retirement_guidance() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_compatibility_command(endpoint.clone()).await?;

    assert!(output.contains("tool.echo_alias"));
    assert!(output.contains("RETIRED"));
    assert!(output.contains("tool:native.echo"));
    assert!(output.contains("module.tui_gateway"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 4: 冻结 `echo` alias 退休行为**

In `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`, replace the old alias expectation with:

```rust
#[tokio::test]
async fn static_registry_no_longer_resolves_retired_echo_alias() -> Result<()> {
    let registry = StaticToolRegistry::for_p4_m3();
    let alias = registry.get_tool("echo").await?;

    assert!(alias.is_none());
    Ok(())
}
```

In `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`, change the alias assertion to:

```rust
assert_eq!(alias.outcome, PolicyDecisionOutcome::Deny);
assert!(alias.reason.contains("retired"));
```

In `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`, add:

```rust
#[tokio::test]
async fn retired_echo_alias_returns_migration_error() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(started.session_id.clone(), "tool:echo hello world".to_owned())
        .await
        .expect_err("echo alias should be retired");

    assert!(err.to_string().contains("tool:legacy.echo"));
    assert!(err.to_string().contains("tool:native.echo"));
    Ok(())
}
```

**Step 5: 运行失败测试**

Run:

```bash
cargo test -p zen-agent-app --test compatibility_runtime_smoke
cargo test -p zen-agent-proto --test proto_smoke proto_exposes_phase5_compatibility_contract -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_list_compatibility_returns_retirement_matrix -- --exact
cargo test -p zen-agent-cli --test cli_smoke compatibility_command_renders_retirement_guidance -- --exact
cargo test -p zen-agent-app --test tool_approval_runtime_smoke retired_echo_alias_returns_migration_error -- --exact
```

Expected: FAIL because compatibility snapshot / gRPC / CLI command do not exist yet, and `echo` alias is still accepted.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/tests/compatibility_runtime_smoke.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs crates/zen-agent-adapters/tests/tool_registry_smoke.rs crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "test: freeze p5 m4 compatibility retirement contract"
```

### Task 2: 建立静态 compatibility catalog 与 app read model

**Files:**
- Create: `crates/zen-agent-domain/src/compatibility.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-ports/src/compatibility.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-adapters/src/compatibility/mod.rs`
- Create: `crates/zen-agent-adapters/src/compatibility/static_compatibility_catalog.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/tests/static_compatibility_catalog_smoke.rs`
- Create: `crates/zen-agent-app/src/compatibility.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/compatibility_runtime_smoke.rs`

**Step 1: 定义 compatibility domain types**

Create `crates/zen-agent-domain/src/compatibility.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum CompatibilityStatus {
    Replaced,
    SupportedBaseline,
    RetainedCompat,
    Retired,
}

impl CompatibilityStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Replaced => "REPLACED",
            Self::SupportedBaseline => "SUPPORTED_BASELINE",
            Self::RetainedCompat => "RETAINED_COMPAT",
            Self::Retired => "RETIRED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityEntry {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: CompatibilityStatus,
    pub operator_action: String,
    pub evidence_ref: String,
}
```

Export it from `crates/zen-agent-domain/src/lib.rs`.

**Step 2: 定义 compatibility catalog port**

Create `crates/zen-agent-ports/src/compatibility.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::CompatibilityEntry;

#[async_trait]
pub trait CompatibilityCatalogPort: Send + Sync {
    async fn list_entries(&self) -> Result<Vec<CompatibilityEntry>>;
}
```

Export the trait from `crates/zen-agent-ports/src/lib.rs`.

**Step 3: 实现静态 compatibility catalog**

Create `crates/zen-agent-adapters/src/compatibility/static_compatibility_catalog.rs` with a `StaticCompatibilityCatalog::for_p5_m4()` that returns the current matrix:

```rust
CompatibilityEntry {
    entry_id: "tool.echo_alias".to_owned(),
    legacy_surface: "tool:echo".to_owned(),
    replacement_surface: "tool:native.echo or tool:legacy.echo".to_owned(),
    status: CompatibilityStatus::Retired,
    operator_action: "Use tool:native.echo {\"text\":\"...\"} for the preferred path, or tool:legacy.echo ... only when an approval-gated compatibility bridge is still required.".to_owned(),
    evidence_ref: "crates/zen-agent-adapters/src/tools/registry.rs".to_owned(),
}
```

Also include at least:

- `tool.legacy.echo`
- `module.cli_py`
- `module.ui_tui`
- `module.tui_gateway`
- `module.hermes_state`
- `module.gateway`
- `module.plugins`

Status rules for the first slice:

- `tool.echo_alias` => `RETIRED`
- `tool.legacy.echo` => `RETAINED_COMPAT`
- `module.cli_py` => `REPLACED`
- `module.ui_tui` => `REPLACED`
- `module.tui_gateway` => `REPLACED`
- `module.hermes_state` => `REPLACED`
- `module.gateway` => `SUPPORTED_BASELINE`
- `module.plugins` => `SUPPORTED_BASELINE`

Back this catalog by the architectural truth already frozen in:

- `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md`
- `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`
- `docs/architecture/v0.1/2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md`

Do not make the adapter parse docs at runtime. The runtime catalog should be static, explicit Rust data.

**Step 4: 建立 app compatibility read model**

Create `crates/zen-agent-app/src/compatibility.rs`:

```rust
use anyhow::Result;
use zen_agent_domain::CompatibilityEntry;
use zen_agent_ports::CompatibilityCatalogPort;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityMatrixSnapshot {
    pub entries: Vec<CompatibilityEntrySnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEntrySnapshot {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: String,
    pub operator_action: String,
    pub evidence_ref: String,
}

#[derive(Debug, Clone)]
pub struct CompatibilityAppService<C> {
    catalog: C,
}
```

Add:

```rust
impl<C> CompatibilityAppService<C>
where
    C: CompatibilityCatalogPort,
{
    pub fn new(catalog: C) -> Self;

    pub async fn list_compatibility(&self) -> Result<CompatibilityMatrixSnapshot>;
}
```

Map `CompatibilityEntry.status.as_str()` into snapshot strings so gRPC/CLI remain string-based and stable.

In `crates/zen-agent-app/src/lib.rs`:

- export `CompatibilityAppService`, `CompatibilityEntrySnapshot`, `CompatibilityMatrixSnapshot`
- add:

```rust
pub async fn build_compatibility_snapshot_for_p5_m4() -> anyhow::Result<CompatibilityMatrixSnapshot> {
    let service = CompatibilityAppService::new(StaticCompatibilityCatalog::for_p5_m4());
    service.list_compatibility().await
}
```

**Step 5: 跑 app / adapter 测试**

Run:

```bash
cargo test -p zen-agent-adapters --test static_compatibility_catalog_smoke
cargo test -p zen-agent-app --test compatibility_runtime_smoke
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/compatibility.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-ports/src/compatibility.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-adapters/src/compatibility/mod.rs crates/zen-agent-adapters/src/compatibility/static_compatibility_catalog.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/static_compatibility_catalog_smoke.rs crates/zen-agent-app/src/compatibility.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/compatibility_runtime_smoke.rs
git commit -m "feat: add p5 m4 compatibility catalog and app snapshot"
```

### Task 3: 暴露 read-only `CompatibilityControl` gRPC surface 与 CLI 命令

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: 定义 compatibility proto contract**

Extend `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` with:

```proto
message ListCompatibilityRequest {}

message CompatibilityEntry {
  string entry_id = 1;
  string legacy_surface = 2;
  string replacement_surface = 3;
  string status = 4;
  string operator_action = 5;
  string evidence_ref = 6;
}

message ListCompatibilityReply {
  repeated CompatibilityEntry entries = 1;
}

service CompatibilityControl {
  rpc ListCompatibility(ListCompatibilityRequest) returns (ListCompatibilityReply);
}
```

Keep the contract read-only. Do not add write actions like “retire entry” or “toggle compatibility”.

**Step 2: 接入 gRPC server**

In `bins/zen-agent-service/src/grpc.rs`:

- add `compatibility_control_server::{CompatibilityControl, CompatibilityControlServer}`
- add a `compatibility` field backed by `CompatibilityAppService<StaticCompatibilityCatalog>`
- implement:

```rust
#[tonic::async_trait]
impl CompatibilityControl for ControlPlaneGrpc {
    async fn list_compatibility(
        &self,
        _request: tonic::Request<ListCompatibilityRequest>,
    ) -> Result<tonic::Response<ListCompatibilityReply>, tonic::Status> {
        let snapshot = self.compatibility.list_compatibility().await.map_err(internal_error)?;
        Ok(tonic::Response::new(ListCompatibilityReply {
            entries: snapshot
                .entries
                .into_iter()
                .map(|entry| zen_agent_proto::control::CompatibilityEntry {
                    entry_id: entry.entry_id,
                    legacy_surface: entry.legacy_surface,
                    replacement_surface: entry.replacement_surface,
                    status: entry.status,
                    operator_action: entry.operator_action,
                    evidence_ref: entry.evidence_ref,
                })
                .collect(),
        }))
    }
}
```

Register `CompatibilityControlServer::new(grpc.clone())`.

**Step 3: 增加 CLI compatibility client 与命令**

In `bins/zen-agent-cli/src/client.rs`, add:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompatibilityEntrySnapshot {
    pub entry_id: String,
    pub legacy_surface: String,
    pub replacement_surface: String,
    pub status: String,
    pub operator_action: String,
    pub evidence_ref: String,
}

pub async fn list_compatibility(endpoint: String) -> Result<Vec<CompatibilityEntrySnapshot>>;
```

In `bins/zen-agent-cli/src/main.rs`, add:

```rust
Compatibility,
```

and wire it to:

```rust
print!("{}", zen_agent_cli::run_compatibility_command(endpoint).await?);
```

In `bins/zen-agent-cli/src/lib.rs`, add:

```rust
pub async fn run_compatibility_command(endpoint: String) -> Result<String> {
    let entries = client::list_compatibility(endpoint).await?;
    Ok(entries
        .into_iter()
        .map(|entry| {
            format!(
                concat!(
                    "entry_id: {entry_id}\n",
                    "legacy_surface: {legacy_surface}\n",
                    "replacement_surface: {replacement_surface}\n",
                    "status: {status}\n",
                    "operator_action: {operator_action}\n",
                    "evidence_ref: {evidence_ref}\n"
                ),
                entry_id = entry.entry_id,
                legacy_surface = entry.legacy_surface,
                replacement_surface = entry.replacement_surface,
                status = entry.status,
                operator_action = entry.operator_action,
                evidence_ref = entry.evidence_ref,
            )
        })
        .collect::<Vec<_>>()
        .join("\n"))
}
```

Keep output plain text and grep-friendly. No table-rendering dependency is needed.

**Step 4: 跑 proto / gRPC / CLI 测试**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke proto_exposes_phase5_compatibility_contract -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_list_compatibility_returns_retirement_matrix -- --exact
cargo test -p zen-agent-cli --test cli_smoke compatibility_command_renders_retirement_guidance -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/src/lib.rs crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: expose p5 m4 compatibility control surface"
```

### Task 4: 收紧 legacy tool compatibility 边界，退休隐式 `echo` alias

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-adapters/src/tools/registry.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs`
- Modify: `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`
- Modify: `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 退休 registry alias 解析**

In `crates/zen-agent-adapters/src/tools/registry.rs`, remove:

```rust
if tool_name == "echo" {
    return Ok(self
        .tools
        .iter()
        .find(|tool| tool.name == "legacy.echo")
        .cloned());
}
```

so that `get_tool("echo")` returns `None`.

The canonical listed tools remain:

- `native.echo`
- `legacy.echo`

There should no longer be an implicit public alias.

**Step 2: 收紧 policy 与 executor**

In `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`, split behavior:

```rust
"native.echo" => PolicyDecision::allow(...),
"legacy.echo" => PolicyDecision::require_approval(...),
"echo" => PolicyDecision::deny(
    &request.tool_name,
    "tool alias retired in p5-m4; use tool:native.echo or tool:legacy.echo",
),
```

In `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs`, route only `legacy.*` to legacy executor:

```rust
if request.tool_name.starts_with("legacy.") {
    return self.legacy.execute_tool(request).await;
}
```

In `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs`, accept only:

```rust
"legacy.echo" => { ... }
```

and return a targeted error for `"echo"`:

```rust
Err(anyhow!("tool alias `echo` retired in p5-m4; use `legacy.echo` or `native.echo`"))
```

**Step 3: 收紧 prompt parser 与用户错误信息**

In `crates/zen-agent-app/src/session_runtime.rs`, update `parse_tool_prompt(...)`:

- remove `"echo"` from the text-to-JSON wrapping branch
- keep `"legacy.echo"` as explicit compatibility sugar
- if user provides `tool:echo hello`, return a clear error from the submit path:

```rust
"tool alias `echo` retired in p5-m4; use `tool:native.echo {\"text\":\"...\"}` or `tool:legacy.echo ...`"
```

This keeps `P5-M4` narrow:

- preferred path: `tool:native.echo {"text":"..."}`
- explicit temporary compatibility path: `tool:legacy.echo ...`
- hidden alias: removed

**Step 4: 更新测试并跑回归**

Representative assertions:

- `tool_registry_smoke.rs`: `get_tool("echo")` is `None`
- `static_personal_policy_smoke.rs`: `echo` is `Deny`, `legacy.echo` is `RequireApproval`
- `legacy_tool_compatibility_smoke.rs`: `legacy.echo` still works and still emits `"compatibility_adapter":"p4-m3"`
- `tool_approval_runtime_smoke.rs`: `tool:echo ...` now returns migration guidance error
- `grpc_smoke.rs`: existing `grpc_legacy_tool_requires_policy_approval_then_executes_after_approval` continues to pass with `tool:legacy.echo hello`

Run:

```bash
cargo test -p zen-agent-adapters --test tool_registry_smoke
cargo test -p zen-agent-adapters --test static_personal_policy_smoke
cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke grpc_legacy_tool_requires_policy_approval_then_executes_after_approval -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-adapters/src/tools/registry.rs crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs crates/zen-agent-adapters/src/policy/static_personal_policy.rs crates/zen-agent-adapters/tests/tool_registry_smoke.rs crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: retire implicit echo alias for p5 m4"
```

### Task 5: 冻结 p5-m4 phase marker、compatibility baseline 与 operator matrix

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md`
- Create: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/plans/v0.1/2026-05-05-p5-m4-compatibility-closure-and-python-legacy-retirement-implementation-plan.md`

**Step 1: 升级 phase marker 到 `p5-m4`**

Update `crates/zen-agent-app/src/service_shell.rs`:

```rust
phase: "p5-m4".to_owned()
```

and add:

```rust
"ListCompatibility".to_owned(),
```

to `supported_rpcs`.

Mirror the new expectations in `crates/zen-agent-app/tests/service_shell_smoke.rs`, `bins/zen-agent-service/tests/grpc_smoke.rs` and `bins/zen-agent-cli/tests/cli_smoke.rs`.

**Step 2: 写 compatibility baseline 文档**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md`:

```markdown
# Zen Agent Compatibility Closure And Python Legacy Retirement Baseline

## 目的

冻结 `P5-M4` 已成立的 compatibility/retirement contract，使 `P5-M5` 可以直接围绕 `v0.1` 做发布收口，而不需要重新打开 Hermes 旧路径保留边界。

## P5-M4 已成立范围

- read-only compatibility matrix control-plane
- CLI compatibility inspection command
- `tool:echo` 隐式 alias 退休
- `tool:legacy.echo` 作为显式 approval-gated compatibility bridge 保留
- Hermes 关键旧模块到 Rust 产品面的替换状态被正式矩阵化

## 执行合同

- `zen-agent` 不内嵌 Python runtime
- v0.1 不接受未文档化的隐式兼容入口
- 兼容桥必须显式命名、可审计、可迁移
- 发布与运维以 Rust control-plane 为真相源

## 明确延后项

- 自动迁移器
- 多版本兼容测试矩阵
- 对 hermes 仓库做联动自动验证
- 更广泛的 legacy tool / plugin surface 迁移
```

**Step 3: 写 operator-facing compatibility matrix**

Create `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md` with at least the following rows:

| Legacy Surface | Rust Replacement | v0.1 Status | Operator Action |
|------|------|------|------|
| `tool:echo` | `tool:native.echo` / `tool:legacy.echo` | Retired | Update prompts and tests; do not rely on implicit alias |
| `tool:legacy.echo` | explicit compatibility bridge | Retained compat | Approval required; only use when native path is not suitable |
| `cli.py` | `zen-agent-cli` | Replaced | Use profile-aware CLI commands |
| `ui-tui/` | `zen-agent-tui` | Replaced | Use Rust TUI against gRPC service |
| `tui_gateway/` | `zen-agent-service` + gRPC | Replaced | Do not route TUI through Python bridge |
| `hermes_state.py` | `zen-agent-adapters/sqlite` | Replaced | Treat SQLite runtime stores as source of truth |
| `gateway/` | `gateway.loopback` + `SubmitGatewayPrompt` | Supported baseline | External adapters must speak control-plane |
| `plugins/` | extension catalog + plugin RPC consumption | Supported baseline | Consume only supported RPCs |

The matrix should also include:

- evidence refs to code/docs
- migration notes
- whether the surface is allowed in v0.1 release validation

**Step 4: 回链 milestones / roadmap**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`, under `P5-M4`, add:

- implementation plan link:
  - `docs/plans/v0.1/2026-05-05-p5-m4-compatibility-closure-and-python-legacy-retirement-implementation-plan.md`
- baseline link:
  - `docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md`
- compatibility matrix link:
  - `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- acceptance evidence:
  - compatibility app snapshot tests
  - proto compatibility contract tests
  - gRPC / CLI compatibility surface tests
  - retired `echo` alias regression tests

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 5 key milestone documents, add:

- `2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md`

**Step 5: 跑外层回归**

Run:

```bash
cargo test -p zen-agent-app --test service_shell_smoke
cargo test -p zen-agent-app --test compatibility_runtime_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-adapters --test tool_registry_smoke
cargo test -p zen-agent-adapters --test static_personal_policy_smoke
cargo test --workspace
```

Expected: PASS with `p5-m4` phase marker, `ListCompatibility` supported RPC, retired `echo` alias and compatibility matrix docs in place.

**Step 6: 回写计划实际差异**

If implementation differs, update this plan with:

- actual proto message/service names
- actual CLI command name
- actual compatibility matrix rows
- whether any additional legacy surface was included or deferred
- whether `legacy.echo` remains in v0.1 or is further narrowed before release

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/plans/v0.1/2026-05-05-p5-m4-compatibility-closure-and-python-legacy-retirement-implementation-plan.md
git commit -m "docs: freeze p5 m4 compatibility retirement baseline"
```

## 完成定义

`P5-M4` 完成时，应同时满足：

- service phase marker 已进入 `p5-m4`
- control-plane 正式支持 read-only compatibility matrix 查询
- CLI 能输出 operator-facing compatibility/retirement guidance
- `tool:echo` 隐式 alias 已退休，不再进入运行时主路径
- `tool:legacy.echo` 仍可作为显式 approval-gated compatibility bridge 使用
- Hermes 关键旧模块与 Rust 产品面的替代关系有正式 compatibility matrix
- `P5-M4` baseline 文档、milestones 回链和 roadmap 回链齐备
- `v0.1` 兼容边界从“隐式遗留”变成“显式、可查询、可验证的发布合同”

## 明确不在本计划中实现

- 自动迁移历史 transcript / prompt 文本中的 `tool:echo`
- 动态扫描 hermes 仓库并自动生成 matrix
- 多版本并行兼容测试
- 对未落地到当前仓库的 Hermes 能力做全面替代
- 新的 Python compatibility bridge
- 扩张 plugin/skills/gateway 为企业级兼容层

## 实际落地差异（待实现后回填）

- 当前仓库已无 `.py` 文件，`P5-M4` 的“Python 旧路径退休”实际落点将以 compatibility matrix 和运行时边界收紧为主
- 实际实现中 `tool:echo` 已直接退休并返回显式迁移错误，要求用户切换到 `tool:native.echo {"text":"..."}` 或 `tool:legacy.echo ...`
- `CompatibilityControl` 已按原计划落地，没有退化为仅 CLI surface
- `legacy.echo` 当前仍保留为显式 approval-gated compatibility bridge，供 `v0.1` 发布前兼容收口使用
