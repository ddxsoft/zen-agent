# M3-T2 证据：记忆查询与 FTS 兼容优化及学习路由契约收尾

- 日期：2026-11-22
- 基线提交：`04fbe709`（M3-T1 出口）
- 关联工作包：`M3-T2.1`（可信代际轻量 FTS 就绪检查与外部写入失效）、`M3-T2.2`（`PromptContextService` 工具规则批量读取与工作记忆查询下推）、`M3-T2.3`（学习工作流启发式与 `DeferredReview` 路由契约核对）

## 1. M3-T2.1：可信代际轻量 FTS 就绪检查与外部写入失效

### 1.1 原型验证结论（先于优化启用）

在 `crates/zen-agent-adapters/tests/v0223_lexical_adapters.rs` 中新增并执行 `fts_external_invalidation_prototype_covers_data_version_pool_swap_interleaving_reopen_and_rollback`，实测验证了以下 SQLite WAL 约束：
1. **物理连接标识不跨连接比较**：每个新打开或连接池替换后的物理 SQLite 连接 `PRAGMA temp.user_version` 恒为 `0`，首次提交后打上进程单调非零戳（`NEXT_CONN_STAMP`）；不同连接或换连接后绝不复用旧连接的 `data_version`。
2. **快照一致性**：在单个 SQLite 事务内，先执行 O(1) `SELECT 1 FROM sqlite_master LIMIT 1` 固定主库 WAL read-mark，再读取 `PRAGMA temp.user_version` 与 `PRAGMA data_version`，并在同一事务内执行后续 FTS `MATCH` 查询。外部连接在读事务持有快照期间提交修改时，当前事务仍看到一致的提交前快照，而下一次事务立即观测到 `PRAGMA data_version` 递增并失效缓存。
3. **只读事务提交约束（实测捕获的真实缺陷）**：首次运行 GREEN 测试发现若读事务仅 drop 而不 `commit()`，`sqlx` 回滚会把 `PRAGMA temp.user_version = <stamp>` 一并回滚为 `0`（导致 `stable20` 退化为 20 次全表扫描）；在读事务显式 `tx.commit().await?` 后，连接戳持久生效且零回滚开销。
4. **回滚不发布就绪态**：`backfill_memory_fts` 仅在 `tx.commit().await?` 成功后发布 `(conn_stamp, data_version, v2_ready, v1_ready)`；受控写入路径在未验证或外部失效时自动回退至精确 `SELECT COUNT(*) FROM memory_fts`。
5. **外部污染反例全覆盖**（`external_fts_corruption_with_unchanged_metadata_triggers_invalidation_and_safe_fallback`）：独立连接在保持 `memory_fts_v2_metadata` / `memory_fts_metadata` 完全不变的前提下，分别删除索引行、插入孤儿行、以及制造“总行数相等但含重复行且缺失合法 `memory_id`”的污染（覆盖 v2 与 v1 及重开连接场景），下一次召回前均立即触发 `external_invalidations`、执行冷路径完整校验并安全降级，不漏掉原本可召回的记忆，经 `backfill_memory_fts` 修复后恢复 v2 就绪。

### 1.2 1k / 10k 数据集前后对照实测表

| 数据集规模 | 场景 | 阶段 | `full_v2_scans` | `fast_v2_hits` | `sync_count_scans` | `sync_delta_updates` | `external_invalidations` | p50 延迟 (ms) | p95 延迟 (ms) |
|---|---|---|---:|---:|---:|---:|---:|---:|---:|
| `n = 1,000` | 20 次稳定词法召回 (`load_fts_recall_channel`) | BEFORE (RED) | 20 | 0 | 0 | 0 | 0 | 1.912 | 2.214 |
| `n = 1,000` | 20 次稳定词法召回 (`load_fts_recall_channel`) | AFTER (GREEN) | **0** | **20** | 0 | 0 | 0 | **0.438** | **0.463** |
| `n = 1,000` | 5 次受控写入 + 召回 (`create_memory` + recall) | BEFORE (RED) | 5 | 0 | 5 | 0 | 0 | 3.584 | 4.229 |
| `n = 1,000` | 5 次受控写入 + 召回 (`create_memory` + recall) | AFTER (GREEN) | **0** | **5** | **0** | **5** | 0 | **1.674** | **2.695** |
| `n = 1,000` | 外部连接插入 FTS 孤儿行后首次召回（冷路径） | AFTER (GREEN) | 1 | 0 | 0 | 0 | **1** | 3.983（单次） | 3.983（单次） |
| `n = 10,000` | 20 次稳定词法召回 (`load_fts_recall_channel`) | AFTER (GREEN) | **0** | **20** | 0 | 0 | 0 | **0.407** | **0.527** |
| `n = 10,000` | 5 次受控写入 + 召回 (`create_memory` + recall) | AFTER (GREEN) | **0** | **5** | **0** | **5** | 0 | **7.874** | **8.285** |
| `n = 10,000` | 外部连接插入 FTS 孤儿行后首次召回（冷路径全表校验） | AFTER (GREEN) | 1 | 0 | 0 | 0 | **1** | 34.743（单次） | 34.743（单次） |

