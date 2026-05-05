# P5-M3 Packaging And Single-User Deployment Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经完成的 `P5-M2` diagnostics 产品面之上，建立 `zen-agent` 的最小可分发、可安装、可运行的单用户本地/自托管部署姿态，使 `service / cli / tui` 不再依赖开发期硬编码默认值，而是围绕稳定的 profile layout、config precedence 和可执行 runbook 工作。

**Architecture:** `P5-M3` 采用“workspace-local profile layout + shared config resolution + service bootstrap/init + deployment smoke + executable runbook”这条最短闭环。实现重点不是做完整发布工程或系统安装器，而是冻结一套最小发布合同：三类二进制如何发现配置、状态文件如何落盘、用户如何初始化本地 profile、如何启动 service 并让 CLI/TUI 在无显式 endpoint 参数时接入同一个部署。整个里程碑继续保持 `service` 是运行时真相源，CLI/TUI 仍是 thin client。

**Tech Stack:** Rust workspace, tokio, tonic gRPC, serde, serde_json, clap, sqlx/sqlite, cargo test

---

## 当前代码基线

截至 `p5-m2` 已完成后的仓库状态，`p5-m3` 的真实前置条件已经成立：

- `zen-agent-service` 已经可以作为独立的 gRPC runtime owner 长驻运行，`bins/zen-agent-service/src/lib.rs` 与 `src/grpc.rs` 已冻结 control-plane 启动和 SQLite-backed runtime 组合方式。
- `P5-M2` 已经建立正式 diagnostics surface，说明：
  - service 可以被健康检查、版本检查和 runtime inspection
  - CLI/TUI 已经能够消费真实 control-plane，而不是只靠测试 helper
- 当前默认配置仍然是硬编码、分散、开发期姿态：
  - `bins/zen-agent-service/src/config.rs` 只有 `default_bind_address()` 和 `default_database_url()`
  - 数据库默认固定为 `sqlite://./.zen-agent/state.sqlite3`
  - `bins/zen-agent-cli/src/config.rs` 与 `bins/zen-agent-tui/src/config.rs` 只有 `DEFAULT_SERVICE_ENDPOINT`
  - endpoint 解析规则只有“显式参数或默认值”，没有 env、profile file 或共享配置合同
- 当前仓库还没有：
  - 共享的 local profile layout model
  - `service / cli / tui` 共用的配置优先级 contract
  - profile/bootstrap/init command
  - packaging/deployment smoke tests
  - 安装/自托管 runbook
  - 任何 `docs/operations/` 或 `docs/guides/` 类操作文档层

因此，`P5-M3` 的真实缺口不是“先做 Docker/K8s/systemd”，而是：

1. 没有正式的本地 profile/layout contract，`.zen-agent/` 只是一个隐式路径
2. 没有配置优先级 contract，binary 之间无法共享同一份部署上下文
3. 没有 bootstrap/init 入口，用户只能手工猜测目录和参数
4. 没有单用户 self-host 跑通路径的自动回归
5. 没有可执行的安装/运行文档来定义最小发布姿态

## P5-M3 约束摘要

- 不做 OS-specific installer、MSI、Homebrew、APT、Winget、Docker image、Kubernetes chart
- 不引入多租户、system service manager、operator cockpit 或集群部署语义
- 不做 secrets manager、remote config service、动态 config reload
- 不做 enterprise profile layout、team workspace、namespace/config inheritance
- 不引入复杂全局用户目录发现；第一版只冻结 workspace-local 或显式 `profile_dir` 的单用户姿态
- 不把 CLI/TUI 变成 runtime owner；init/bootstrap 只负责本地 profile/materialization，不拥有运行时
- packaging baseline 以“可预测的目录、配置和启动方式”成立，不要求 `P5-M3` 就产出完整跨平台安装器

## 推荐切片

推荐把 `P5-M3` 压成 5 个窄任务：

