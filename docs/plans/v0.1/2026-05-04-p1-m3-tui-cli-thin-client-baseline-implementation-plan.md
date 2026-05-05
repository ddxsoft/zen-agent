# P1-M3 TUI / CLI Thin Client Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 让 `zen-agent-tui` 与 `zen-agent-cli` 从占位 binary 落地为真正消费现有 gRPC control-plane 的 thin client，并用最小连接/展示/断开语义满足 `P1-M3` 里程碑验收。

**Architecture:** 本计划只服务于 `P1-M3`，因此严格复用 `P1-M2` 已冻结的 `HealthControl.Check`、`RuntimeControl.GetVersion`、`SessionControl.GetSessionShell` 三个最小 RPC，不提前引入 `StartSession`、`SubmitPrompt`、`ResumeSession`、`InterruptSession`、`WatchSessionEvents` 或任何 `Phase 2` 会话运行时语义。`zen-agent-service` 继续作为唯一运行时真相源；`zen-agent-cli` 只提供一个最小 `status` 查询入口，`zen-agent-tui` 只提供一个最小只读状态面板，二者都不持有本地运行时状态。

**Tech Stack:** Rust workspace, Cargo, tonic, tokio, anyhow, clap, ratatui, crossterm, tracing

**Phase 编号约束：** 本计划采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中阶段编号。

## P1-M3 约束摘要

- 只证明 `tui` / `cli` 已成为真正 gRPC thin client，不证明聊天闭环或会话生命周期。
- 只消费 `P1-M2` 已存在的 `Check`、`GetVersion`、`GetSessionShell` 三个 RPC，不新增 proto surface。
- `zen-agent-service` 仍然必须独立运行，前端连接与退出都不能成为运行时 owner。
- `zen-agent-cli` 只落最小 `status` 查询命令，不提前实现 `chat`、`resume`、`sessions`、`logs` 等命令面。
- `zen-agent-tui` 只落最小状态面板，不提前实现 transcript、tool activity、approval queue、task list 或 event streaming。
- `P1-M3` 的验收证据必须聚焦在客户端连通性、最小状态展示、前端断开不影响 service 存活，以及文档边界一致性。

## 当前代码基线

截至 `P1-M2` 已实现：

- `zen-agent-service` 可独立启动并暴露 `HealthControl`、`RuntimeControl`、`SessionControl`
- `zen-agent-proto` 已生成 client/server surface
- `zen-agent-app` 已提供 `ServiceShellAppService`
- `zen-agent-tui` 与 `zen-agent-cli` 仍然只是 `println!` 占位 binary

因此，`P1-M3` 的真实缺口是：

- 缺少前端连接 endpoint contract
- 缺少 CLI 最小 gRPC client 行为
- 缺少 TUI 最小状态面板与 render contract
- 缺少“前端断开不影响 service 存活”的客户端侧 smoke tests
- 缺少 `P1-M3` thin client baseline 文档

## 推荐切片

推荐采用以下最小落地方式：

- `CLI`：实现 `zen-agent-cli status`
- `TUI`：实现一个支持 `--endpoint` 覆盖的只读 status dashboard，并在生产入口中使用真实 terminal backend 渲染
- `service`：不改 proto、不改 handler 语义，只作为既有 server 被消费

不推荐在 `P1-M3` 直接做以下路线：

- 新增 `StartSession` / `SubmitPrompt`
  原因：这会直接打开 `Phase 2` 的会话运行时问题域。
- 先做 event streaming / reconnect loop
  原因：这会引入 `WatchSessionEvents` 与 transcript 语义，超出当前里程碑。
- 把共同 client 抽成新 workspace crate
  原因：`P1-M3` 目标是证明 thin client 成立，不是重新打开 crate ownership 假设。

### Task 1: 冻结前端 endpoint contract 与最小配置面

