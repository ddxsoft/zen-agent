# P5-M5 v0.1 Release Closure Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经完成 `P5-M1` gateway/plugin/skills 基线、`P5-M2` diagnostics 产品面、`P5-M3` packaging/deployment baseline、`P5-M4` compatibility retirement baseline 的基础上，冻结 `zen-agent` 的首个 `v0.1` 发布合同，使其具备可验证的发布说明、安装与回滚路径、已知限制清单和统一发布回归。

**Architecture:** `P5-M5` 采用“release-contract docs + profile-backed release validation smoke + final phase marker + milestone/roadmap closure”这条最短闭环。它不再扩张新的 runtime ownership、控制面或生态接口，而是复用已经成立的 `ListExtensions` / `SubmitGatewayPrompt` / diagnostics / packaging / compatibility surfaces，把当前仓库里分散存在的产品能力收口成一个可对外定义、可执行验证、可回滚的 `v0.1` 产品姿态。

**Tech Stack:** Rust workspace, tokio, tonic gRPC, clap, sqlx/sqlite, cargo test, markdown docs

---

## 当前代码基线

截至当前仓库状态，`P5-M5` 的真实前置条件已经成立：

- `crates/zen-agent-app/src/service_shell.rs` 已把 phase marker 冻结在 `p5-m4`，并明确支持：
  - `ListExtensions`
  - `SubmitGatewayPrompt`
  - `ListCompatibility`
  - `GetSessionDiagnostics`
  - `GetTaskDiagnostics`
- `P5-M1` 的 gateway/plugin/skills 产品面已经稳定：
  - `bins/zen-agent-service/src/grpc.rs` 已暴露 `ExtensionControl`
  - `bins/zen-agent-cli/src/main.rs` 已具备 `extensions`、`gateway-send`
  - `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs` 已覆盖 gateway binding 和 skill attach 路径
- `P5-M2` 的运维与诊断产品面已经稳定：
  - `DiagnosticsControl` 已进入 proto / gRPC / CLI / TUI
  - `bins/zen-agent-service/tests/grpc_smoke.rs`、`bins/zen-agent-cli/tests/cli_smoke.rs`、`bins/zen-agent-tui/tests/tui_smoke.rs` 已覆盖 diagnostics 回归
- `P5-M3` 的 packaging/deployment baseline 已稳定：
  - `bins/zen-agent-service/src/main.rs` 已具备 `serve` / `init-profile`
  - `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md` 已给出 workspace-local self-host 路径
  - `bins/zen-agent-service/tests/deployment_smoke.rs` 已验证 profile init、service restart、CLI/TUI 共享部署
- `P5-M4` 的 compatibility retirement baseline 已稳定：
  - `CompatibilityControl` 已成立
  - CLI 已具备 `compatibility` 命令
  - `tool:echo` 已退休，`tool:legacy.echo` 保留为显式 approval-gated compatibility bridge
  - `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md` 已冻结 Hermes 关键旧入口的替代状态

因此，`P5-M5` 的真实缺口已经不是“继续做新功能”，而是：

1. 还没有一份最终 `v0.1` 发布收口文档，把支持能力、非目标、兼容边界、运维入口和回滚策略一次性讲清楚
2. 还没有 `v0.1` release notes 与 known limitations 清单
3. 还没有一条专门面向发布验收的 profile-backed release regression，把 `status/extensions/compatibility/diagnostics/deployment` 串成同一条闭环
4. `Phase 5` 里程碑与 roadmap 还没有把 `P5-M5` 作为正式 closure artifact 回链
5. service phase marker 仍停留在 `p5-m4`，没有进入最终 `p5-m5`

## P5-M5 约束摘要

- 不新增新的 gRPC service、CLI 子命令、TUI 视图或运行时 owner
- 不重新打开 `P5-M1` 到 `P5-M4` 已冻结的 contract，只做发布收口与验证
- 不把 `P5-M5` 扩大成安装器、Docker/Kubernetes、systemd/Windows Service、自动升级器或 release channel
- 不引入 team/tenant/namespace/operator cockpit 等企业化边界
- 发布合同必须明确区分：
  - 已支持能力
  - 已知限制
  - 非目标
  - 兼容桥保留/退休状态
  - 单用户本地 self-host 的运维与回滚动作
- 发布回归必须建立在已有 profile-aware deployment contract 之上，不旁路 `.zen-agent/` layout