1. 用失败测试冻结 profile layout、config precedence、bootstrap 和 local deployment smoke contract
2. 在 shared/core 层建立 `.zen-agent` local profile layout 与 config file model
3. 把 `service / cli / tui` 配置解析收口到统一 precedence，并为 service 增加 `serve/init-profile` 产品入口
4. 增加 local self-host deployment smoke 与安装/运行 runbook
5. 升级 phase marker、冻结 packaging/deployment baseline 文档并回链 milestones/roadmap

额外执行约束：

- 所有默认路径和默认 endpoint 都必须从共享 contract 产出，不能继续在三个 binary 内部分别硬编码
- 配置优先级固定为：显式 CLI 参数 > 环境变量 > profile 文件 > 编译期默认值
- `P5-M3` 第一版配置文件优先使用 `serde_json`，不要为了格式偏好先引入新的解析栈
- deployment smoke 只验证“单用户本地 profile + 启动 + CLI/TUI 接入”这条路径，不扩大到包管理器

### Task 1: 冻结 P5-M3 packaging / deployment 失败测试

**Files:**
- Create: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_config_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_config_smoke.rs`
- Create: `bins/zen-agent-service/tests/deployment_smoke.rs`

**Step 1: 写 shared profile layout 失败测试**

Create `crates/zen-agent-core/tests/local_profile_smoke.rs`:

```rust
use anyhow::Result;
use std::path::PathBuf;

#[test]
fn workspace_local_profile_freezes_expected_layout_contract() {
    let root = PathBuf::from("workspace-root");
    let layout = zen_agent_core::LocalProfileLayout::workspace_local(&root);

    assert_eq!(layout.profile_dir, root.join(".zen-agent"));
    assert_eq!(layout.state_db_path, root.join(".zen-agent").join("state.sqlite3"));
    assert_eq!(layout.service_config_path, root.join(".zen-agent").join("service.json"));
    assert_eq!(layout.client_config_path, root.join(".zen-agent").join("client.json"));
}

