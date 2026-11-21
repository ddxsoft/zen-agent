# M3-T1 证据：同质缓存算法复用与实际堆容量上界证明

- 日期：2026-11-21
- 基线提交：`daa683d3`
- 关联工作包：`M3-T1.1`（核心租约缓存提取）、`M3-T1.2`（大 `String` spare capacity 与嵌套值实际堆容量上界证明及跨层依赖闭合）

## 1. 五处缓存/句柄/追踪组件语义对比矩阵

| 组件 | 所在包与文件 | 作用域键 / 配额桶 | 时间源与 TTL | 两阶段可见性 | 容量配额 | 淘汰策略与级联钩子 | 领域状态 / 持久化特征 | M3-T1 决策 |
|---|---|---|---|---|---|---|---|---|
| `HistoryReferenceStore` | `zen-agent-app` / `src/history/references.rs` | `RetrievalOwner`（匹配全量 owner，配额桶 `owner.session_id`） | `std::time::Instant`，15 min | `prepared=true` 不可被 `resolve`，Drop 回滚 | 会话 128 句柄；全局 2048 句柄 / 8 MiB | `HardReject`（永不淘汰活页，错误码 `history.reference_capacity_exceeded`） | 支持 `revoke_turn` / `revoke_session` / `revoke_issued` / `clear` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `KnowledgeReferenceStore` | `zen-agent-app` / `src/retrieval/knowledge_references.rs` | `RetrievalScope`（`workspace_id + session_id`） | `time::OffsetDateTime`，15 min | `prepared=true` 不可被 `resolve`，Drop 回滚 | 会话 128 句柄 / 1 MiB；全局 2048 句柄 / 16 MiB | `ScopedLru`（按逻辑时钟淘汰 `!prepared`，会话优先） | 支持 `revoke_session` / `revoke_issued` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `WebSnapshotStore` | `zen-agent-app` / `src/retrieval/snapshots.rs` | `RetrievalScope`（`workspace_id + session_id`） | `time::OffsetDateTime`，15 min | 对 `lookup`/`resolve_cursor` 不可见；持有者 `PreparedSnapshot::view` 允许私有自检；Drop 回滚 | 会话 8 快照 / 8 MiB；全局 128 快照 / 64 MiB；分页游标 512/快照、65536/全局 | `ScopedLru`（淘汰 `!prepared && id != protected`），移除时级联清理 `cursors` | 支持追加游标字节计费（`charge_additional_bytes`）与 `revoke_issued` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `KnowledgeUseTracker` | `zen-agent-app` / `src/knowledge/feedback/tracking.rs` | `RetrievalOwner`（会话计数按 `workspace_id + session_id`） | `time::OffsetDateTime`，15 min | 无两阶段租约（已提交句柄的来源追踪） | 会话 128 / 全局 2048 / 8 MiB | `HardReject` + `dropped` 计数 | 维护 `fetched` / `deliveries`（最多 4 条）/ `consumed` 三阶段反馈状态，并通过 `tokio::sync::RwLock` 门控与 49ms 软超时异步写 `KnowledgeFeedbackStorePort` | **保留独立领域状态追踪器**（不改为缓存别名），补齐堆容量上界证明 |
| `ZenKbBindingStore` | `zen-agent-adapters` / `src/knowledge/zenkb/bindings.rs` | `[u8; 32]` SHA-256(`namespace + reference`) | `time::OffsetDateTime`，15 min | 单阶段批次原子写入（`same_evidence` 校验，无 Lease） | 全局 2048 条 / 16 MiB，单条 32 KiB | 逻辑时钟饱和重置 LRU | 适配器内部私有原生 Citation 令牌绑定 | **保留在 `zen-agent-adapters` 独立实现**（确保零 `adapters → app` 依赖），补齐堆容量上界证明 |

## 2. M3-T1.1 实施与验证

### 2.1 变更摘要

- 新增 `crates/zen-agent-app/src/shared/handle_cache.rs` 并在 `crates/zen-agent-app/src/shared/mod.rs` 导出 `pub mod handle_cache;`：提供参数化 `ScopedLeaseCache<Bucket, Value, Time>`，统一封装 TTL 清理、单调逻辑时钟、两阶段 `prepare_batch` / `prepare_one_with` / `commit` / `rollback`、提交前私有隔离与免淘汰保护、可选 `HardReject` / `ScopedLru` 配额管理、追加字节计费（`charge_additional_bytes`）、移除级联回调与谓词吊销（`retain` / `remove` / `clear`）。
- 重构 `crates/zen-agent-app/src/retrieval/knowledge_references.rs`、`crates/zen-agent-app/src/retrieval/snapshots.rs`、`crates/zen-agent-app/src/history/references.rs` 复用 `ScopedLeaseCache`，全部公共/包内签名与错误码保持不变。

### 2.2 RED → GREEN 验证记录

1. **RED**：执行 `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib shared::handle_cache::tests -- --nocapture --test-threads=1`
   - 结果：`0 passed; 4 failed`（4 项契约单测均按预期在 `todo!("M3-T1.1 RED")` 处失败）。
2. **GREEN**：实现 `ScopedLeaseCache` 并重构三处 app 缓存后，执行：
   - `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib shared::handle_cache::tests -- --nocapture --test-threads=1` → `4 passed; 0 failed`。
   - `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib -- shared::handle_cache::tests history::references retrieval::knowledge_references retrieval::snapshots knowledge::feedback::tracking --nocapture --test-threads=1` → `9 passed; 0 failed`（0 新增编译警告）。
