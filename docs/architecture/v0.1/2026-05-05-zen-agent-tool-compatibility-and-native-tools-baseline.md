# Zen Agent Tool Compatibility And Native Tools Baseline

## 目的

冻结 `P4-M3` 已成立的 tool compatibility / native tool contract，使后续 `P4-M4+` 在明确边界上继续硬化 policy、budget 与 sandbox。

## P4-M3 已成立范围

- tool spec、registry 与 context-aware execution request 已成立
- `native.echo` 作为第一个原生高频工具路径成立
- legacy compatibility adapter 可以承接 `legacy.echo` / `echo` 兼容路径
- `SubmitPrompt` 可以通过 registry 驱动工具执行，而不是硬编码 `tool:echo`
- 未注册工具会把当前 task 明确落到 `FAILED`
- tool call persistence 与 runtime event surface 继续沿用 Phase 3 合同

## 工具执行合同

- 当前唯一正式 consumption path 是 `SubmitPrompt -> tool registry -> tool executor`
- tool execution context 必须携带 `workspace_id`、`session_id`、`task_id`
- native tool 优先于 legacy compatibility adapter
- compatibility adapter 必须在 output 中显式标记 `compatibility_adapter`
- `StaticToolRegistry::list_tools()` 只列出 canonical 工具名，`echo` 仅作为 legacy alias 解析

## 明确延后项

- policy / budget / sandbox contract
- destructive filesystem / shell / network tools
- tool approval policy 自动判定
- plugin marketplace / dynamic loading / MCP server
- full Hermes tool migration
- tool management gRPC / CLI / TUI surface
