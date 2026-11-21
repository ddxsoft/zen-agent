# M3-T1 证据：同质缓存算法复用与实际堆容量上界证明

- 日期：2026-11-21
- 基线提交：`daa683d3`
- 关联工作包：`M3-T1.1`（`42dee10d`，核心租约缓存提取）、`M3-T1.2`（大 `String` spare capacity 与嵌套值实际堆容量上界证明及跨层依赖闭合）

## 1. 五处缓存/句柄/追踪组件语义对比矩阵

| 组件 | 所在包与文件 | 作用域键 / 配额桶 | 时间源与 TTL | 两阶段可见性 | 容量配额 | 淘汰策略与级联钩子 | 领域状态 / 持久化特征 | M3-T1 决策 |
|---|---|---|---|---|---|---|---|---|
| `HistoryReferenceStore` | `zen-agent-app` / `src/history/references.rs` | `RetrievalOwner`（匹配全量 owner，配额桶 `owner.session_id`） | `std::time::Instant`，15 min | `prepared=true` 不可被 `resolve`，Drop 回滚 | 会话 128 句柄；全局 2048 句柄 / 8 MiB | `HardReject`（永不淘汰活页，错误码 `history.reference_capacity_exceeded`） | 支持 `revoke_turn` / `revoke_session` / `revoke_issued` / `clear` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `KnowledgeReferenceStore` | `zen-agent-app` / `src/retrieval/knowledge_references.rs` | `RetrievalScope`（`workspace_id + session_id`） | `time::OffsetDateTime`，15 min | `prepared=true` 不可被 `resolve`，Drop 回滚 | 会话 128 句柄 / 1 MiB；全局 2048 句柄 / 16 MiB | `ScopedLru`（按逻辑时钟淘汰 `!prepared`，会话优先） | 支持 `revoke_session` / `revoke_issued` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `WebSnapshotStore` | `zen-agent-app` / `src/retrieval/snapshots.rs` | `RetrievalScope`（`workspace_id + session_id`） | `time::OffsetDateTime`，15 min | 对 `lookup`/`resolve_cursor` 不可见；持有者 `PreparedSnapshot::view` 允许私有自检；Drop 回滚 | 会话 8 快照 / 8 MiB；全局 128 快照 / 64 MiB；分页游标 512/快照、65536/全局 | `ScopedLru`（淘汰 `!prepared && id != protected`），移除时级联清理 `cursors` | 支持追加游标字节计费（`charge_additional_bytes`）与 `revoke_issued` | **复用 `shared::handle_cache::ScopedLeaseCache`** |
| `KnowledgeUseTracker` | `zen-agent-app` / `src/knowledge/feedback/tracking.rs` | `RetrievalOwner`（会话计数按 `workspace_id + session_id`） | `time::OffsetDateTime`，15 min | 无两阶段租约（已提交句柄的来源追踪） | 会话 128 / 全局 2048 / 8 MiB | `HardReject` + `dropped` 计数 | 维护 `fetched` / `deliveries`（最多 4 条）/ `consumed` 三阶段反馈状态，并通过 `tokio::sync::RwLock` 门控与 49ms 软超时异步写 `KnowledgeFeedbackStorePort` | **保留独立领域状态追踪器**（不改为缓存别名），补齐堆容量上界证明 |
| `ZenKbBindingStore` | `zen-agent-adapters` / `src/knowledge/zenkb/bindings.rs` | `[u8; 32]` SHA-256(`namespace + reference`) | `time::OffsetDateTime`，15 min | 单阶段批次原子写入（`same_evidence` 校验，无 Lease） | 全局 2048 条 / 16 MiB，单条 32 KiB | 逻辑时钟饱和重置 LRU | 适配器内部私有原生 Citation 令牌绑定 | **保留在 `zen-agent-adapters` 独立实现**（确保零 `adapters → app` 依赖），补齐堆容量上界证明 |

