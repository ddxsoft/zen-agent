# P1-M2 gRPC Control-Plane 与 Service Shell 基线 Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 建立 `zen-agent` 的最小 gRPC control-plane、`zen-agent-proto` codegen 流程，以及可独立启动的 `zen-agent-service` service shell，使 `P1-M2` 的“proto 文件和 codegen 流程成立”“service 可独立启动并暴露最小 RPC”“health / version / session shell 等最小接口成立”三项验收基线可执行、可测试、可记录。

**Architecture:** 本计划只服务于 `P1-M2`，因此只实现最小 control-plane 骨架和 service shell，不提前引入 session store、runtime event store、聊天 loop、transcript、streaming、resume、interrupt、task control 或 TUI/CLI client 行为。`zen-agent-proto` 继续保持“无内部 crate 依赖”的边界；`zen-agent-service` 只依赖 `zen-agent-app` 与 `zen-agent-proto`，通过 tonic server 暴露 `HealthControl`、`RuntimeControl`、`SessionControl` 的最小占位 RPC，为 `Phase 2` 的单会话闭环保留稳定扩展面。

**Tech Stack:** Rust workspace, Cargo, tonic, prost, tonic-build, protoc-bin-vendored, tokio, tokio-stream, tracing, anyhow

**Phase 编号约束：** 本计划采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中阶段编号。

## P1-M2 约束摘要

- 只证明 gRPC control-plane 与 service shell 成立，不证明单会话 Agent 闭环。
- `zen-agent-proto` 必须落下真实 `.proto`、build script 和生成代码导出，但不能依赖内部业务 crate。
- `zen-agent-service` 必须能独立启动并暴露最小 RPC，但不提前承载 session persistence、runtime event store 或聊天 loop。
- `HealthControl`、`RuntimeControl`、`SessionControl` 只提供最小 shell 语义，不提前扩成完整 `Phase 2` 会话接口。
- `zen-agent-tui` 和 `zen-agent-cli` 在 `P1-M2` 仍保持不消费 control-plane；真正客户端行为留到 `P1-M3`。
- `P1-M2` 的验收证据必须聚焦在 proto/codegen、service startup、gRPC smoke tests 和边界文档一致性。

## 当前代码基线

截至 `P1-M1` 已实现：

- workspace、toolchain 和 crate 边界已冻结
- `zen-agent-proto` 仍是占位 crate，只暴露 `PROTO_BOUNDARY_PHASE`
- `zen-agent-service` 仍是日志占位 main，不暴露 gRPC server
- `zen-agent-app` 只有最小 bootstrap helper，没有 service shell 语义

因此，`P1-M2` 的真实缺口是：

- 缺少 `.proto` 定义
- 缺少 tonic/prost codegen 流程
- 缺少 service shell 级应用层 contract
- 缺少最小 gRPC server 与 smoke tests
- 缺少 `P1-M2` 的 control-plane 基线文档

### Task 1: 建立 proto crate 的 codegen 管线

**Files:**
- Modify: `Cargo.toml`
- Modify: `crates/zen-agent-proto/Cargo.toml`
- Create: `crates/zen-agent-proto/build.rs`
- Create: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/src/lib.rs`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`

**Step 1: 先写失败的 proto smoke test**

```rust
use zen_agent_proto::control::{
    health_control_server::HealthControl,
    runtime_control_server::RuntimeControl,
    session_control_server::SessionControl,
    GetSessionShellRequest,
    GetVersionRequest,
    HealthCheckRequest,
};

#[test]
fn proto_exposes_control_plane_contract() {
    let _ = std::any::type_name::<HealthCheckRequest>();
    let _ = std::any::type_name::<GetVersionRequest>();
    let _ = std::any::type_name::<GetSessionShellRequest>();
    let _ = std::any::type_name::<HealthControl>();
    let _ = std::any::type_name::<RuntimeControl>();
    let _ = std::any::type_name::<SessionControl>();
    assert!(!zen_agent_proto::FILE_DESCRIPTOR_SET.is_empty());
    assert_eq!(zen_agent_proto::PROTO_BOUNDARY_PHASE, "p1-m2-baseline");
}
```

