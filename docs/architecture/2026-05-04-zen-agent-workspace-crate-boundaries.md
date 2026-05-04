# Zen Agent P1-M1 Workspace 与 Crate 边界冻结

**目的：** 冻结 `P1-M1` 的 workspace 目录树、crate 职责、依赖方向和禁止依赖方向，为后续 `P1-M2+` 扩展提供稳定骨架。

**范围：** 本文档只覆盖 `P1-M1`。它描述的是边界冻结结果，不包含 gRPC、会话运行时、工具编排或数据库语义。

## 当前冻结范围

`P1-M1` 只证明以下事实已经成立：

- Rust workspace 根骨架已建立
- `bins/` 与 `crates/` 的拆分方向已建立
- `domain/core/ports/adapters/app/proto` 的职责边界已可解释
- `service`、`tui`、`cli` 的 binary ownership 已先占位

以下内容明确留到 `P1-M2` 或更后阶段：

- `.proto` 定义与 tonic codegen
- gRPC control-plane handler
- session/runtime event 持久化
- 聊天 loop、memory、tool orchestration、scheduler

## Workspace 目录树

```text
zen-agent/
  Cargo.toml
  rust-toolchain.toml
  .cargo/
    config.toml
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
    plans/
```

## Crate 单句职责

- `zen-agent-domain`：承载最小纯领域对象，不依赖任何内部 crate。
- `zen-agent-core`：承载可复用的底座逻辑，只依赖 `domain`。
- `zen-agent-ports`：定义面向外部依赖的抽象接口，只依赖 `domain`。
- `zen-agent-adapters`：提供 `ports` 的基础设施实现，不反向依赖 `app` 或前端 binary。
- `zen-agent-app`：承载应用层装配逻辑，组合 `domain/core/ports`。
- `zen-agent-proto`：只保留 control-plane crate 边界占位，真正 proto/codegen 留到 `P1-M2`。
- `zen-agent-service`：后端 service binary 占位，后续承接运行时真相源。
- `zen-agent-tui`：前端 TUI binary 占位，后续作为 gRPC thin client。
- `zen-agent-cli`：前端 CLI binary 占位，后续作为非交互式 thin client。

## 允许的依赖方向

```text
zen-agent-domain   -> no internal crate deps
zen-agent-core     -> zen-agent-domain
zen-agent-ports    -> zen-agent-domain
zen-agent-adapters -> zen-agent-domain, zen-agent-ports
zen-agent-app      -> zen-agent-domain, zen-agent-core, zen-agent-ports
zen-agent-proto    -> no internal crate deps

zen-agent-service  -> zen-agent-app
zen-agent-tui      -> no internal crate deps in P1-M1
zen-agent-cli      -> no internal crate deps in P1-M1
```

## 明确禁止的依赖方向

- `zen-agent-domain` 依赖 `adapters`、`app` 或 `proto`
- `zen-agent-core` 依赖 `adapters` 或 `proto`
- `zen-agent-ports` 依赖 `adapters`
- `zen-agent-app` 直接依赖 `adapters`
- `zen-agent-tui` 或 `zen-agent-cli` 直接依赖 `domain` 并持有运行时事实
- `zen-agent-service`、`zen-agent-tui`、`zen-agent-cli` 混在同一个 crate

## 为什么 `zen-agent-proto` 在 P1-M1 只做占位

`P1-M1` 的目标是冻结 workspace 与 crate ownership，而不是提前引入 gRPC 细节。如果在此阶段就落 `.proto`、tonic、prost 和 handler 语义，会把 `P1-M2` 的问题域提前带入骨架阶段，破坏阶段边界。

因此，`zen-agent-proto` 现在只承担一个职责：在代码结构上显式保留 control-plane crate 边界，证明后续 `P1-M2` 有明确落点。

## 为什么 `tui` 和 `cli` 在 gRPC 落地前也必须保持 thin

`zen-agent` 的核心路线是让 `service` 成为唯一运行时真相源。因此，即使在 `P1-M1`，也不能因为 gRPC 还没落地，就把会话、任务或业务控制逻辑临时塞回 `tui` 或 `cli`。

在 `P1-M1` 中，它们只保留 binary ownership 占位：

- `zen-agent-tui` 证明交互式前端会是独立 binary
- `zen-agent-cli` 证明非交互命令入口会是独立 binary

真正的 client 行为、连接语义和最小 RPC 消费留给 `P1-M2/P1-M3`。

## P1-M1 acceptance evidence

当前 `P1-M1` 的收口证据应至少记录：

- `cargo check --workspace`
- `cargo test --workspace`
- crate 依赖 DAG 与禁止依赖方向
- 明确后移到 `P1-M2` 的 `.proto`、gRPC handler、runtime shell、session/event store

截至 `2026-05-04`，当前工作区已经具备以下已验证证据：

- `cargo check -p zen-agent-domain -p zen-agent-core -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-proto`
- `cargo check -p zen-agent-service -p zen-agent-tui -p zen-agent-cli`
- `cargo check --workspace`
- `cargo test --workspace`