**Files:**
- Modify: `Cargo.toml`
- Modify: `bins/zen-agent-cli/Cargo.toml`
- Create: `bins/zen-agent-cli/src/config.rs`
- Create: `bins/zen-agent-cli/src/lib.rs`
- Create: `bins/zen-agent-cli/tests/cli_config_smoke.rs`
- Modify: `bins/zen-agent-tui/Cargo.toml`
- Create: `bins/zen-agent-tui/src/config.rs`
- Create: `bins/zen-agent-tui/src/lib.rs`
- Create: `bins/zen-agent-tui/tests/tui_config_smoke.rs`

**Step 1: 先写失败的 endpoint smoke tests**

```rust
// bins/zen-agent-cli/tests/cli_config_smoke.rs
#[test]
fn cli_default_endpoint_targets_local_service_shell() {
    assert_eq!(
        zen_agent_cli::config::service_endpoint(None),
        "http://127.0.0.1:50051"
    );
}

#[test]
fn cli_endpoint_prefers_explicit_override() {
    assert_eq!(
        zen_agent_cli::config::service_endpoint(Some("http://127.0.0.1:61001".to_owned())),
        "http://127.0.0.1:61001"
    );
}
```

```rust
// bins/zen-agent-tui/tests/tui_config_smoke.rs
#[test]
fn tui_default_endpoint_targets_local_service_shell() {
    assert_eq!(
        zen_agent_tui::config::service_endpoint(None),
        "http://127.0.0.1:50051"
    );
}

#[test]
fn tui_endpoint_prefers_explicit_override() {
    assert_eq!(
        zen_agent_tui::config::service_endpoint(Some("http://127.0.0.1:62001".to_owned())),
        "http://127.0.0.1:62001"
    );
}
```

**Step 2: 运行测试确认当前前端 config surface 还不存在**

Run: `cargo test -p zen-agent-cli cli_default_endpoint_targets_local_service_shell -- --exact`
Expected: FAIL because `zen_agent_cli::config` does not exist yet.

Run: `cargo test -p zen-agent-tui tui_default_endpoint_targets_local_service_shell -- --exact`
Expected: FAIL because `zen_agent_tui::config` does not exist yet.

**Step 3: 建立最小 endpoint contract**

Workspace dependencies:

```toml
# Cargo.toml
[workspace.dependencies]
anyhow = "1"
clap = { version = "4", features = ["derive"] }
crossterm = "0.28"
ratatui = "0.29"
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
tokio-stream = { version = "0.1", features = ["net"] }
tonic = { version = "0.12", features = ["transport"] }
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["fmt", "env-filter"] }
```

```toml
# bins/zen-agent-cli/Cargo.toml
[package]
name = "zen-agent-cli"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
anyhow.workspace = true
clap.workspace = true
tokio.workspace = true
tonic.workspace = true
zen-agent-proto = { path = "../../crates/zen-agent-proto" }

[dev-dependencies]
zen-agent-service = { path = "../zen-agent-service" }
```

```toml
# bins/zen-agent-tui/Cargo.toml
[package]
name = "zen-agent-tui"
version.workspace = true
edition.workspace = true
license.workspace = true

[dependencies]
anyhow.workspace = true
clap.workspace = true
crossterm.workspace = true
ratatui.workspace = true
tokio.workspace = true
tonic.workspace = true
zen-agent-proto = { path = "../../crates/zen-agent-proto" }

[dev-dependencies]
zen-agent-service = { path = "../zen-agent-service" }
```

```rust
// bins/zen-agent-cli/src/config.rs
pub const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";

pub fn service_endpoint(explicit: Option<String>) -> String {
    explicit.unwrap_or_else(|| DEFAULT_SERVICE_ENDPOINT.to_owned())
}
```

```rust
// bins/zen-agent-tui/src/config.rs
pub const DEFAULT_SERVICE_ENDPOINT: &str = "http://127.0.0.1:50051";

pub fn service_endpoint(explicit: Option<String>) -> String {
    explicit.unwrap_or_else(|| DEFAULT_SERVICE_ENDPOINT.to_owned())
}
```