**Step 2: 运行测试确认当前 codegen 缺口**

Run: `cargo test -p zen-agent-proto proto_exposes_control_plane_contract -- --exact`
Expected: FAIL because `control` module, descriptor set and `p1-m2-baseline` export do not exist yet.

**Step 3: 落下最小 proto 结构与 build script**

Workspace dependencies:

```toml
# Cargo.toml
[workspace.dependencies]
anyhow = "1"
prost = "0.13"
protoc-bin-vendored = "3"
serde = { version = "1", features = ["derive"] }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
tokio-stream = { version = "0.1", features = ["net"] }
tonic = { version = "0.12", features = ["transport"] }
tonic-build = "0.12"
tracing = "0.1"
tracing-subscriber = { version = "0.3", features = ["fmt", "env-filter"] }
```

```toml
# crates/zen-agent-proto/Cargo.toml
[package]
name = "zen-agent-proto"
version.workspace = true
edition.workspace = true
license.workspace = true
build = "build.rs"

[dependencies]
prost.workspace = true
tonic.workspace = true

[build-dependencies]
protoc-bin-vendored.workspace = true
tonic-build.workspace = true
```

```rust
// crates/zen-agent-proto/build.rs
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let protoc = protoc_bin_vendored::protoc_bin_path()?;
    std::env::set_var("PROTOC", protoc);

    let out_dir = std::path::PathBuf::from(std::env::var("OUT_DIR")?);
    let descriptor_path = out_dir.join("zen_agent_control_plane.bin");

    tonic_build::configure()
        .file_descriptor_set_path(descriptor_path)
        .compile_protos(&["proto/zen_agent/control_plane.proto"], &["proto"])?;

    println!("cargo:rerun-if-changed=proto/zen_agent/control_plane.proto");
    Ok(())
}
```

```proto
// crates/zen-agent-proto/proto/zen_agent/control_plane.proto
syntax = "proto3";

package zenagent.control.v1;

message HealthCheckRequest {}

message HealthCheckReply {
  string service_name = 1;
  string status = 2;
}

message GetVersionRequest {}

message GetVersionReply {
  string service_name = 1;
  string crate_version = 2;
  string protocol_version = 3;
  string phase = 4;
}

message GetSessionShellRequest {}

message GetSessionShellReply {
  string service_name = 1;
  string phase = 2;
  bool session_store_ready = 3;
  repeated string supported_rpcs = 4;
}

service HealthControl {
  rpc Check(HealthCheckRequest) returns (HealthCheckReply);
}

service RuntimeControl {
  rpc GetVersion(GetVersionRequest) returns (GetVersionReply);
}

service SessionControl {
  rpc GetSessionShell(GetSessionShellRequest) returns (GetSessionShellReply);
}
```

```rust
// crates/zen-agent-proto/src/lib.rs
pub const PROTO_BOUNDARY_PHASE: &str = "p1-m2-baseline";

pub mod control {
    tonic::include_proto!("zenagent.control.v1");
}

pub const FILE_DESCRIPTOR_SET: &[u8] =
    tonic::include_file_descriptor_set!("zen_agent_control_plane");
```

**Step 4: 重新运行 proto crate 检查**

Run: `cargo test -p zen-agent-proto proto_exposes_control_plane_contract -- --exact`
Expected: PASS

Run: `cargo check -p zen-agent-proto`
Expected: PASS

**Step 5: Commit**

```bash
git add Cargo.toml crates/zen-agent-proto Cargo.lock
git commit -m "feat: add p1 m2 proto codegen baseline"
```

### Task 2: 建立 app 层 service shell contract