## 推荐切片

推荐把 `P5-M5` 压成 5 个窄任务：

1. 用失败测试冻结 `v0.1` release closure 所需的文档合同、phase marker 和端到端发布回归
2. 为现有 CLI/TUI 增加最小 profile-aware release validation helpers，并落地统一 release smoke
3. 编写 `v0.1` release closure / release notes / known limitations / validation-and-rollback runbook
4. 升级 phase marker 到 `p5-m5`，回链 milestones/roadmap，并把 quickstart 纳入最终发布文档集合
5. 跑统一发布回归并回写本计划中的实际落地差异

额外执行约束：

- 发布文档要以当前代码和已存在 baseline 为真相源，不允许文档超前声明未实现能力
- release regression 要证明“用户按当前仓库给出的 self-host 路径操作，可以完成安装、检查、诊断、兼容确认与重启恢复”
- `P5-M5` 不新增新的运行时事实，只组织现有事实
- 兼容矩阵、quickstart、release notes、known limitations 之间不能互相冲突

### Task 1: 冻结 P5-M5 release closure 失败测试

**Files:**
- Create: `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`
- Create: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 写 release docs contract 失败测试**

Create `bins/zen-agent-service/tests/phase5_release_contract_smoke.rs`:

```rust
use std::{
    fs,
    path::{Path, PathBuf},
};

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
fn v0_1_release_closure_doc_freezes_supported_capabilities_non_goals_and_rollback() {
    let doc = read_workspace_file("docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md");

    assert!(doc.contains("## Supported Capabilities"));
    assert!(doc.contains("## Non-Goals"));
    assert!(doc.contains("## Compatibility Boundary"));
    assert!(doc.contains("## Operations Entry Points"));
    assert!(doc.contains("## Rollback Strategy"));
    assert!(doc.contains("gateway.loopback"));
    assert!(doc.contains("DiagnosticsControl"));
    assert!(doc.contains("tool:legacy.echo"));
}

#[test]
fn phase5_milestones_and_roadmap_link_v0_1_release_artifacts() {
    let roadmap = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md");
    let phase5 = read_workspace_file("docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md");

    assert!(roadmap.contains("2026-05-05-zen-agent-v0.1-release-closure.md"));
    assert!(phase5.contains("2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-notes.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-known-limitations.md"));
    assert!(phase5.contains("2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md"));
}
```

**Step 2: 写 profile-backed release regression 失败测试**

Create `bins/zen-agent-service/tests/release_closure_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn local_profile_release_validation_covers_status_extensions_compatibility_and_diagnostics() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    let addr = reserve_local_addr().await?;
    write_profile_endpoints(&layout, addr)?;
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    let extensions =
        zen_agent_cli::run_extensions_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    let compatibility = zen_agent_cli::run_compatibility_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
    )
    .await?;
    let tui =
        zen_agent_tui::run_dashboard_once_with_profile_for_test(None, Some(layout.profile_dir.clone()), 120, 24)
            .await?;

    assert!(status.contains("p5-m5"));
    assert!(extensions.contains("gateway.loopback"));
    assert!(compatibility.contains("tool.echo_alias"));
    assert!(tui.contains("SERVING"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

Keep helpers local to the test file or reuse the `deployment_smoke.rs` style helpers already in this crate.

**Step 3: 冻结 `p5-m5` phase marker**

In `crates/zen-agent-app/tests/service_shell_smoke.rs`, `bins/zen-agent-service/tests/grpc_smoke.rs`, `bins/zen-agent-cli/tests/cli_smoke.rs`, `bins/zen-agent-tui/tests/tui_smoke.rs`, replace the current `p5-m4` expectation with:

```rust
assert_eq!(reply.phase, "p5-m5");
```

or:

```rust
assert!(output.contains("p5-m5"));
```

Do not change the supported RPC set in this task; `P5-M5` is a release closure, not a new surface-expansion milestone.

**Step 4: 运行失败测试**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke
cargo test -p zen-agent-service --test release_closure_smoke
cargo test -p zen-agent-app --test service_shell_smoke
cargo test -p zen-agent-service --test grpc_smoke grpc_version_reports_workspace_version -- --exact
cargo test -p zen-agent-cli --test cli_smoke status_command_reports_runtime_snapshot -- --exact
cargo test -p zen-agent-tui --test tui_smoke status_screen_renders_control_plane_snapshot -- --exact
```