```rust
// bins/zen-agent-cli/src/lib.rs
pub mod config;
```

```rust
// bins/zen-agent-tui/src/lib.rs
pub mod config;
```

**Step 4: 重新运行 config smoke**

Run: `cargo test -p zen-agent-cli cli_endpoint_prefers_explicit_override -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_endpoint_prefers_explicit_override -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add Cargo.toml bins/zen-agent-cli bins/zen-agent-tui Cargo.lock
git commit -m "feat: add p1 m3 thin client endpoint contract"
```

### Task 2: 建立 CLI 最小 `status` control-plane client

**Files:**
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Create: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Create: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: 先写失败的 CLI smoke test**

```rust
// bins/zen-agent-cli/tests/cli_smoke.rs
use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[tokio::test]
async fn status_command_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let output = zen_agent_cli::run_status_command(endpoint.clone()).await?;

    assert!(output.contains("zen-agent-service"));
    assert!(output.contains("SERVING"));
    assert!(output.contains("zenagent.control.v1"));
    assert!(output.contains("GetSessionShell"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn cli_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient,
        HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_cli::run_status_command(endpoint.clone()).await?;

    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_test_server(
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown(listener, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}
```

**Step 2: 运行测试确认 CLI client 行为还不存在**

Run: `cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact`
Expected: FAIL because `run_status_command` does not exist yet.

**Step 3: 只实现最小 `status` 查询**

```rust
// bins/zen-agent-cli/src/client.rs
use anyhow::Result;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient,
    runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient,
    GetSessionShellRequest,
    GetVersionRequest,
    HealthCheckRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version.get_version(GetVersionRequest {}).await?.into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
    })
}
```

```rust
// bins/zen-agent-cli/src/lib.rs
pub mod client;
pub mod config;

use anyhow::Result;

pub async fn run_status_command(endpoint: String) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(format!(
        concat!(
            "service: {service}\n",
            "status: {status}\n",
            "phase: {phase}\n",
            "protocol: {protocol}\n",
            "crate_version: {crate_version}\n",
            "session_store_ready: {session_store_ready}\n",
            "supported_rpcs: {supported_rpcs}\n"
        ),
        service = snapshot.service_name,
        status = snapshot.status,
        phase = snapshot.phase,
        protocol = snapshot.protocol_version,
        crate_version = snapshot.crate_version,
        session_store_ready = snapshot.session_store_ready,
        supported_rpcs = snapshot.supported_rpcs.join(","),
    ))
}
```

```rust
// bins/zen-agent-cli/src/main.rs
use anyhow::Result;
use clap::{Parser, Subcommand};

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    Status,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_cli::config::service_endpoint(cli.endpoint);

    match cli.command {
        Command::Status => {
            print!("{}", zen_agent_cli::run_status_command(endpoint).await?);
        }
    }

    Ok(())
}
```

**Step 4: 运行 CLI smoke**

Run: `cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-cli cli_disconnect_does_not_stop_service -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-cli Cargo.lock
git commit -m "feat: add p1 m3 cli thin client status command"
```

### Task 3: 建立 TUI 最小只读 status dashboard

**Files:**
- Modify: `bins/zen-agent-tui/src/lib.rs`
- Create: `bins/zen-agent-tui/src/client.rs`
- Create: `bins/zen-agent-tui/src/ui.rs`
- Modify: `bins/zen-agent-tui/src/main.rs`
- Create: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 先写失败的 TUI smoke tests**

