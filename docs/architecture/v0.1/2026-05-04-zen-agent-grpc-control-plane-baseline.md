# Zen Agent P1-M2 gRPC Control-Plane Baseline

**目的：** 冻结 `P1-M2` 已成立的最小 gRPC control-plane 与 service shell 语义，作为后续 `P1-M3` 和 `Phase 2` 扩展的稳定基线。

**范围：** 本文档只描述 `P1-M2` 已落地的 proto surface、service startup contract、最小 RPC 语义与验收证据；不覆盖 session store、runtime event store、聊天 loop、streaming、resume、interrupt、task control 或 TUI/CLI client 行为。

## Proto Package 与生成 Surface

- proto package：`zenagent.control.v1`
- codegen crate：`zen-agent-proto`
- crate 导出：
  - `zen_agent_proto::control`
  - `zen_agent_proto::FILE_DESCRIPTOR_SET`
  - `zen_agent_proto::PROTO_BOUNDARY_PHASE = "p1-m2-baseline"`

`zen-agent-proto` 仍保持纯协议边界，不依赖任何内部业务 crate。当前 `.proto` 文件位于 `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`，并通过 `build.rs`、`tonic-build`、`prost` 与 vendored `protoc` 生成 Rust surface。

## 最小 RPC Surface

当前只冻结 3 组最小 control-plane RPC：

- `HealthControl.Check(HealthCheckRequest) -> HealthCheckReply`
- `RuntimeControl.GetVersion(GetVersionRequest) -> GetVersionReply`
- `SessionControl.GetSessionShell(GetSessionShellRequest) -> GetSessionShellReply`

它们分别承担的语义是：

- `Check`：证明 service 正在对外提供 gRPC 服务，并返回 `SERVING` 状态。
- `GetVersion`：暴露最小版本信息，包括 `service_name`、`crate_version`、`protocol_version` 和当前 `phase`。
- `GetSessionShell`：只证明“session shell 入口存在”，不证明 session store、session state 或运行时闭环已经成立。

## Service Shell 语义

`zen-agent-app` 当前通过 `ServiceShellAppService` 承接 service shell contract，并输出以下固定基线：

- `service_name = "zen-agent-service"`
- `status = "SERVING"`
- `protocol_version = "zenagent.control.v1"`
- `phase = "p1-m2"`
- `session_store_ready = false`
- `supported_rpcs = ["GetSessionShell"]`

这里的 `GetSessionShell` 是占位能力，不代表已有可恢复会话、事件投影、transcript、prompt 提交或中断控制。

## Startup Contract

- 默认 bind address：`127.0.0.1:50051`
- `zen-agent-service` 可独立启动，不依赖 `zen-agent-tui` 或 `zen-agent-cli`
- server 通过 tonic transport 暴露 `HealthControl`、`RuntimeControl` 与 `SessionControl`
- 当前启动 contract 只承诺最小 gRPC shell，可作为后续前端 client 的连接目标

## 明确后移的内容

以下能力不属于 `P1-M2`，并明确后移到 `P1-M3` 或 `Phase 2`：

- `StartSession`
- `SubmitPrompt`
- `WatchSessionEvents`
- session store / session persistence
- runtime event store
- transcript / streaming output
- resume / interrupt / approval / task control
- TUI / CLI 真正的 gRPC client 行为

## P1-M2 Acceptance Evidence

当前已冻结的验收证据：

- proto/codegen 已成立，`zen-agent-proto` 暴露真实 generated surface 与 descriptor set
- `zen-agent-app` 已提供最小 service shell contract
- `zen-agent-service` 已可独立启动并注册最小 tonic handlers
- 3 个最小 RPC 已分别通过 smoke test 验证

对应验证命令：

- `cargo test -p zen-agent-proto proto_exposes_control_plane_contract -- --exact`
- `cargo check -p zen-agent-proto`
- `cargo test -p zen-agent-app service_shell_reports_phase1_runtime -- --exact`
- `cargo test -p zen-agent-service default_bind_address_uses_localhost_grpc_port -- --exact`
- `cargo test -p zen-agent-service grpc_health_check_responds_serving -- --exact`
- `cargo test -p zen-agent-service grpc_version_reports_workspace_version -- --exact`
- `cargo test -p zen-agent-service grpc_session_shell_reports_placeholder_capability -- --exact`

最终收口验证：

- `cargo fmt --check`
- `cargo check --workspace`
- `cargo test -p zen-agent-proto proto_exposes_control_plane_contract -- --exact`
- `cargo test -p zen-agent-app service_shell_reports_phase1_runtime -- --exact`
- `cargo test -p zen-agent-service --test grpc_smoke`
- `cargo test --workspace`
- `rg -n "StartSession|SubmitPrompt|WatchSessionEvents|runtime event store|streaming transcript|task control|approval" bins crates`

最终验证结论：

- 格式、workspace 编译、定向 smoke 与全量测试均已通过
- `bins/` 与 `crates/` 中未发现 `P1-M3` 或 `Phase 2` 才应出现的 RPC / runtime / task control 语义泄漏