Expected: FAIL because the `v0.1` release documents do not exist yet and phase marker is still `p5-m4`.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/phase5_release_contract_smoke.rs bins/zen-agent-service/tests/release_closure_smoke.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "test: freeze p5 m5 release closure contract"
```

### Task 2: 增加 profile-aware release validation helpers，并落地统一 release smoke

**Files:**
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Modify: `bins/zen-agent-service/tests/deployment_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 为 CLI 增加 profile-aware wrappers**

In `bins/zen-agent-cli/src/lib.rs`, add wrappers that mirror the already existing `run_status_command_with_profile(...)`:

```rust
pub async fn run_extensions_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_extensions_command(endpoint).await
}

pub async fn run_compatibility_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_compatibility_command(endpoint).await
}

pub async fn run_inspect_session_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    after_sequence_no: u64,
    limit: u32,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_inspect_session_command(endpoint, session_id, after_sequence_no, limit).await
}
```

These wrappers are intentionally thin. Do not invent a new release-specific CLI module.

**Step 2: 如果需要，为 TUI 增加最小 profile-aware diagnostics wrapper**

Only if `release_closure_smoke.rs` needs it, add one helper in `bins/zen-agent-tui/src/lib.rs`:

```rust
pub async fn run_session_diagnostics_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    session_id: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let endpoint = config::service_endpoint_with_profile(endpoint, profile_dir)?;
    run_session_diagnostics_once_for_test(endpoint, session_id, width, height).await
}
```

Prefer not to add more wrappers than the release smoke actually needs.

**Step 3: 完成 release smoke，串起已有产品面**

Finish `bins/zen-agent-service/tests/release_closure_smoke.rs` so it proves one profile-backed deployment can完成以下动作：

1. `init-profile` 物化 `.zen-agent/` layout
2. `serve` 路径启动 service
3. CLI `status` 验证 phase / supported RPCs
4. CLI `extensions` 验证 gateway/plugin/skill catalog
5. CLI `compatibility` 验证 retirement matrix
6. 创建至少一个 session/task，再通过 CLI `inspect-session` 或 gRPC diagnostics 验证 runtime facts
7. 停止并重启 service，验证 deployment state 和 diagnostics 仍可读

Representative test flow:

```rust
let started = start_session(endpoint.clone()).await?;
submit_prompt(
    endpoint.clone(),
    started.clone(),
    "tool:native.echo {\"text\":\"release diagnostics\"}",
)
.await?;

let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
    None,
    Some(layout.profile_dir.clone()),
    started,
    0,
    12,
)
.await?;

assert!(diagnostics.contains("consumed_tool_units"));
assert!(diagnostics.contains("ToolCallCompleted"));
```

Keep the release smoke product-facing:

- no direct SQLite assertions beyond what existing deployment smoke already covers
- no new fake adapters
- no bypass of the current profile/config contract

**Step 4: 跑 release smoke 与外层回归**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke
cargo test -p zen-agent-service --test deployment_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-service/tests/release_closure_smoke.rs bins/zen-agent-service/tests/deployment_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: add profile-backed v0.1 release validation smoke"
```

### Task 3: 编写 v0.1 release closure、release notes、known limitations、validation-and-rollback runbook

**Files:**
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md`
- Create: `docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md`
- Create: `docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md`
- Create: `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`
- Modify: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`

**Step 1: 写最终 release closure 文档**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md`:

```markdown
# Zen Agent v0.1 Release Closure

## Purpose

冻结 `zen-agent` 首个正式 `v0.1` 发布合同，明确当前支持能力、非目标、兼容边界、运维入口和回滚策略。

## Supported Capabilities

- `zen-agent-service` 作为唯一 runtime owner
- `zen-agent-cli` / `zen-agent-tui` 作为 thin client
- `gateway.loopback` + `SubmitGatewayPrompt`
- extension catalog: gateway / plugin / skill descriptors
- `DiagnosticsControl` + CLI/TUI diagnostics views
- workspace-local `.zen-agent/` single-user self-host deployment
- `CompatibilityControl` + Hermes compatibility matrix

## Non-Goals

- multi-tenant / team / namespace / operator cockpit
- Docker / Kubernetes / system service packaging
- plugin marketplace / MCP / WASM / dynamic loading
- remote config management / automatic upgrade channel

## Compatibility Boundary

- retired: `tool:echo`
- retained compat: `tool:legacy.echo`
- replaced: `cli.py`, `ui-tui/`, `tui_gateway/`, `hermes_state.py`
- supported baseline: `gateway/`, `plugins/`

## Operations Entry Points

- `zen-agent-service init-profile`
- `zen-agent-service serve`
- `zen-agent-cli status`
- `zen-agent-cli extensions`
- `zen-agent-cli compatibility`
- `zen-agent-cli inspect-session <session_id>`

## Rollback Strategy

- 保留上一版 release binary
- 保留 `.zen-agent/` profile 与 `state.sqlite3`
- 如新版本回归，仅回退 binary，不改写 runtime state schema
- 使用 `status` / `compatibility` / diagnostics 确认回退后 control-plane 仍可读
```

