# Zen Agent Personal Memory Substrate And Context Injection Baseline

## 目的

冻结 `P4-M1` 已成立的个人 memory substrate，使后续 `P4-M2+` 在明确边界之上继续扩展，而不是重写 `memory` 的基础 contract。

## P4-M1 已成立范围

- `USER`、`WORKSPACE`、`SESSION` 三层 memory scope 已成为正式 domain object
- memory 由后端持久化到 SQLite，`service` 继续是唯一 runtime truth source
- `SubmitPrompt` 会读取 persisted memory，并按 `USER -> WORKSPACE -> SESSION -> transcript -> new prompt` 的顺序注入模型上下文
- task 可以读取 memory；`SESSION` memory 可以记录 `source_task_id` 作为 provenance

## Scope 合同

- `USER` memory 是当前单用户本地运行时的 workspace-agnostic personal memory
- `WORKSPACE` memory 必须绑定 `workspace_id`，且不得绑定 `session_id`
- `SESSION` memory 必须同时绑定 `workspace_id` 与 `session_id`
- `P4-M1` 不新增独立 `TASK` memory scope

## 当前 consumption path

- 当前唯一正式的 memory consumption path 是 `SubmitPrompt -> prompt_assembly -> chat_model`
- `remember_*` 只作为后端内部写入能力成立，不构成新的 gRPC / CLI / TUI memory authoring surface

## 明确延后项

- 自动 memory 提取、summarization、回写
- compression / recovery hardening
- file-based long memory docs
- embeddings / vector retrieval / search / ranking
- principal / tenant aware identity model
- memory RPC / UI