## 2. M3-T1.1 实施与验证（提交 `42dee10d`）

### 2.1 变更摘要

- 新增 `crates/zen-agent-app/src/shared/handle_cache.rs` 并在 `crates/zen-agent-app/src/shared/mod.rs` 导出 `pub mod handle_cache;`：提供参数化 `ScopedLeaseCache<Bucket, Value, Time>`，统一封装 TTL 清理、单调逻辑时钟、两阶段 `prepare_batch` / `prepare_one_with` / `commit` / `rollback`、提交前私有隔离与免淘汰保护、可选 `HardReject` / `ScopedLru` 配额管理、追加字节计费（`charge_additional_bytes`）、移除级联回调与谓词吊销（`retain` / `remove` / `clear`）。
- 重构 `crates/zen-agent-app/src/retrieval/knowledge_references.rs`、`crates/zen-agent-app/src/retrieval/snapshots.rs`、`crates/zen-agent-app/src/history/references.rs` 复用 `ScopedLeaseCache`，全部公共/包内签名与错误码保持不变。

### 2.2 RED → GREEN 验证记录

1. **RED**：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib shared::handle_cache::tests -- --nocapture --test-threads=1`
   - 结果：`0 passed; 4 failed`（4 项契约单测均按预期在 `todo!("M3-T1.1 RED")` 处失败）。
2. **GREEN**：
   - `shared::handle_cache::tests`：`4 passed; 0 failed`。
   - `shared::handle_cache::tests` + `history::references` + `retrieval::*` + `knowledge::feedback::tracking`：`9 passed; 0 failed`（0 新增编译警告）。

## 3. M3-T1.2 实施与实际堆容量上界证明

### 3.1 RED 实测发现的两个真实堆容量空洞

在 `crates/zen-agent-domain/src/knowledge.rs` 为 `knowledge_identifier!`、`knowledge_bounded_text!` 与 `KnowledgeReference` 补充只读 `heap_capacity(&self) -> usize` 观测能力后，针对五处缓存/追踪器构造每字段 `String::with_capacity(4 * 1024 * 1024)` 及 `Vec::with_capacity(1024)` 的超大 spare capacity 输入，直接度量缓存内部保留的所有 `String`/`Vec` 的实际 `.capacity()` 总和并与计费 `entry.bytes` 对照，首次运行观察到 **2 处真实 RED 失败**：

1. **`HistoryReferenceStore::prepare`**（`crates/zen-agent-app/src/history/references.rs`）：
   - RED 断言输出：`retained heap capacity 12583028 exceeded charged bytes 981`（12 MiB 调用方 spare capacity 通过按值传入的 `Handle` 直接进入缓存，而 `entry.bytes` 仅按 JSON 序列化长度计费 981 字节）。
2. **`WebSnapshotStore::prepare`**（`crates/zen-agent-app/src/retrieval/snapshots.rs`）：
   - RED 断言输出：`assertion left == right failed: left: 4, right: 1`（`serde_json::from_slice` 反序列化单元素 `pages`/`failures` 后，`Vec` 仍保留 4 槽扩容余量而非精确收缩）。

其余三处（`KnowledgeReferenceStore`、`KnowledgeUseTracker`、`ZenKbBindingStore`）经 `.capacity()` 实测确认保留堆容量严格低于 `entry.bytes` 且 `< 16 KiB`。

### 3.2 GREEN 修复摘要

- `crates/zen-agent-app/src/history/references.rs`：新增 `compact_owner` 与 `compact_handle`，在 `HistoryReferenceStore::prepare` 入库前对 `owner` 与所有 `Handle` 变体的 `String` 字段显式 `shrink_to_fit()`，彻底阻断调用方 spare capacity 泄漏。
- `crates/zen-agent-app/src/retrieval/snapshots.rs`：在 `WebSnapshotStore::prepare` 完成 `serde_json::from_slice` 后显式调用 `result.pages.shrink_to_fit()` 与 `result.failures.shrink_to_fit()`，消除 `Vec` 扩容余量。
- `crates/zen-agent-adapters/src/knowledge/zenkb/bindings.rs`：新增 `ZenKbBinding::compact()` 显式收缩 `citation` 全部 `String` 字段并在 `remember_batch_scoped` 调用，避免仅隐式依赖 `#[derive(Clone)]`。
- `crates/zen-agent-app/tests/v0223_history_tools.rs` 与 `crates/zen-agent-app/tests/v0223_history_access.rs`：同步挂载 `#[path = "../src/shared/handle_cache.rs"]` 私有模块测试桥接。

