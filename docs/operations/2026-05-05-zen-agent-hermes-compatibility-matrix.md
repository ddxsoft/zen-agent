# Zen Agent Hermes Compatibility Matrix

## 目的

为 `P5-M4` 提供一份面向 operator/release 的兼容矩阵，明确 Hermes 旧入口在 `v0.1` 中的保留、替代和退休状态。

| Legacy Surface | Rust Replacement | v0.1 Status | Operator Action | Evidence |
|------|------|------|------|------|
| `tool:echo` | `tool:native.echo` / `tool:legacy.echo` | Retired | 更新 prompts/tests，不再依赖隐式 alias | `crates/zen-agent-adapters/src/tools/registry.rs` |
| `tool:legacy.echo` | explicit compatibility bridge | Retained compat | 仅在 native path 不适用时使用，且要求 approval | `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs` |
| workspace file read | `native.fs.read` | Supported baseline | Approval-free read-only workspace access; boundary checked | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| workspace file write | `native.fs.write` | Supported baseline | Approval required; workspace boundary checked | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| terminal command | `native.shell.run` | Supported baseline | Approval required; bounded non-interactive shell from workspace root | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| `cli.py` | `zen-agent-cli` | Replaced | 使用 profile-aware CLI commands | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `ui-tui/` | `zen-agent-tui` | Replaced | 使用 Rust TUI 连接 gRPC service | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `tui_gateway/` | `zen-agent-service` + gRPC | Replaced | 不再通过 Python bridge 路由 TUI 请求 | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `hermes_state.py` | `zen-agent-adapters/sqlite` runtime stores | Replaced | 把 SQLite runtime stores 视为真相源 | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `gateway/` | `gateway.loopback` + `SubmitGatewayPrompt` | Supported baseline | 外围 adapter 必须通过 control-plane ingress 提交 | `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md` |
| `plugins/` | extension catalog + plugin RPC consumption | Supported baseline | 仅消费已支持 RPC，保持 control-plane 边界 | `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md` |

## 迁移说明

- 首选工具路径：`tool:native.echo {"text":"..."}`
- 临时兼容桥：`tool:legacy.echo ...`
- 已退休入口：`tool:echo`
- 允许进入 `v0.1` 发布回归的兼容项仅限显式、可审计、已文档化的条目