This document must explicitly point back to:

- `2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`
- `2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md`
- `2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md`
- `2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md`

**Step 2: 写 `v0.1` release notes**

Create `docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md` with concise operator-facing sections:

```markdown
# Zen Agent v0.1 Release Notes

## What Is Included

- gateway/plugin/skills ingress baseline
- diagnostics surface
- single-user self-host profile/deployment baseline
- Hermes compatibility retirement baseline

## Upgrade Notes

- `tool:echo` is retired
- prefer `tool:native.echo {"text":"..."}`
- keep `tool:legacy.echo` only for explicit compatibility needs

## Validation Checklist

- `cargo build --release`
- `zen-agent-service init-profile`
- `zen-agent-service serve`
- `zen-agent-cli status`
- `zen-agent-cli compatibility`
- `zen-agent-cli inspect-session <session_id>`
```

Do not turn release notes into a second architecture baseline.

**Step 3: 写 known limitations 清单**

Create `docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md`:

```markdown
# Zen Agent v0.1 Known Limitations

- only single-user local/self-host deployment is supported
- no Docker/systemd/Windows Service packaging contract
- no plugin marketplace, dynamic plugin loading, MCP, or WASM execution
- no external observability sink such as Prometheus/OpenTelemetry
- no enterprise tenancy, team governance, namespace, or operator cockpit
- `tool:legacy.echo` remains as a temporary explicit compatibility bridge
```

Each limitation should map back to an already documented deferred item, not a speculative future feature.

**Step 4: 写 validation-and-rollback runbook**

Create `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`:

```markdown
# Zen Agent v0.1 Release Validation And Rollback Runbook

## Validation

1. Build release binaries: `cargo build --release`
2. Initialize profile: `./target/release/zen-agent-service init-profile`
3. Start service: `./target/release/zen-agent-service serve`
4. Validate control-plane: `./target/release/zen-agent-cli status`
5. Validate extension surface: `./target/release/zen-agent-cli extensions`
6. Validate compatibility surface: `./target/release/zen-agent-cli compatibility`
7. Validate diagnostics after one prompt/task

## Rollback

1. Stop the current service process
2. Restore previous release binaries
3. Reuse the same `.zen-agent/` profile directory
4. Start the previous service binary with `serve`
5. Confirm `status`, `compatibility`, and diagnostics surfaces are readable
```

Keep the rollback scope strictly single-user and binary-only. Do not introduce schema migration rollback semantics unless the current code actually supports them.

**Step 5: 把 quickstart 纳入正式发布文档集合**

Update `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md` so it:

- states it is the install/boot path for `v0.1`
- links to release notes
- links to known limitations
- links to validation-and-rollback runbook

Representative addition:

```markdown
This quickstart is the supported install/start path for `zen-agent v0.1`.

See also:

- `2026-05-05-zen-agent-v0.1-release-notes.md`
- `2026-05-05-zen-agent-v0.1-known-limitations.md`
- `2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`
```

**Step 6: 跑 release docs contract 测试**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke
```

Expected: PASS.

**Step 7: Commit**

```bash
git add docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md
git commit -m "docs: add v0.1 release closure and operator runbooks"
```

### Task 4: 升级 phase marker 到 `p5-m5`，并回链 milestones/roadmap

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md`

**Step 1: 升级 service phase marker**

In `crates/zen-agent-app/src/service_shell.rs`, update:

```rust
phase: "p5-m5".to_owned()
```

Do not change `supported_rpcs`. `P5-M5` should announce final release closure, not a bigger control-plane.

