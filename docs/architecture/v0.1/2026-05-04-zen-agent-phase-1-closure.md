# Zen Agent Phase 1 Closure

**Purpose:** 正式收口 `Phase 1` 已成立的 workspace、binary ownership、control-plane 与 thin client 基本假设，作为进入 `Phase 2` 的稳定前置条件。

**Scope:** 本文档只总结 `P1-M1`、`P1-M2`、`P1-M3` 已经成立的事实，以及 `Phase 2` 进入前不应再重开的边界；不实现 `StartSession`、`SubmitPrompt`、transcript streaming、resume/interrupt 或任何 `Phase 2` 会话闭环能力。

## Frozen Binary Ownership

- `zen-agent-service` 是唯一运行时真相源
- `zen-agent-cli` 与 `zen-agent-tui` 只消费 control-plane
- `zen-agent-cli` 是最小非交互入口
- `zen-agent-tui` 是最小交互式状态面板入口

## Frozen Crate Dependency DAG

```text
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

- `zen-agent-service -> zen-agent-app, zen-agent-proto`
- `zen-agent-cli -> zen-agent-proto`
- `zen-agent-tui -> zen-agent-proto`
- `Phase 1` 已冻结 workspace 与 crate 边界，后续只允许在既有骨架上增量扩展
- `service`、`cli`、`tui` 的 ownership 已成立，不应在 `Phase 2` 重新混回单一 binary

## Frozen Control-Plane And Thin-Client Boundary

- `P1-M2` 已冻结 `zenagent.control.v1`
- `HealthControl.Check`、`RuntimeControl.GetVersion`、`SessionControl.GetSessionShell` 是当前最小 control-plane surface
- `P1-M3` 已证明 `zen-agent-cli` 与 `zen-agent-tui` 会通过 gRPC 消费后端状态，而不是持有本地运行时事实

## Phase 2 Entry Preconditions

- `Phase 2` 必须复用既有 `zenagent.control.v1` package
- `Phase 2` 必须在既有 service-owned runtime 假设上增量扩展
- `Phase 2` 不应重新把 session/runtime 事实塞回前端
- `Phase 2` 的新增能力应建立在 `P1-M1`、`P1-M2`、`P1-M3` 已冻结的边界之上

## Still Deferred Beyond Phase 1

- `StartSession`
- `SubmitPrompt`
- `ResumeSession`
- `InterruptSession`
- transcript / streaming output
- session store / runtime event store
- approval queue / task timeline / background job runtime

## P1-M4 Acceptance Evidence

- `P1-M1` workspace 与 crate 边界基线已成立
- `P1-M2` gRPC control-plane 与 service shell 基线已成立
- `P1-M3` thin client 基线已成立
- `cargo fmt --check`
- `cargo check --workspace`
- `cargo test -p zen-agent-service --test phase1_contract_smoke`
- `cargo test --workspace`

最终验证结论：

- `Phase 1` 收口文档、`Phase 2` 入口文档、roadmap、`Phase 1` 与 `Phase 2` 里程碑文档之间的回链已建立
- `zen-agent-service` 继续是唯一运行时真相源，`zen-agent-cli` 与 `zen-agent-tui` 继续只消费 control-plane
- crate dependency DAG、control-plane package 与 thin client ownership 已被单点文档化并被 smoke tests 固定
- `rg -n "StartSession\\(|SubmitPrompt\\(|ResumeSession\\(|InterruptSession\\(" bins crates` 未命中实际实现，说明 `P1-M4` 没有膨胀成 `Phase 2` 运行时代码
