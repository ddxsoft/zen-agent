# Zen Agent Compression And Recovery Hardening Baseline

## 目的

冻结 `P4-M2` 已成立的 compression / recovery contract，使后续 `P4-M3+` 在明确边界之上继续扩展，而不是回退到“每次全量 replay transcript”的脆弱路径。

## P4-M2 已成立范围

- `SubmitPrompt` 已具备 deterministic transcript compression policy
- session context projection 已可持久化到 SQLite，并在 reopen / resume 后复用
- `SubmitPrompt` 会优先读取 persisted projection，再只回放 `through_sequence_no` 之后的 tail runtime events
- projection 缺失时，service 可以从完整 `runtime_events` 懒重建 context，并回写最新 projection

## Compression 合同

- 当前 compression policy 使用固定 transcript item budget 与 per-item character budget
- compression 必须 deterministic，不依赖 provider、model metadata 或 LLM summarization
- compression block 只进入模型上下文，不替代 transcript / event surface

## Recovery 合同

- 当前唯一正式的 compression consumption path 是 `SubmitPrompt -> prompt_assembly -> chat_model`
- reopen / resume 后的恢复优先走 `get_latest_session_projection() + list_session_events_after(through_sequence_no)`
- `runtime_events` 继续是唯一事实源；projection 是持久化读优化层，而不是第二事实源
- `GetSessionTranscript` 与 `WatchSessionEvents(after_sequence_no)` 继续暴露完整后端事实

## 明确延后项

- LLM-generated summarization
- memory 自动提取、flush、ranking、回写
- prompt caching
- skills/context files 注入
- tool compatibility adapter / 高频工具迁移
- budget / policy / sandbox contract
- 新的 compression / recovery gRPC surface