> 结论：可信代际内稳定词法召回从 `O(N)` 全表 `LEFT JOIN + COUNT(DISTINCT)` 收敛为 `O(1)` 固定开销（`n=1,000` p50 `1.912ms → 0.438ms`、`n=10,000` p50 `0.407ms` 对比冷路径全表扫描 `34.743ms`），受控写入消除 `SELECT COUNT(*) FROM memory_fts`（改用 `covered_memory_count + delta`），同时外部直接污染 FTS 仍 100% 触发即时失效与完整降级校验；未改动 `main` schema（零迁移风险）。

### 1.3 M3-T2.1 验证命令与结果

- `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test v0223_lexical_adapters --test v0201_memory_migration_smoke --test sqlite_memory_runtime_smoke -- --nocapture --test-threads=1`
  - `sqlite_memory_runtime_smoke`：**50 passed; 0 failed**
  - `v0201_memory_migration_smoke`：**4 passed; 0 failed**
  - `v0223_lexical_adapters`：**8 passed; 0 failed**
  - 编译告警：`zen-agent-adapters (lib)` 仅 1 条 Windows hardlink 提示（0 代码警告）。

## 2. M3-T2.2：`PromptContextService` 工具规则批量读取与工作记忆查询下推

### 2.1 变更摘要

- `crates/zen-agent-ports/src/memory_store.rs`：在 `MemoryStorePort` 增加带安全默认回退实现的 `get_memories_by_ids(&self, memory_ids: &[MemoryId])` 与 `list_user_memories_by_title_prefix(&self, workspace_id: &str, session_id: Option<&SessionId>, title_prefix: &str)`。
- `crates/zen-agent-adapters/src/sqlite/memory_store.rs`：在 `SqliteRuntimeStateStore` 覆写上述两方法：
  - `get_memories_by_ids` 使用单次 `QueryBuilder` `IN (...)` 查询（带 `owner_id = local_single_user()` 过滤），并按输入去重原序返回；
  - `list_user_memories_by_title_prefix` 使用 `WHERE owner_id = ... AND scope = 'USER' AND SUBSTR(title, 1, LENGTH(?1)) = ?1 ORDER BY updated_at DESC, created_at DESC, memory_id DESC` 下推过滤（避免 `LIKE` 对 `_`/`%` 通配符误匹配，且对返回的少量候选执行原 Rust 比较器确保排序完全等价）。
- `crates/zen-agent-app/src/app/services/prompt_context.rs`：
  - `load_tool_rule_projection` 改用单次 `get_memories_by_ids` 消除最多 16 次 N+1 查询，保持原序、workspace 过滤、`tool_rule_memory_lookup_failed` 降级与字符预算截断；
  - `load_working_memory_partition` 改用 `list_user_memories_by_title_prefix` 替代拉取全量 `USER`/`WORKSPACE`/`SESSION` 记忆，保持同 `title` 去重、超预算跳读继续凑满 `limit.min(3)` 与 `rendered_chars` 公式。

### 2.2 RED → GREEN 与 1k 数据集实测对照