**Files:**
- Create: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/service_shell_smoke.rs`

**Step 1: 先写失败的 app smoke test**

```rust
use zen_agent_app::ServiceShellAppService;

#[test]
fn service_shell_reports_phase1_runtime() {
    let service = ServiceShellAppService::default();

    let health = service.health();
    assert_eq!(health.service_name, "zen-agent-service");
    assert_eq!(health.status, "SERVING");

    let version = service.version();
    assert_eq!(version.phase, "p1-m2");
    assert_eq!(version.protocol_version, "zenagent.control.v1");

    let shell = service.session_shell();
    assert!(!shell.session_store_ready);
    assert_eq!(shell.supported_rpcs, vec!["GetSessionShell".to_owned()]);
}
```

**Step 2: 运行测试确认 app 层 contract 还不存在**

Run: `cargo test -p zen-agent-app service_shell_reports_phase1_runtime -- --exact`
Expected: FAIL because `ServiceShellAppService` and related shell types do not exist.

**Step 3: 用最小应用层结构承接 service shell**

```rust
// crates/zen-agent-app/src/service_shell.rs
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSnapshot {
    pub service_name: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VersionSnapshot {
    pub service_name: String,
    pub crate_version: String,
    pub protocol_version: String,
    pub phase: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionShellSnapshot {
    pub service_name: String,
    pub phase: String,
    pub session_store_ready: bool,
    pub supported_rpcs: Vec<String>,
}

#[derive(Debug, Default, Clone)]
pub struct ServiceShellAppService;

impl ServiceShellAppService {
    pub fn health(&self) -> HealthSnapshot {
        HealthSnapshot {
            service_name: "zen-agent-service".to_owned(),
            status: "SERVING".to_owned(),
        }
    }

    pub fn version(&self) -> VersionSnapshot {
        VersionSnapshot {
            service_name: "zen-agent-service".to_owned(),
            crate_version: env!("CARGO_PKG_VERSION").to_owned(),
            protocol_version: "zenagent.control.v1".to_owned(),
            phase: "p1-m2".to_owned(),
        }
    }

    pub fn session_shell(&self) -> SessionShellSnapshot {
        SessionShellSnapshot {
            service_name: "zen-agent-service".to_owned(),
            phase: "p1-m2".to_owned(),
            session_store_ready: false,
            supported_rpcs: vec!["GetSessionShell".to_owned()],
        }
    }
}
```

```rust
// crates/zen-agent-app/src/lib.rs
mod service_shell;

pub use service_shell::{
    HealthSnapshot, ServiceShellAppService, SessionShellSnapshot, VersionSnapshot,
};
```

**Step 4: 重新运行 app shell 测试**

Run: `cargo test -p zen-agent-app service_shell_reports_phase1_runtime -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add crates/zen-agent-app
git commit -m "feat: add p1 m2 service shell app contract"
```

### Task 3: 建立 service 侧 gRPC server bootstrap

**Files:**
- Modify: `bins/zen-agent-service/Cargo.toml`
- Create: `bins/zen-agent-service/src/lib.rs`
- Create: `bins/zen-agent-service/src/config.rs`
- Create: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/src/main.rs`
- Create: `bins/zen-agent-service/tests/service_config_smoke.rs`

**Step 1: 先写失败的 service config smoke test**

```rust
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

#[test]
fn default_bind_address_uses_localhost_grpc_port() {
    assert_eq!(
        zen_agent_service::config::default_bind_address(),
        SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051),
    );
}
```

**Step 2: 运行测试确认 service bootstrap surface 还不存在**

Run: `cargo test -p zen-agent-service default_bind_address_uses_localhost_grpc_port -- --exact`
Expected: FAIL because `zen_agent_service::config` and library surface do not exist.

**Step 3: 为 service binary 补最小可测试 bootstrap**

```toml
# bins/zen-agent-service/Cargo.toml
[dependencies]
anyhow.workspace = true
tokio.workspace = true
tokio-stream.workspace = true
tonic.workspace = true
tracing.workspace = true
tracing-subscriber.workspace = true
zen-agent-app = { path = "../../crates/zen-agent-app" }
zen-agent-proto = { path = "../../crates/zen-agent-proto" }
```

```rust
// bins/zen-agent-service/src/config.rs
use std::net::{IpAddr, Ipv4Addr, SocketAddr};

pub fn default_bind_address() -> SocketAddr {
    SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 50_051)
}
```

```rust
// bins/zen-agent-service/src/lib.rs
pub mod config;
pub mod grpc;

use anyhow::Result;
use std::future::pending;
use std::future::Future;
use std::net::SocketAddr;
use tokio::net::TcpListener;

pub async fn run(addr: SocketAddr) -> Result<()> {
    let listener = TcpListener::bind(addr).await?;
    let local_addr = listener.local_addr()?;
    tracing::info!(%local_addr, "serving zen-agent control-plane");
    grpc::serve_with_listener_shutdown(listener, pending()).await
}

pub async fn run_with_listener_shutdown<F>(
    listener: TcpListener,
    shutdown: F,
) -> Result<()>
where
    F: Future<Output = ()> + Send + 'static,
{
    grpc::serve_with_listener_shutdown(listener, shutdown).await
}
```

```rust
// bins/zen-agent-service/src/main.rs
use anyhow::Result;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt().with_env_filter("info").init();
    zen_agent_service::run(zen_agent_service::config::default_bind_address()).await
}
```

**Step 4: 重新运行 config smoke**

Run: `cargo test -p zen-agent-service default_bind_address_uses_localhost_grpc_port -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-service Cargo.lock
git commit -m "feat: add p1 m2 service bootstrap shell"
```

### Task 4: 实现最小 gRPC handlers 与集成 smoke tests

**Files:**
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Create: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 先写失败的 gRPC 集成测试**

```rust
use anyhow::Result;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use zen_agent_proto::control::{
    health_control_client::HealthControlClient,
    runtime_control_client::RuntimeControlClient,
    session_control_client::SessionControlClient,
    GetSessionShellRequest,
    GetVersionRequest,
    HealthCheckRequest,
};

#[tokio::test]
async fn grpc_health_check_responds_serving() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = HealthControlClient::connect(endpoint.clone()).await?;
    let reply = client.check(HealthCheckRequest {}).await?.into_inner();
    assert_eq!(reply.status, "SERVING");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_version_reports_workspace_version() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = RuntimeControlClient::connect(endpoint.clone()).await?;
    let reply = client.get_version(GetVersionRequest {}).await?.into_inner();
    assert_eq!(reply.phase, "p1-m2");
    assert_eq!(reply.protocol_version, "zenagent.control.v1");
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}

#[tokio::test]
async fn grpc_session_shell_reports_placeholder_capability() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut client = SessionControlClient::connect(endpoint.clone()).await?;
    let reply = client
        .get_session_shell(GetSessionShellRequest {})
        .await?
        .into_inner();
    assert!(!reply.session_store_ready);
    assert_eq!(reply.supported_rpcs, vec!["GetSessionShell".to_owned()]);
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

**Step 2: 运行单条测试确认 handler 还不存在**

Run: `cargo test -p zen-agent-service grpc_health_check_responds_serving -- --exact`
Expected: FAIL because no tonic handlers are registered yet.

**Step 3: 只实现最小 control-plane handlers**

```rust
// bins/zen-agent-service/src/grpc.rs
use anyhow::Result;
use tokio::net::TcpListener;
use tokio_stream::wrappers::TcpListenerStream;
use tonic::transport::Server;
use zen_agent_app::ServiceShellAppService;
use zen_agent_proto::control::{
    health_control_server::{HealthControl, HealthControlServer},
    runtime_control_server::{RuntimeControl, RuntimeControlServer},
    session_control_server::{SessionControl, SessionControlServer},
    GetSessionShellReply,
    GetSessionShellRequest,
    GetVersionReply,
    GetVersionRequest,
    HealthCheckReply,
    HealthCheckRequest,
};

#[derive(Debug, Clone, Default)]
pub struct ControlPlaneGrpc {
    shell: ServiceShellAppService,
}

#[tonic::async_trait]
impl HealthControl for ControlPlaneGrpc {
    async fn check(
        &self,
        _request: tonic::Request<HealthCheckRequest>,
    ) -> Result<tonic::Response<HealthCheckReply>, tonic::Status> {
        let health = self.shell.health();
        Ok(tonic::Response::new(HealthCheckReply {
            service_name: health.service_name,
            status: health.status,
        }))
    }
}

#[tonic::async_trait]
impl RuntimeControl for ControlPlaneGrpc {
    async fn get_version(
        &self,
        _request: tonic::Request<GetVersionRequest>,
    ) -> Result<tonic::Response<GetVersionReply>, tonic::Status> {
        let version = self.shell.version();
        Ok(tonic::Response::new(GetVersionReply {
            service_name: version.service_name,
            crate_version: version.crate_version,
            protocol_version: version.protocol_version,
            phase: version.phase,
        }))
    }
}

#[tonic::async_trait]
impl SessionControl for ControlPlaneGrpc {
    async fn get_session_shell(
        &self,
        _request: tonic::Request<GetSessionShellRequest>,
    ) -> Result<tonic::Response<GetSessionShellReply>, tonic::Status> {
        let shell = self.shell.session_shell();
        Ok(tonic::Response::new(GetSessionShellReply {
            service_name: shell.service_name,
            phase: shell.phase,
            session_store_ready: shell.session_store_ready,
            supported_rpcs: shell.supported_rpcs,
        }))
    }
}

pub async fn serve_with_listener_shutdown<F>(
    listener: TcpListener,
    shutdown: F,
) -> Result<()>
where
    F: std::future::Future<Output = ()> + Send + 'static,
{
    let grpc = ControlPlaneGrpc::default();

    Server::builder()
        .add_service(HealthControlServer::new(grpc.clone()))
        .add_service(RuntimeControlServer::new(grpc.clone()))
        .add_service(SessionControlServer::new(grpc))
        .serve_with_incoming_shutdown(TcpListenerStream::new(listener), shutdown)
        .await?;

    Ok(())
}
```

**Step 4: 运行 gRPC smoke**

Run: `cargo test -p zen-agent-service grpc_health_check_responds_serving -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_version_reports_workspace_version -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service grpc_session_shell_reports_placeholder_capability -- --exact`
Expected: PASS

**Step 5: Commit**

```bash
git add bins/zen-agent-service Cargo.lock
git commit -m "feat: add p1 m2 grpc control-plane shell"
```

### Task 5: 冻结 P1-M2 control-plane 基线文档

**Files:**
- Create: `docs/architecture/v0.1/2026-05-04-zen-agent-grpc-control-plane-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 先找出文档缺口**

Run: `rg -n "grpc control-plane|service shell|GetSessionShell|HealthControl|RuntimeControl" docs/architecture`
Expected: Existing docs describe goals and principles, but no single file freezes the concrete `P1-M2` proto package, RPC list and service shell semantics.

**Step 2: 新建 control-plane 基线文档**

Document sections to include:

- proto package 与生成 crate surface
- `HealthControl` / `RuntimeControl` / `SessionControl` 的最小 RPC 列表
- `GetSessionShell` 只是 shell，不代表 session store 已成立
- 默认 bind address 与 service startup 语义
- 明确后移到 `P1-M3` 与 `Phase 2` 的内容
- `P1-M2 acceptance evidence`

**Step 3: 回链到 Phase 1 里程碑文档**

在 `P1-M2` 段落下补一条实现入口链接，例如：

```md
- 实施计划：`docs/plans/v0.1/2026-05-04-p1-m2-grpc-control-plane-service-shell-implementation-plan.md`
- 控制面基线：`docs/architecture/v0.1/2026-05-04-zen-agent-grpc-control-plane-baseline.md`
```

**Step 4: 运行文档链接检查**

Run: `rg -n "grpc-control-plane-baseline|p1-m2-grpc-control-plane-service-shell-implementation-plan" docs`
Expected: PASS with both new links discoverable.

**Step 5: Commit**

```bash
git add docs/architecture/v0.1/2026-05-04-zen-agent-grpc-control-plane-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md
git commit -m "docs: freeze p1 m2 grpc control-plane baseline"
```

### Task 6: 做一次 P1-M2 验收对齐与最终 smoke

**Files:**
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-grpc-control-plane-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-development-milestones.md`

**Step 1: 按里程碑验收项逐条对照**

Checklist:

- `.proto` 与 codegen 是否真实成立
- `zen-agent-service` 是否可独立启动并持有最小 gRPC shell
- `HealthControl`、`RuntimeControl`、`SessionControl` 是否都可被调用
- `service` 是否仍然不依赖 TUI/CLI 才能运行
- 是否仍然没有提前引入 session store、runtime event store、聊天 loop、task control

**Step 2: 运行最终验证命令**

Run: `cargo fmt --check`
Expected: PASS

Run: `cargo check --workspace`
Expected: PASS

Run: `cargo test -p zen-agent-proto proto_exposes_control_plane_contract -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-app service_shell_reports_phase1_runtime -- --exact`
Expected: PASS

Run: `cargo test -p zen-agent-service --test grpc_smoke`
Expected: PASS

Run: `cargo test --workspace`
Expected: PASS

**Step 3: 记录验收结论**

在 control-plane 基线文档或里程碑文档补一段 `P1-M2 acceptance evidence`，列出：

- 通过的命令
- 实际冻结的 RPC surface
- 默认 bind / startup contract
- 明确后移到 `P1-M3` 与 `Phase 2` 的 session、stream、resume、interrupt 内容

**Step 4: 检查没有越阶段膨胀**

Run: `rg -n "StartSession|SubmitPrompt|WatchSessionEvents|runtime event store|streaming transcript|task control|approval" bins crates`
Expected: No accidental `P1-M3+` or `Phase 2+` scope leakage in implementation code.

**Step 5: Commit**

```bash
git add bins crates docs/architecture Cargo.lock Cargo.toml
git commit -m "docs: close p1 m2 grpc control-plane baseline"
```

## 交付定义

完成本计划后，`P1-M2` 应具备以下可验收结果：

- `zen-agent-proto` 已具备真实 `.proto` 与 tonic/prost codegen 流程
- `zen-agent-service` 可独立启动并暴露最小 gRPC shell
- `HealthControl`、`RuntimeControl`、`SessionControl` 已形成稳定最小 surface
- service 侧最小 shell 语义已经文档化并可被 smoke tests 验证
- `P1-M3` 和 `Phase 2` 不需要重新打开 proto package、service ownership 与启动方式的基本假设

## 非目标

- 不在本计划中实现 session store、runtime event store 或 SQLite schema
- 不在本计划中实现 `StartSession`、`SubmitPrompt`、transcript、streaming、resume、interrupt
- 不在本计划中实现 TUI/CLI 真正 gRPC client 行为
- 不在本计划中实现 task control、approval、background job、scheduler
- 不在本计划中实现多 provider LLM adapter 或任何聊天 loop

## 执行方式建议

- 同会话逐任务执行：按 `superpowers:executing-plans` 的要求逐条落地、逐条验证，并在任务之间做人工复核。
- 新会话批量执行：在独立工作会话中按 `superpowers:executing-plans` 批量推进，并保留阶段性检查点。