### 3.3 GREEN 验收与依赖树实测记录

| 验证命令 | 结果 | 说明 |
|---|---|---|
| `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib -- shared::handle_cache::tests history::references::tests retrieval::knowledge_references::tests retrieval::snapshots::tests knowledge::feedback::tracking::tests --nocapture --test-threads=1` | **16 passed; 0 failed** | 覆盖全部 4 处 app 组件的 spare capacity 实测 `.capacity()` 上界、两阶段租约隔离、TTL、LRU/HardReject 与交错撤权归零 |
| `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test v0221_web_snapshot -- --nocapture --test-threads=1` | **13 passed; 0 failed** | 快照私有准备、全局/会话字节与条数 LRU、65536 游标级联清理、中断无迟交全部通过 |
| `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test v0223_history_tools -- --nocapture --test-threads=1` | **38 passed; 0 failed** | 历史工具分页、句柄撤权、取消隔离与 `shared_handle_cache` 全部通过 |
| `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --lib knowledge::zenkb::bindings -- --nocapture --test-threads=1` | **6 passed; 0 failed** | 包含 `oversized_spare_capacity_binding_fields_are_compacted_below_charged_bytes` 实测通过 |
| `cargo tree --offline -p zen-agent-adapters \| Select-String "zen-agent-app"` | **0 匹配（exit 0）** | 确认 `zen-agent-adapters` 对 `zen-agent-app` 零直接/传递依赖 |
| `zen-agent-app` (lib) 编译告警计数 | **26 warnings（25 代码告警 + 1 Windows hardlink 提示）** | 与 M2 出口基线（25 代码告警）完全持平，0 新增告警 |

### 3.4 同套命令中观察到的无关既有基线失败（如实记录）

- `zen-agent-app --lib` 全量运行（445 passed; 4 failed; 2 ignored）：4 项失败全部属于非 M3-T1 的既有 Windows 沙箱/环境基线（`document_delivery::execution::tests::*` 3 项返回 `setup_needed`，`app::services::tool::tests::workspace_binding_dispatch_revalidates_canonical_containment` 1 项）；与 M3-T1 相关的 16 项单测全部通过。
- `v0223_history_access`（27 passed; 2 failed）：2 项失败为 Windows 沙箱 `mklink /J` `Access is denied`（`normalized_root_alias_matches_but_retargeted_link_revokes_grant`）与既有 `session.ownership_immutable_or_not_found`（`root_or_workspace_rebinding_denies_existing_grant`）；其中 `history_references` 与 `shared_handle_cache` 全部 11 项通过。
- `v0223_knowledge_use_tracking`（6 passed; 8 failed）：6 项直接覆盖 `KnowledgeUseTracker` 容量、TTL、50ms 门控、精确消费与 spare capacity 上界的测试（含新增 `tracking::tests::oversized_spare_capacity_owner_and_reference_stay_within_charged_bytes_and_preserve_feedback_lifecycle`）全部通过；8 项走 `RuntimeBuilder::with_sqlite_runtime_state_store` 的集成用例因未初始化 M2-T6 新增表 `approval_authority_metadata_v1` 报错（`(code: 1) no such table: approval_authority_metadata_v1`），属既有测试夹具基线，与 M3-T1 改动无关。
