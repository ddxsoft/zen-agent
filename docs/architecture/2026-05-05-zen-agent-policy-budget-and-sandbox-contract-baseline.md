# Zen Agent Policy Budget And Sandbox Contract Baseline

## 目的

冻结 `P4-M4` 已成立的 personal policy、budget 与 sandbox contract，使后续 `P4-M5` 可以在稳定的长期使用约束上做 Phase 4 收口。

## P4-M4 已成立范围

- tool execution 前置 policy evaluation
- native 高频工具 allowlist
- legacy compatibility tool approval policy
- unknown tool deny policy
- session-scoped deterministic tool-unit budget
- SQLite budget charge ledger
- `NO_EXTERNAL_ACCESS` sandbox profile
- approval 通过后恢复并执行原始 tool request

## 执行合同

- policy decision 必须发生在 `ToolCallRecord` 创建之前
- denied tool 不创建 `ToolCallRecord`
- require-approval tool 在审批通过前不执行 executor
- budget charge 只在 tool execution 成功后记录
- executor context 必须携带 sandbox profile
- `P4-M4` 不开放真实 shell/filesystem/network 工具

## 明确延后项

- policy config files / UI
- budget management RPC / CLI / TUI
- real filesystem / shell / network tools
- plugin marketplace / MCP / WASM / dynamic loading
- enterprise RBAC / tenant / organization policy
- distributed budget windows and billing semantics