```rust
// bins/zen-agent-tui/tests/tui_smoke.rs
use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;

#[test]
fn status_screen_renders_control_plane_snapshot() {
    let snapshot = zen_agent_tui::client::ControlPlaneStatusSnapshot {
        service_name: "zen-agent-service".to_owned(),
        status: "SERVING".to_owned(),
        crate_version: "0.1.0".to_owned(),
        protocol_version: "zenagent.control.v1".to_owned(),
        phase: "p1-m2".to_owned(),
        session_store_ready: false,
        supported_rpcs: vec!["GetSessionShell".to_owned()],
    };

    let rendered = zen_agent_tui::ui::render_status_to_string(&snapshot, 72, 16);

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("GetSessionShell"));
}

#[tokio::test]
async fn tui_dashboard_reports_runtime_snapshot() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let rendered = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 72, 16).await?;

    assert!(rendered.contains("zen-agent-service"));
    assert!(rendered.contains("SERVING"));
    assert!(rendered.contains("zenagent.control.v1"));

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn tui_disconnect_does_not_stop_service() -> Result<()> {
    use zen_agent_proto::control::{
        health_control_client::HealthControlClient,
        HealthCheckRequest,
    };

    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;

    let _ = zen_agent_tui::run_dashboard_once_for_test(endpoint.clone(), 72, 16).await?;

    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");

    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

async fn spawn_test_server(
) -> Result<(
    String,
    oneshot::Sender<()>,
    tokio::task::JoinHandle<Result<()>>,
)> {
    let listener = TcpListener::bind("127.0.0.1:0").await?;
    let addr = listener.local_addr()?;
    let endpoint = format!("http://{}", addr);
    let (shutdown_tx, shutdown_rx) = oneshot::channel();

    let server_task = tokio::spawn(async move {
        zen_agent_service::run_with_listener_shutdown(listener, async move {
            let _ = shutdown_rx.await;
        })
        .await
    });

    Ok((endpoint, shutdown_tx, server_task))
}
```

**Step 2: 运行测试确认 TUI client / render contract 还不存在**

Run: `cargo test -p zen-agent-tui status_screen_renders_control_plane_snapshot -- --exact`
Expected: FAIL because `client` and `ui` modules do not exist yet.

Run: `cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact`
Expected: FAIL because `run_dashboard_once_for_test` does not exist yet.

**Step 3: 只实现最小状态面板**

```rust
// bins/zen-agent-tui/src/client.rs
use anyhow::Result;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient,
    runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient,
    GetSessionShellRequest,
    GetVersionRequest,
    HealthCheckRequest,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPlaneStatusSnapshot {
    pub service_name: String,
    pub status: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

pub async fn fetch_status_snapshot(endpoint: String) -> Result<ControlPlaneStatusSnapshot> {
    let mut health = HealthControlClient::connect(endpoint.clone()).await?;
    let mut version = RuntimeControlClient::connect(endpoint.clone()).await?;
    let mut session = SessionControlClient::connect(endpoint).await?;

    let health = health.check(HealthCheckRequest {}).await?.into_inner();
    let version = version.get_version(GetVersionRequest {}).await?.into_inner();
    let session = session
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();

    Ok(ControlPlaneStatusSnapshot {
        service_name: health.service_name,
        status: health.status,
        crate_version: version.crate_version,
        protocol_version: version.protocol_version,
        phase: version.phase,
        session_store_ready: session.session_store_ready,
        supported_rpcs: session.supported_rpcs,
    })
}
```