#[test]
fn initialize_profile_materializes_directories_and_default_config_files() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    assert!(layout.profile_dir.exists());
    assert!(layout.service_config_path.exists());
    assert!(layout.client_config_path.exists());
    assert!(layout.state_db_path.parent().expect("state dir").exists());
    Ok(())
}
```

If `tempfile` is not already present, add it only to the relevant dev-dependencies.

**Step 2: 扩展 service config 失败测试**

In `bins/zen-agent-service/tests/service_config_smoke.rs`, add:

```rust
#[test]
fn resolved_service_config_prefers_explicit_then_env_then_profile_then_default() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    std::fs::write(
        &layout.service_config_path,
        r#"{"bind_address":"127.0.0.1:50111","database_url":"sqlite://./.zen-agent/custom.sqlite3"}"#,
    )?;

    let profile_only = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(profile_only.bind_address, "127.0.0.1:50111".parse()?);
    assert_eq!(profile_only.database_url, "sqlite://./.zen-agent/custom.sqlite3");

    std::env::set_var("ZEN_AGENT_BIND_ADDRESS", "127.0.0.1:50112");
    let env_override = zen_agent_service::config::resolve_service_config(
        None,
        None,
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(env_override.bind_address, "127.0.0.1:50112".parse()?);

    let explicit = zen_agent_service::config::resolve_service_config(
        Some("127.0.0.1:50113".parse()?),
        Some("sqlite:///tmp/explicit.sqlite3".to_owned()),
        Some(layout.profile_dir.clone()),
    )?;
    assert_eq!(explicit.bind_address, "127.0.0.1:50113".parse()?);
    assert_eq!(explicit.database_url, "sqlite:///tmp/explicit.sqlite3");
    Ok(())
}
```

The exact function signature can differ, but the precedence must be frozen by test.

**Step 3: 扩展 CLI / TUI config 失败测试**

In `bins/zen-agent-cli/tests/cli_config_smoke.rs`, add:

```rust
#[test]
fn cli_endpoint_falls_back_to_profile_file_before_default() -> anyhow::Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        &layout.client_config_path,
        r#"{"service_endpoint":"http://127.0.0.1:61111"}"#,
    )?;

    let endpoint = zen_agent_cli::config::service_endpoint_with_profile(None, Some(layout.profile_dir))?;
    assert_eq!(endpoint, "http://127.0.0.1:61111");
    Ok(())
}
```

Mirror the same assertion in `bins/zen-agent-tui/tests/tui_config_smoke.rs`.

**Step 4: 写 local deployment 失败测试**

Create `bins/zen-agent-service/tests/deployment_smoke.rs`:

```rust
use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[tokio::test]
async fn local_profile_bootstrap_allows_service_cli_and_tui_to_share_one_deployment() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    std::fs::write(
        &layout.service_config_path,
        format!(r#"{{"bind_address":"{addr}","database_url":"{}"}}"#, layout.database_url()),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;

    let (shutdown_tx, shutdown_rx) = oneshot::channel();
    let server = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown_and_database_url(
            listener,
            layout.database_url(),
            async move {
                let _ = shutdown_rx.await;
            },
        )
        .await
    });

    let cli = zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    let tui = zen_agent_tui::run_dashboard_once_with_profile_for_test(
        None,
        Some(layout.profile_dir.clone()),
        120,
        24,
    )
    .await?;

    assert!(cli.contains("zen-agent-service"));
    assert!(tui.contains("SERVING"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

This test is intentionally product-facing: no explicit endpoint argument should be required once the profile exists.

**Step 5: 运行失败测试**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke
cargo test -p zen-agent-service --test service_config_smoke
cargo test -p zen-agent-service --test deployment_smoke
```

Expected: FAIL because shared profile layout, config resolution and deployment helpers do not exist yet.

**Step 6: Commit**

```bash
git add crates/zen-agent-core/tests/local_profile_smoke.rs bins/zen-agent-service/tests/service_config_smoke.rs bins/zen-agent-cli/tests/cli_config_smoke.rs bins/zen-agent-tui/tests/tui_config_smoke.rs bins/zen-agent-service/tests/deployment_smoke.rs
git commit -m "test: freeze p5 m3 packaging and deployment contract"
```

### Task 2: 建立 shared local profile layout 与 config file model

**Files:**
- Create: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/src/lib.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Modify: `crates/zen-agent-core/Cargo.toml`

**Step 1: 定义 local profile layout**

Create `crates/zen-agent-core/src/local_profile.rs`:

```rust
use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalProfileLayout {
    pub profile_dir: PathBuf,
    pub state_db_path: PathBuf,
    pub service_config_path: PathBuf,
    pub client_config_path: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceProfileConfig {
    pub bind_address: String,
    pub database_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientProfileConfig {
    pub service_endpoint: String,
}
```

Add helpers:

```rust
impl LocalProfileLayout {
    pub fn workspace_local(root: impl AsRef<Path>) -> Self;
    pub fn database_url(&self) -> String;
}

pub fn initialize_workspace_local_profile(root: impl AsRef<Path>) -> Result<LocalProfileLayout>;
pub fn load_service_profile_config(path: &Path) -> Result<Option<ServiceProfileConfig>>;
pub fn load_client_profile_config(path: &Path) -> Result<Option<ClientProfileConfig>>;
```

The default materialization should create:

- `.zen-agent/`
- `.zen-agent/state.sqlite3` logical location
- `.zen-agent/service.json`
- `.zen-agent/client.json`

Do not add `logs/`, `plugins/`, `skills/`, `profiles/` subdirectories yet unless implementation needs them for a minimal smoke path.

**Step 2: 写默认配置文件内容**

Default service profile file:

```json
{
  "bind_address": "127.0.0.1:50051",
  "database_url": null
}
```

Default client profile file:

```json
{
  "service_endpoint": "http://127.0.0.1:50051"
}
```

If `database_url` is `null`, the service should derive it from `layout.database_url()`.

**Step 3: 导出 shared helpers**

In `crates/zen-agent-core/src/lib.rs`, export:

```rust
pub use local_profile::{
    initialize_workspace_local_profile, load_client_profile_config, load_service_profile_config,
    ClientProfileConfig, LocalProfileLayout, ServiceProfileConfig,
};
```

Add `serde` / `serde_json` / `anyhow` in `crates/zen-agent-core/Cargo.toml` if not already present.

**Step 4: 跑 core 测试**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/src/lib.rs crates/zen-agent-core/tests/local_profile_smoke.rs crates/zen-agent-core/Cargo.toml
git commit -m "feat: add shared local profile layout contract"
```

### Task 3: 收口 service / cli / tui 的配置优先级与 bootstrap 入口

**Files:**
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/src/lib.rs`
- Modify: `bins/zen-agent-service/src/main.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Modify: `bins/zen-agent-cli/src/config.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_config_smoke.rs`
- Modify: `bins/zen-agent-tui/src/config.rs`
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Modify: `bins/zen-agent-tui/tests/tui_config_smoke.rs`

**Step 1: 定义 resolved service config**

In `bins/zen-agent-service/src/config.rs`, replace the hardcoded-only helpers with:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedServiceConfig {
    pub bind_address: SocketAddr,
    pub database_url: String,
    pub profile_dir: PathBuf,
}

pub fn default_bind_address() -> SocketAddr;
pub fn default_database_url() -> String;
pub fn default_profile_dir() -> PathBuf;
pub fn resolve_service_config(
    explicit_bind_address: Option<SocketAddr>,
    explicit_database_url: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<ResolvedServiceConfig>;
```

Resolution order must be:

1. explicit CLI args
2. env vars:
   - `ZEN_AGENT_BIND_ADDRESS`
   - `ZEN_AGENT_DATABASE_URL`
   - `ZEN_AGENT_PROFILE_DIR`
3. profile file values from `.zen-agent/service.json`
4. defaults

**Step 2: 为 service 增加 `serve` / `init-profile` 子命令**

In `bins/zen-agent-service/src/main.rs`, switch to clap:

```rust
#[derive(Debug, Parser)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Serve {
        #[arg(long)]
        bind_address: Option<SocketAddr>,
        #[arg(long)]
        database_url: Option<String>,
        #[arg(long)]
        profile_dir: Option<PathBuf>,
    },
    InitProfile {
        #[arg(long)]
        root_dir: Option<PathBuf>,
    },
}
```

Behavior:

- `Serve` resolves config then calls a new `run_with_config(...)`
- `InitProfile` calls `initialize_workspace_local_profile(...)` and prints the created paths

Add `run_with_config(config: ResolvedServiceConfig)` in `bins/zen-agent-service/src/lib.rs` so tests and `main.rs` share the same startup path.

Do not add daemonization, background process management, pid files, or system service registration.

**Step 3: 收口 CLI/TUI endpoint resolution**

In `bins/zen-agent-cli/src/config.rs` and `bins/zen-agent-tui/src/config.rs`, add:

```rust
pub fn default_profile_dir() -> PathBuf;
pub fn service_endpoint_with_profile(
    explicit: Option<String>,
    explicit_profile_dir: Option<PathBuf>,
) -> Result<String>;
```

Resolution order:

1. explicit CLI `--endpoint`
2. env `ZEN_AGENT_ENDPOINT`
3. profile file `.zen-agent/client.json`
4. `DEFAULT_SERVICE_ENDPOINT`

Keep the old `service_endpoint(explicit)` wrapper if tests or callers still need it; make it delegate to the new helper with `None`.

**Step 4: 为 CLI / TUI 测试入口增加 profile-aware wrapper**

Add:

```rust
pub async fn run_status_command_with_profile(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
) -> Result<String>;
```

in CLI, and:

```rust
pub async fn run_dashboard_once_with_profile_for_test(
    endpoint: Option<String>,
    profile_dir: Option<PathBuf>,
    width: u16,
    height: u16,
) -> Result<String>;
```

in TUI.

These are transitional product/test helpers for `P5-M3`; they prove deployment contract without needing global `cwd` mutation.

**Step 5: 跑配置测试**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke
cargo test -p zen-agent-cli --test cli_config_smoke
cargo test -p zen-agent-tui --test tui_config_smoke
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/src/config.rs bins/zen-agent-service/src/lib.rs bins/zen-agent-service/src/main.rs bins/zen-agent-service/tests/service_config_smoke.rs bins/zen-agent-cli/src/config.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_config_smoke.rs bins/zen-agent-tui/src/config.rs bins/zen-agent-tui/src/lib.rs bins/zen-agent-tui/src/main.rs bins/zen-agent-tui/tests/tui_config_smoke.rs
git commit -m "feat: add shared config resolution and service profile bootstrap"
```

### Task 4: 建立 local self-host deployment smoke 与运行文档

**Files:**
- Modify: `bins/zen-agent-service/tests/deployment_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md`

**Step 1: 跑通 local self-host deployment smoke**

Finish `bins/zen-agent-service/tests/deployment_smoke.rs` so it proves:

1. shared profile can be initialized in a temp workspace root
2. service can start using the resolved config/profile contract
3. CLI status can connect using only profile config
4. TUI dashboard can connect using only profile config
5. runtime state persists inside the initialized profile database path

Add a second smoke test:

```rust
#[tokio::test]
async fn local_profile_database_persists_runtime_state_across_restart() -> Result<()> {
    // initialize profile
    // start service against profile db
    // create one session/task
    // stop service
    // restart service against same profile db
    // verify CLI/TUI/diagnostics still observe the persisted state
}
```

This proves the deployment path is not just bootable but restart-stable.

**Step 2: 补齐 outer smokes**

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add one product-facing assertion:

```rust
#[tokio::test]
async fn status_command_can_boot_from_profile_config_without_explicit_endpoint() -> Result<()> {
    // use initialized local profile and run_status_command_with_profile(None, Some(profile_dir))
}
```

In `bins/zen-agent-tui/tests/tui_smoke.rs`, mirror the same idea for dashboard rendering.

**Step 3: 写 packaging/deployment baseline 文档**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md`:

```markdown
# Zen Agent Packaging And Single-User Deployment Baseline

## 目的

冻结 `P5-M3` 已成立的最小发布合同，使后续 `P5-M4+` 可以继续做 compatibility retirement 和 v0.1 release closure，而不需要重新打开 binary roles、profile layout 与本地 self-host 启动方式的基本假设。

## P5-M3 已成立范围

- workspace-local `.zen-agent/` profile layout
- service / cli / tui 共享的配置优先级 contract
- `zen-agent-service` 的 `serve` / `init-profile` 产品入口
- 单用户本地 self-host deployment smoke
- 可执行的 quickstart / install runbook

## 执行合同

- `zen-agent-service` 仍是唯一 runtime owner
- CLI/TUI 只消费 control-plane，不直接读写 runtime state
- profile/config 只服务单用户本地部署，不引入团队/租户语义
- 配置优先级固定为：CLI > env > profile file > defaults

## 明确延后项

- OS-specific installer / package manager integration
- Docker / systemd / launchd / Windows Service
- 多节点部署与远程 config management
- 自动升级与 release channel
```

**Step 4: 写可执行 quickstart**

Create `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md` with a concrete path:

```markdown
# Zen Agent Local Self-Host Quickstart

## 1. Build binaries

```bash
cargo build --release
```

## 2. Initialize local profile

```bash
./target/release/zen-agent-service init-profile
```

Expected files:

- `.zen-agent/service.json`
- `.zen-agent/client.json`

## 3. Start service

```bash
./target/release/zen-agent-service serve
```

## 4. Verify from CLI

```bash
./target/release/zen-agent-cli status
```

## 5. Verify from TUI

```bash
./target/release/zen-agent-tui --view status
```
```

Keep commands workspace-local. Do not document system install, service managers, or remote deployment here.

**Step 5: 跑 deployment / outer tests**

Run:

```bash
cargo test -p zen-agent-service --test deployment_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/tests/deployment_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md
git commit -m "feat: add local self-host deployment baseline"
```

### Task 5: 冻结 p5-m3 phase marker、里程碑回链与回归

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/plans/v0.1/2026-05-05-p5-m3-packaging-and-single-user-deployment-baseline-implementation-plan.md`

**Step 1: 升级 phase marker 到 `p5-m3`**

Update `crates/zen-agent-app/src/service_shell.rs`:

```rust
phase: "p5-m3".to_owned()
```

`supported_rpcs` 不需要为 `P5-M3` 新增新的 control-plane 项；重点是 phase 进入打包/部署姿态基线。

**Step 2: 回链 milestones / roadmap**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`, under `P5-M3`, add:

- implementation plan link:
  - `docs/plans/v0.1/2026-05-05-p5-m3-packaging-and-single-user-deployment-baseline-implementation-plan.md`
- baseline link:
  - `docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md`
- runbook link:
  - `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`
- acceptance evidence:
  - local profile contract tests
  - config precedence smoke tests
  - local self-host deployment smoke tests
  - quickstart / install doc executable

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 5 key milestone documents, add:

- `2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md`

**Step 3: 跑全量回归**

Run:

```bash
cargo test -p zen-agent-core --test local_profile_smoke
cargo test -p zen-agent-service --test service_config_smoke
cargo test -p zen-agent-service --test deployment_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test --workspace
```

Expected: PASS with `p5-m3` phase marker and the new deployment baseline.

**Step 4: 回写计划实际差异**

If implementation differs, update this plan with:

- actual file names under `.zen-agent/`
- actual env var names
- actual command names / flags
- whether `service.json` stores `database_url` or derives it from layout
- any simplification made to avoid OS-specific installer work

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/plans/v0.1/2026-05-05-p5-m3-packaging-and-single-user-deployment-baseline-implementation-plan.md
git commit -m "docs: freeze p5 m3 packaging and deployment baseline"
```

## 完成定义

`P5-M3` 完成时，应同时满足：

- service phase marker 已进入 `p5-m3`
- `.zen-agent/` local profile layout 被正式冻结，不再只是隐式默认路径
- `service / cli / tui` 拥有统一的配置优先级 contract
- `zen-agent-service` 具备 profile 初始化与基于 resolved config 的正式启动入口
- CLI/TUI 可以在无显式 endpoint 参数时，通过同一份 local profile 连接 service
- 单用户本地 self-host 路径具备自动化 smoke coverage
- 至少一份 quickstart / install runbook 可以按步骤实际执行
- baseline 文档、里程碑回链和路线图回链齐备

## 明确不在本计划中实现

- Docker image、docker-compose、Kubernetes manifests
- systemd / launchd / Windows Service
- Homebrew / APT / MSI / Winget / Nix packaging
- 自动升级器和 release channel
- 全局用户配置迁移与 profile migration framework
- 多用户/多租户部署模型
- 兼容退休与 Python 旧路径迁移

## 实际落地差异

- `.zen-agent/` 下的实际文件名为 `service.json`、`client.json` 和 `state.sqlite3`
- service 使用 `ZEN_AGENT_BIND_ADDRESS`、`ZEN_AGENT_DATABASE_URL`、`ZEN_AGENT_PROFILE_DIR`
- CLI/TUI 使用 `ZEN_AGENT_ENDPOINT`
- 实际命令入口为 `zen-agent-service serve` 与 `zen-agent-service init-profile`
- `service.json` 默认写入 `"database_url": null`；运行时为空时从 profile layout 推导数据库路径
- deployment smoke 为避免 OS-specific installer 范围膨胀，只验证 workspace-local profile、resolved config、service 重启持久化以及 CLI/TUI 无显式 endpoint 接入
