# Zen Agent P1-M3 Thin Client Baseline

**目的：** 冻结 `P1-M3` 已成立的最小 thin client 语义，证明 `zen-agent-cli` 与 `zen-agent-tui` 已真实消费既有 gRPC control-plane，而不是重新持有本地运行时事实源。

**范围：** 本文档只描述 `P1-M3` 已落地的 endpoint contract、CLI/TUI 最小行为、生产与测试渲染路径、断开语义与验收证据；不覆盖 session lifecycle、chat loop、streaming transcript、resume / interrupt、approval queue、task timeline 或任何 `Phase 2` 会话运行时能力。

## P1-M2 Surface 如何被 P1-M3 消费

`P1-M3` 不新增 proto surface，只消费 `P1-M2` 已冻结的 3 个 RPC：

- `HealthControl.Check`
- `RuntimeControl.GetVersion`
- `SessionControl.GetSessionShell`

当前 thin client 的状态快照由这 3 个 RPC 组合而成：

- `Check` 提供 `service_name` 与 `SERVING` 健康状态
- `GetVersion` 提供 `crate_version`、`protocol_version` 与当前后端 phase 字段
- `GetSessionShell` 提供 `session_store_ready` 与 `supported_rpcs`

这里的 phase 字段仍由后端 `P1-M2` service shell 返回 `p1-m2`。`P1-M3` 的职责不是改写后端基线，而是证明 CLI/TUI 已成为该基线的真实消费者。

## 默认 Endpoint Contract

- 默认 service endpoint：`http://127.0.0.1:50051`
- `zen-agent-cli` 支持 `--endpoint <url>` 覆盖默认目标
- `zen-agent-tui` 支持 `--endpoint <url>` 覆盖默认目标
- endpoint 解析只负责选择连接目标，不在前端持有任何 fallback runtime 或本地 service 所有权

## CLI 最小语义

`zen-agent-cli` 当前只冻结一个最小入口：

- `zen-agent-cli status`

该命令通过 gRPC 拉取 control-plane 快照，并输出以下最小状态语义：

- `service`
- `status`
- `phase`
- `protocol`
- `crate_version`
- `session_store_ready`
- `supported_rpcs`

CLI 不实现 `chat`、`resume`、`sessions`、`logs` 或任何本地运行时逻辑。

## TUI 最小语义

`zen-agent-tui` 当前只冻结一个最小只读 status dashboard，分为 3 个展示区块：

- `Connection`：显示 `service` 与 `status`
- `Version`：显示 `phase`、`protocol` 与 `crate`
- `Session Shell`：显示 `session_store_ready` 与 `supported_rpcs`

TUI 只负责展示远端 control-plane 快照，不实现 transcript、tool activity、approval queue、task list、event streaming 或 reconnect loop。

## 生产 / 测试渲染路径

- 生产入口：`zen-agent-tui` 使用 `crossterm + ratatui` 在真实 terminal backend 上渲染 dashboard
- 测试入口：`render_status_to_string` 使用 `ratatui::TestBackend` 固定 render contract，避免把终端副作用带入测试
- 共享布局逻辑：`draw_status_dashboard`

这保证了 `P1-M3` 同时冻结“真实 TUI 入口存在”和“最小 UI contract 可测试”两件事。

## 断开不影响 Service 存活

`P1-M3` 明确要求前端连接不是运行时 owner：

- CLI 在执行一次 `status` 后退出，不应影响 `zen-agent-service` 存活
- TUI 在完成一次 dashboard 拉取/渲染后退出，不应影响 `zen-agent-service` 存活

对应 smoke tests 都采用相同验证方式：

1. 启动独立 test server
2. 执行前端最小查询
3. 前端返回后重新发起 `HealthControl.Check`
4. 验证返回仍为 `SERVING`

## 明确后移到 Phase 2 的内容

以下内容不属于 `P1-M3`，并继续后移：

- `StartSession`
- `SubmitPrompt`
- `ResumeSession`
- `InterruptSession`
- `WatchSessionEvents`
- transcript / streaming output
- approval queue / task timeline
- session store / runtime event store
- 本地 fallback runtime

## P1-M3 Acceptance Evidence

当前 `P1-M3` 已冻结的验收证据：

- CLI/TUI 默认 endpoint contract 已通过定向 smoke tests 验证
- `zen-agent-cli status` 已通过 gRPC 拉取最小 control-plane snapshot
- `zen-agent-tui` 已通过真实 terminal backend 提供生产渲染入口，并通过 `TestBackend` 固定最小 dashboard render contract
- CLI/TUI 断开不影响 service 存活的语义已通过 smoke tests 验证

对应验证命令：

- `cargo test -p zen-agent-cli cli_endpoint_prefers_explicit_override -- --exact`
- `cargo test -p zen-agent-cli status_command_reports_runtime_snapshot -- --exact`
- `cargo test -p zen-agent-cli cli_disconnect_does_not_stop_service -- --exact`
- `cargo test -p zen-agent-tui tui_endpoint_prefers_explicit_override -- --exact`
- `cargo test -p zen-agent-tui status_screen_renders_control_plane_snapshot -- --exact`
- `cargo test -p zen-agent-tui tui_dashboard_reports_runtime_snapshot -- --exact`
- `cargo test -p zen-agent-tui tui_disconnect_does_not_stop_service -- --exact`

最终收口验证：

- `cargo fmt --check`
- `cargo check --workspace`
- `cargo test --workspace`
- `rg -n "StartSession|SubmitPrompt|ResumeSession|InterruptSession|WatchSessionEvents|transcript|approval queue|task timeline" bins/zen-agent-cli bins/zen-agent-tui`

最终验证结论：

- 格式检查、workspace 编译、定向 smoke tests 与全量 `cargo test --workspace` 均已通过
- `zen-agent-tui` 与 `zen-agent-cli` 都通过既有 gRPC control-plane 拉取状态，而不是持有本地运行时事实
- `--endpoint` 覆盖已同时接入 CLI 与 TUI 真实入口
- `bins/zen-agent-cli` 与 `bins/zen-agent-tui` 中未发现 `Phase 2+` 才应出现的 RPC / transcript / approval / task timeline 语义泄漏