1. **RED**：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib m3_t22_ -- --nocapture --test-threads=1`
   - 结果：`0 passed; 2 failed`（`get_memories_by_ids_calls == 0 != 1`，`list_user_memories_by_title_prefix_calls == 0 != 1`）。
2. **GREEN & SQLite `n = 1,000` 实测**（`sqlite_memory_runtime_smoke::m3_t22_sqlite_batch_lookup_and_working_memory_pushdown_benchmark`）：

| 优化项 | BEFORE（原路径） | AFTER（优化路径） | 实测收益 |
|---|---|---|---|
| 工具规则投影（16 条 `tool_rule` ID，含重复与逆序） | 16 次 `get_memory`：`2.830ms` | 1 次 `get_memories_by_ids`：`0.778ms` | 查询次数 **16 → 1**，延迟 **3.6x 降低** |
| 工作记忆分区（1,000 条工作区/用户混合记忆，含 `_`/`%` 前缀） | `list_memories_for_context` 拉取 1,000 行：`10.023ms` | `list_user_memories_by_title_prefix` 仅返回 2 行：`0.404ms` | 传输行数 **1,000 → 2**，延迟 **24.8x 降低** |

### 2.3 M3-T2.2 回归验证结果

- `zen-agent-adapters --test sqlite_memory_runtime_smoke m3_t22_`：**1 passed; 0 failed**
- `zen-agent-app --lib m3_t22_`：**2 passed; 0 failed**
- `zen-agent-app --test memory_context_smoke --test v0201_memory_recall_quality --test v0223_semantic_memory`：
  - `memory_context_smoke`：**44 passed; 0 failed**
  - `v0201_memory_recall_quality`：**2 passed; 0 failed**（24/24 标注语料 `correct: true`）
  - `v0223_semantic_memory`：**19 passed; 0 failed**

## 3. M3-T2.3：学习启发式核对与 `DeferredReview` 路由契约收尾

### 3.1 启发式与路由契约审计

- 审计 `crates/zen-agent-app/src/learning/workflow/{profile_projection,skill_candidate,experience}.rs`：
  - `derive_profile_fact_update`、`derive_skill_candidate_update` 与 `build_experience_record_from_terminal_task` 均为纯确定性规则，保留 `source_experience_ids` / `source_links` 溯源与 `Disabled`/`Reset` 排除语义，以及审批拒绝仅产出高风险 `Proposed`（绝不自动记住审批）约束。
- 修复 `crates/zen-agent-app/src/app/services/learning.rs` 与 `crates/zen-agent-app/src/app/services/learning/intents.rs` 中的 `route_learning_intent` 路由契约，消除过时的临时文案 `"learning intent target is deferred in M3"`：
  - `LearningIntentKind::MemoryEvidenceChunk`：经 `sanitize_memory_write_text` 脱敏校验后，直接确定性路由至 `LearningIntentRouteTarget::MemoryEvidence`（调用 `record_learning_memory_evidence`，`target_id = "learning-intent-evidence:<id>"`，`status = "ROUTED"`；空白内容或落盘失败返回对应 `DEGRADED` 原因码）。
  - `LearningIntentKind::GoalLearningSummary`：携带非空 `source_goal_id` 时确定性路由至 `LearningIntentRouteTarget::GoalMemoryLink`（`target_id = Some(goal_id)`，`status = "ROUTED"`，同步写入 `record_learning_intent_goal_link`）；缺少 `source_goal_id` 时显式返回 `DeferredReview` + `"goal_learning_summary.missing_source_goal"`。
  - `LearningIntentKind::MemoryNote` 与 `LearningIntentKind::ScheduleLearningFeedback`：无自动直写目标，保留显式人工审阅边界 `DeferredReview`，分别返回规范化能力原因码 `"learning.route.manual_review_required:memory_note"` 与 `"learning.route.manual_review_required:schedule_learning_feedback"`。

### 3.2 RED → GREEN 与 M3-T2 出口验收结果

1. **RED**：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib m3_t23_ -- --nocapture --test-threads=1`
   - 结果：`0 passed; 1 failed`（`production learning routing must not emit stale 'deferred in M3' message`）。
2. **GREEN**：
   - `zen-agent-app --lib m3_t23_`：**1 passed; 0 failed**
   - `learning_projection_smoke`：**9 passed; 0 failed**
   - `profile_projection_smoke`：**6 passed; 0 failed**
   - `skill_candidate_pipeline_smoke`：**3 passed; 0 failed**
   - `stewardship_memory_link_smoke`：**9 passed; 0 failed**
   - 沿用本阶段已验证且源码未再改动的 M3-T2.1/T2.2 记忆与召回套件：`sqlite_memory_runtime_smoke`（50+1）、`v0201_memory_migration_smoke`（4）、`v0223_lexical_adapters`（8）、`memory_context_smoke`（44）、`v0201_memory_recall_quality`（2）、`v0223_semantic_memory`（19），`zen-agent-app (lib)` 维持 25 代码告警基线（0 新增警告）。