```rust
// bins/zen-agent-tui/src/ui.rs
use anyhow::Result;
use crossterm::{
    execute,
    terminal::{disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen},
};
use ratatui::{
    backend::CrosstermBackend,
    backend::TestBackend,
    layout::{Constraint, Layout},
    prelude::Frame,
    widgets::{Block, Borders, Paragraph},
    Terminal,
};
use std::io::{stdout, Stdout};

use crate::client::ControlPlaneStatusSnapshot;

pub fn draw_status_dashboard(frame: &mut Frame, snapshot: &ControlPlaneStatusSnapshot) {
    let areas = Layout::vertical([
        Constraint::Length(5),
        Constraint::Length(5),
        Constraint::Min(3),
    ])
    .split(frame.area());

    frame.render_widget(
        Paragraph::new(format!(
            "service: {}\nstatus: {}",
            snapshot.service_name, snapshot.status
        ))
        .block(Block::default().title("Connection").borders(Borders::ALL)),
        areas[0],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "phase: {}\nprotocol: {}\ncrate: {}",
            snapshot.phase, snapshot.protocol_version, snapshot.crate_version
        ))
        .block(Block::default().title("Version").borders(Borders::ALL)),
        areas[1],
    );

    frame.render_widget(
        Paragraph::new(format!(
            "session_store_ready: {}\nsupported_rpcs: {}",
            snapshot.session_store_ready,
            snapshot.supported_rpcs.join(",")
        ))
        .block(Block::default().title("Session Shell").borders(Borders::ALL)),
        areas[2],
    );
}

pub fn render_status_to_terminal(snapshot: &ControlPlaneStatusSnapshot) -> Result<()> {
    let mut stdout: Stdout = stdout();
    enable_raw_mode()?;
    execute!(stdout, EnterAlternateScreen)?;
    let backend = CrosstermBackend::new(stdout);
    let mut terminal = Terminal::new(backend)?;

    terminal.draw(|frame| draw_status_dashboard(frame, snapshot))?;

    disable_raw_mode()?;
    execute!(terminal.backend_mut(), LeaveAlternateScreen)?;
    Ok(())
}

pub fn render_status_to_string(
    snapshot: &ControlPlaneStatusSnapshot,
    width: u16,
    height: u16,
) -> String {
    let backend = TestBackend::new(width, height);
    let mut terminal = Terminal::new(backend).expect("test backend");

    terminal
        .draw(|frame| draw_status_dashboard(frame, snapshot))
        .expect("draw status panel");

    let buffer = terminal.backend().buffer().clone();
    buffer
        .content
        .iter()
        .map(|cell| cell.symbol())
        .collect::<Vec<_>>()
        .join("")
}
```

```rust
// bins/zen-agent-tui/src/lib.rs
pub mod client;
pub mod config;
pub mod ui;

use anyhow::Result;

pub async fn run_dashboard_once_for_test(
    endpoint: String,
    width: u16,
    height: u16,
) -> Result<String> {
    let snapshot = client::fetch_status_snapshot(endpoint).await?;
    Ok(ui::render_status_to_string(&snapshot, width, height))
}
```

```rust
// bins/zen-agent-tui/src/main.rs
use anyhow::Result;
use clap::Parser;

#[derive(Debug, Parser)]
struct Cli {
    #[arg(long)]
    endpoint: Option<String>,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let endpoint = zen_agent_tui::config::service_endpoint(cli.endpoint);
    let snapshot = zen_agent_tui::client::fetch_status_snapshot(endpoint).await?;
    zen_agent_tui::ui::render_status_to_terminal(&snapshot)?;
    Ok(())
}
```

**Step 4: 运行 TUI smoke**

Run: `cargo test -p zen-agent-tui status_screen_renders_control_plane_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_disconnect_does_not_stop_service -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-tui Cargo.lock
git commit -m "feat: add p1 m3 tui thin client status dashboard"
```

### Task 4: 冻结 P1-M3 thin client baseline 文档

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-thin-client-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 先找出文档缺口**

Run: `rg -n "thin client|status dashboard|zen-agent-cli status|P1-M3" docs/architecture`
Expected: Existing docs describe milestone intent, but no single file freezes the concrete `P1-M3` endpoint contract, CLI/TUI status semantics, or disconnect behavior.

**Step 2: 新建 thin client baseline 文档**

Document sections to include:

- `P1-M2` 现有 RPC surface 如何被 `P1-M3` 消费
- 默认 service endpoint contract
- `zen-agent-cli status` 的最小输出语义
- `zen-agent-tui` 只读 status dashboard 的最小展示语义
- 生产入口使用 `crossterm + ratatui` 渲染、测试入口使用 `TestBackend` 固定 render contract
- “前端断开不影响 service 存活”的 contract
- 明确后移到 `Phase 2` 的 chat/session/event streaming 内容
- `P1-M3 acceptance evidence`