**Step 2: 更新 outer smoke tests**

Update assertions in:

- `crates/zen-agent-app/tests/service_shell_smoke.rs`
- `bins/zen-agent-service/tests/grpc_smoke.rs`
- `bins/zen-agent-cli/tests/cli_smoke.rs`
- `bins/zen-agent-tui/tests/tui_smoke.rs`

Representative assertions:

```rust
assert_eq!(reply.phase, "p5-m5");
assert!(output.contains("p5-m5"));
```

Keep the expected supported RPC list stable:

- `ListExtensions`
- `SubmitGatewayPrompt`
- `ListCompatibility`
- `GetSessionDiagnostics`
- `GetTaskDiagnostics`

**Step 3: 回链 `P5-M5` 里程碑**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`, under `P5-M5`, add:

- implementation plan link:
  - `docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md`
- release closure link:
  - `docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md`
- release notes link:
  - `docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md`
- known limitations link:
  - `docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md`
- validation and rollback runbook link:
  - `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`
- install doc link:
  - `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`
- acceptance evidence:
  - release docs contract tests
  - profile-backed release closure smoke
  - gateway/plugin/skills + diagnostics + compatibility + deployment release regression

**Step 4: 回链 roadmap**

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 5 key milestone documents, add:

- `2026-05-05-zen-agent-v0.1-release-closure.md`

If you keep roadmap concise, do not add every operator doc there; one final release closure doc is enough, while milestones can hold the full artifact set.

**Step 5: 跑 phase / roadmap 相关回归**

Run:

```bash
cargo test -p zen-agent-app --test service_shell_smoke
cargo test -p zen-agent-service --test grpc_smoke grpc_version_reports_workspace_version -- --exact
cargo test -p zen-agent-service --test phase5_release_contract_smoke
```

Expected: PASS with `p5-m5`.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md
git commit -m "docs: freeze p5 m5 v0.1 release closure"
```

### Task 5: 跑统一发布回归并回写实际差异

**Files:**
- Modify: `docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md`

**Step 1: 跑 targeted release regression**

Run:

```bash
cargo test -p zen-agent-service --test phase5_release_contract_smoke
cargo test -p zen-agent-service --test release_closure_smoke
cargo test -p zen-agent-service --test deployment_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke
cargo test -p zen-agent-app --test diagnostics_runtime_smoke
cargo test -p zen-agent-app --test compatibility_runtime_smoke
```

Expected: PASS with the following release surfaces still intact:

- gateway/plugin/skills ingress
- diagnostics inspection
- packaging/deployment restart stability
- compatibility matrix + retired alias boundary
- phase marker `p5-m5`

**Step 2: 跑全量 workspace 回归**

Run:

```bash
cargo test --workspace
```

Expected: PASS.

**Step 3: 回写计划中的实际差异**

If implementation differs, update this plan with:

- actual release smoke helper names
- whether any profile-aware wrapper was unnecessary
- actual release doc filenames if they changed
- actual rollback wording if constrained by the current binary/runtime contract
- whether roadmap only links the final closure doc or the full doc set

**Step 4: Commit**

```bash
git add docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md
git commit -m "docs: finalize p5 m5 release closure plan"
```

## 完成定义

`P5-M5` 完成时，应同时满足：

- service phase marker 已进入 `p5-m5`
- `v0.1` 发布说明、安装路径、兼容矩阵、已知限制和 validation/rollback runbook 齐备
- 至少一份最终 release closure 文档明确列出：
  - 支持能力
  - 非目标
  - compatibility boundary
  - operations entry points
  - rollback strategy
- profile-backed release smoke 证明单用户 self-host 路径可以完成启动、检查、诊断、兼容确认与重启恢复
- gateway/plugin/skills、diagnostics、packaging/deployment、compatibility retirement 的发布回归保持通过
- `Phase 5` milestones 和 roadmap 都能回链到最终 `v0.1` closure artifact

## 明确不在本计划中实现

- Docker image、systemd/launchd/Windows Service、Kubernetes manifests
- Homebrew / APT / Winget / MSI 等包管理器分发
- 自动升级器、release channel、远程配置管理
- 企业级 operator cockpit、多租户、team/namespace 治理
- plugin marketplace、MCP、WASM、动态插件加载
- 超出当前代码支持范围的 schema migration / rollback framework

## 实际落地差异

- 待实现后回填。
