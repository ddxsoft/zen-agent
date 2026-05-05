# Zen Agent Gateway Plugin Skills Ingress Baseline

## 目的

冻结 `P5-M1` 已成立的 gateway / plugin / skills 接入 contract，使后续 `P5-M2+` 可以在不重开运行时 ownership 的前提下继续做 diagnostics、packaging 和兼容收口。

## P5-M1 已成立范围

- `gateway.loopback` 形式的通用 gateway ingress contract
- gateway external thread 到 service session 的 SQLite binding
- 静态 extension catalog：gateway / plugin / skill 三类 descriptor
- plugin 通过公开 control-plane RPC 消费 service 的产品 contract
- skill 通过静态 context block 注入 prompt assembly 的产品 contract
- `ListExtensions` / `SubmitGatewayPrompt` gRPC 与 CLI baseline

## 执行合同

- gateway 只提交消息，不拥有 session/task/runtime state
- gateway thread binding 只映射到 service session，不引入租户/namespace
- plugin 只能通过公开 control-plane surface 消费 service
- skill 只能影响 prompt context，不绕过 tool/policy/budget/sandbox
- runtime event stream 可以观察 gateway ingress 与 skill attach 事实

## 明确延后项

- Slack/Telegram/Discord/IDE 实际 adapter
- 文件系统扫描的 skills/ plugins/ 目录
- marketplace / dynamic loading / MCP / WASM
- profile/config migration
- plugin install/update lifecycle
- 企业治理、多租户、命名空间