**Step 3: 回链到 Phase 1 里程碑文档**

在 `P1-M3` 段落下补一组实现入口链接，例如：

```md
- 实施计划：`docs/plans/v0.1/2026-05-04-p1-m3-tui-cli-thin-client-baseline-implementation-plan.md`
- Thin client 基线：`docs/architecture/v0.1/2026-05-04-zen-agent-thin-client-baseline.md`
```

**Step 4: 运行文档链接检查**

Run: `rg -n "p1-m3-tui-cli-thin-client-baseline|zen-agent-thin-client-baseline" docs`
Expected: PASS with both new links discoverable.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-thin-client-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md
git commit -m "docs: freeze p1 m3 thin client baseline"
```

### Task 5: 做一次 P1-M3 验收对齐与最终 smoke

**Files:**
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-thin-client-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 按里程碑验收项逐条对照**

Checklist:

- `zen-agent-tui` 是否已能连接 service 并显示最小状态
- `zen-agent-cli` 是否已能调用最小 RPC 并输出状态
- TUI 的 `--endpoint` 覆盖是否已经被真实入口消费
- 前端是否仍然不持有本地运行时事实源
- 前端断开后 service 是否仍保持可用
- 是否仍然没有提前引入 `StartSession`、`SubmitPrompt`、`WatchSessionEvents`

**Step 2: 运行最终验证命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test -p zen-agent-cli cli_endpoint_prefers_explicit_override -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-cli cli_disconnect_does_not_stop_service -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_endpoint_prefers_explicit_override -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui status_screen_renders_control_plane_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-tui tui_disconnect_does_not_stop_service -- --exact`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

**Step 3: 记录验收结论**

在 thin client baseline 文档或里程碑文档补一段 `P1-M3 acceptance evidence`，列出：

- 通过的命令
- 默认 endpoint contract
- CLI/TUI 实际冻结的最小行为
- TUI 生产入口如何消费 `--endpoint`，以及生产/测试渲染路径如何分离
- “断开不影响 service 存活”的验证方式
- 明确后移到 `Phase 2` 的 chat/session/event stream 内容

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "StartSession|SubmitPrompt|ResumeSession|InterruptSession|WatchSessionEvents|transcript|approval queue|task timeline" bins/zen-agent-cli bins/zen-agent-tui`
Expected: No accidental `Phase 2+` scope leakage in frontend implementation code.

**Step 5: Commit**

```bash
git add bins/zen-agent-cli bins/zen-agent-tui docs/architecture Cargo.lock Cargo.toml
git commit -m "docs: close p1 m3 thin client baseline"
```

## 交付定义

完成本计划后，`P1-M3` 应具备以下可验收结果：

- `zen-agent-cli` 已形成最小 `status` thin client
- `zen-agent-tui` 已形成最小只读 status dashboard
- CLI/TUI 都已通过 gRPC 消费现有 control-plane，而不是本地持有运行时事实
- CLI/TUI 前端断开不影响 service 存活的语义已被 smoke tests 验证
- `Phase 2` 不需要重新打开前端 ownership、默认 endpoint contract 与最小 control-plane 消费方式的基本假设

## 非目标

- 不在本计划中新增任何 proto RPC
- 不在本计划中实现 `StartSession`、`SubmitPrompt`、`ResumeSession`、`InterruptSession`
- 不在本计划中实现 transcript、tool activity、approval queue、task list 或 event streaming
- 不在本计划中实现本地 fallback runtime
- 不在本计划中实现 session store、runtime event store、LLM loop 或任何 `Phase 2` 会话闭环

## 执行方式建议

- 同会话逐任务执行：按 `superpowers:executing-plans` 的要求逐条落地、逐条验证，并在任务之间做人工复核。
- 新会话批量执行：在独立工作会话中按 `superpowers:executing-plans` 批量推进，并保留阶段性检查点。
