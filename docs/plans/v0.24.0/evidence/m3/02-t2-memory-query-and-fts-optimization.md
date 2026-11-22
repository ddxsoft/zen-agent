# M3-T2 证据：记忆查询与 FTS 兼容优化及学习路由契约收尾

- 日期：2026-11-22
- 基线提交：`04fbe709`（M3-T1 出口）
- 关联工作包：`M3-T2.1`（可信代际轻量 FTS 就绪检查与外部写入失效）、`M3-T2.2`（`PromptContextService` 工具规则批量读取与工作记忆查询下推）、`M3-T2.3`（学习工作流启发式与 `DeferredReview` 路由契约核对）

首发使用 FTS v2 单索引，当前验收见第 5 节。第 1 至 4 节保留当时采用双索引的实测记录。

## 1. M3-T2.1：可信代际轻量 FTS 就绪检查与外部写入失效

### 1.1 原型验证结论（先于优化启用）

在 `crates/zen-agent-adapters/tests/v0223_lexical_adapters.rs` 中新增并执行 `fts_external_invalidation_prototype_covers_data_version_pool_swap_interleaving_reopen_and_rollback`，实测验证了以下 SQLite WAL 约束：
1. **物理连接标识不跨连接比较**：每个新打开或连接池替换后的物理 SQLite 连接 `PRAGMA temp.user_version` 恒为 `0`，首次提交后打上进程单调非零戳（`NEXT_CONN_STAMP`）；不同连接或换连接后绝不复用旧连接的 `data_version`。
2. **快照一致性**：在单个 SQLite 事务内，先执行 O(1) `SELECT 1 FROM sqlite_master LIMIT 1` 固定主库 WAL read-mark，再读取 `PRAGMA temp.user_version` 与 `PRAGMA data_version`，并在同一事务内执行后续 FTS `MATCH` 查询。外部连接在读事务持有快照期间提交修改时，当前事务仍看到一致的提交前快照，而下一次事务立即观测到 `PRAGMA data_version` 递增并失效缓存。
3. **只读事务提交约束（实测捕获的真实缺陷）**：首次运行 GREEN 测试发现若读事务仅 drop 而不 `commit()`，`sqlx` 回滚会把 `PRAGMA temp.user_version = <stamp>` 一并回滚为 `0`（导致 `stable20` 退化为 20 次全表扫描）；在读事务显式 `tx.commit().await?` 后，连接戳持久生效且零回滚开销。
4. **回滚不发布就绪态**：`backfill_memory_fts` 在写事务内完整校验 v1 和 v2，仅在提交成功后发布就绪态。受控双写清除同一连接代际中的未就绪结论，保留已有的可信就绪结论。未验证或外部失效时，v1 覆盖量仍通过 `SELECT COUNT(*) FROM memory_fts` 重算。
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

可信代际内的稳定召回省去了 `LEFT JOIN + COUNT(DISTINCT)` 就绪扫描。受控写入用 `covered_memory_count + delta` 更新覆盖数。上述外部缺行、孤儿行和重复行场景仍会触发实际就绪校验。第 4 节补充同一探针对照及完整统计口径。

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
  - `list_user_memories_by_title_prefix` 用 `owner_id`、`scope = 'USER'` 和 BLOB 前缀比较下推过滤。该比较保留 `_`、`%` 和 NUL 的字面含义，并对返回的候选使用原 Rust 比较器排序。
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
  - `LearningIntentKind::GoalLearningSummary`：携带非空 `source_goal_id` 时先幂等写入目标关联，再保存 `GoalMemoryLink` 路由结果（`target_id = Some(goal_id)`，`status = "ROUTED"`）。关联写入失败时意图保持 `Approved`，修复后可以重试。缺少非空来源目标时返回 `DeferredReview` 和 `"goal_learning_summary.missing_source_goal"`。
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

## 4. T2 审评修复与补测

修复前运行新增集成回归，四项断言按预期失败。修复后重复运行相同断言，验证受控写入恢复中文 v2 召回、回填拒绝不兼容的 v1 元数据、工作记忆前缀与 Rust `starts_with` 一致，以及目标关联写入失败后仍能重试并只生成一条关联。

### 4.1 SQLite 实际执行计数

[FTS 召回探针](probes/fts-recall-performance.rs)对比 `04fbe709` 和 T2 审评修复后的代码。两次均使用 Windows、Rust 1.91.1、SQLite 3.46.0、固定数据集和请求。每个稳定入口先预热 3 次再测 20 次。写入场景测 5 次创建，外部污染场景测插入一个孤儿行后的首个请求。

- SQL 语句数来自 `sqlite3_trace_v2`，计入事务控制、PRAGMA 与应用提交的查询，排除触发器及 FTS 内部 SQL。
- 扫描来自已执行语句的 `sqlite3_stmt_scanstatus_v2`。扫描次数和行数分别为 `SCAN` 循环计数和这些循环的 `NVISIT` 合计，FTS 就绪检查另列。SQLite 直接使用 `Count` 操作码的计数没有逐行扫描计数。
- p50/p95 为同一组端到端样本按最近秩法计算的毫秒值。外部污染每入口只有一个样本。
- 复现时在应用基线和修复源的 `crates/zen-agent-adapters/tests/` 下分别临时复制探针为 `m3_t2_fts_perf.rs`，在 PowerShell 中设置 `$env:LIBSQLITE3_FLAGS = '-DSQLITE_ENABLE_STMT_SCANSTATUS'`，然后顺序运行 `cargo test --locked --offline -j1 -p zen-agent-adapters --test m3_t2_fts_perf -- --nocapture --test-threads=1`。仅探针构建需要该 SQLite 选项。

表中每格为基线 → 修复后。原始和诊断分别对应 `load_fts_recall_channel` 和 `recall_memories_for_context_with_diagnostics`。

| 记忆条数 | 场景及样本数 | SQL 次数 | SCAN 次数 | SCAN 行数 | FTS 就绪扫描次数 | FTS 就绪扫描行数 | p50 (ms) | p95 (ms) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 原始 ×20 | 40 → 120 | 40 → 40 | 20,020 → 40 | 20 → 0 | 20,000 → 0 | 1.224 → 0.482 | 1.560 → 0.634 |
| 1,000 | 诊断 ×20 | 200 → 600 | 140 → 140 | 100,040 → 140 | 100 → 0 | 100,000 → 0 | 32.646 → 28.073 | 38.302 → 31.351 |
| 1,000 | 受控写入 + 原始 ×5 | 60 → 90 | 25 → 25 | 20,055 → 10,035 | 5 → 0 | 5,015 → 0 | 2.896 → 2.306 | 3.700 → 3.238 |
| 1,000 | 外部污染 + 原始 ×1 | 5 → 10 | 3 → 4 | 2,012 → 2,013 | 2 → 2 | 2,011 → 2,011 | 3.158 → 4.894 | 3.158 → 4.894 |
| 1,000 | 外部污染 + 诊断 ×1 | 19 → 34 | 10 → 9 | 8,047 → 2,018 | 8 → 2 | 8,045 → 2,011 | 33.715 → 32.292 | 33.715 → 32.292 |
| 10,000 | 原始 ×20 | 40 → 120 | 40 → 40 | 200,020 → 40 | 20 → 0 | 200,000 → 0 | 11.438 → 0.362 | 15.170 → 0.457 |
| 10,000 | 诊断 ×20 | 200 → 600 | 140 → 140 | 1,000,040 → 140 | 100 → 0 | 1,000,000 → 0 | 366.184 → 313.124 | 417.613 → 356.805 |
| 10,000 | 受控写入 + 原始 ×5 | 60 → 90 | 25 → 25 | 200,055 → 100,035 | 5 → 0 | 50,015 → 0 | 16.256 → 5.843 | 21.118 → 8.610 |
| 10,000 | 外部污染 + 原始 ×1 | 5 → 10 | 3 → 4 | 20,012 → 20,013 | 2 → 2 | 20,011 → 20,011 | 27.804 → 22.541 | 27.804 → 22.541 |
| 10,000 | 外部污染 + 诊断 ×1 | 19 → 34 | 10 → 9 | 80,047 → 20,018 | 8 → 2 | 80,045 → 20,011 | 409.282 → 356.467 | 409.282 → 356.467 |

两条稳定召回路径均消除了就绪检查的全表扫描。事务控制和代际探查增加了稳定路径的 SQL 次数。诊断路径仍会加载和评分候选记忆，索引 `SEARCH` 循环的行数不计入 `SCAN` 列。两个外部污染场景均保留 v2 和 v1 的完整校验并成功召回。

### 4.2 默认配置回归

- 适配器共 66 个通过。`sqlite_memory_runtime_smoke` 51 个，`v0201_memory_migration_smoke` 4 个，`v0223_lexical_adapters` 11 个。
- 应用层共 93 个通过。`learning_projection_smoke` 9 个，`memory_context_smoke` 44 个，`profile_projection_smoke` 6 个，`skill_candidate_pipeline_smoke` 3 个，`stewardship_memory_link_smoke` 10 个，`v0201_memory_recall_quality` 2 个，`v0223_semantic_memory` 19 个。

## 5. 首发 FTS v2 单索引验收

- 新库只创建 v2 索引和词法版本元数据。开发库重开时清理遗留的 v1 派生表，原始记忆和可用的 v2 索引继续可读。
- 受控写入在同一个事务同步 v2，修复索引覆盖时清除同连接的未就绪缓存。两个召回入口在各自的查询事务内使用同一快照完成校验与 SQL 查询。
- 外部写入使 v2 未就绪时，原始 FTS 通道返回 `FtsIndexNotReady`。带诊断的召回仍可用关键词取得候选。回填清理孤儿和重复行，分页补齐缺行。词法版本缺失或不匹配时从原始记忆分页重建，完整校验及提交后恢复 v2。
- 修复前的预期失败覆盖新库仍创建 v1、重开开发库仍保留 v1、原始 FTS 在 v2 缺行时仍使用 v1，以及丢失版本的 v2 索引在重启后被误判就绪。

### 5.1 单索引 SQLite 实测

沿用第 4 节的探针、环境、数据集和计量口径。稳定诊断入口和受控写入分别对照第 4 节的双索引版本。

| 记忆条数 | 场景及样本数 | SQL 次数 | SCAN 次数 | SCAN 行数 | FTS 就绪扫描次数 | FTS 就绪扫描行数 | p50 (ms) | p95 (ms) |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| 1,000 | 原始 ×20 | 120 | 40 | 40 | 0 | 0 | 0.425 | 0.551 |
| 1,000 | 诊断 ×20 | 300 | 80 | 80 | 0 | 0 | 32.441 | 58.748 |
| 1,000 | 受控写入 + 原始 ×5 | 60 | 15 | 5,020 | 0 | 0 | 1.354 | 2.467 |
| 1,000 | 外部污染 + 原始 ×1 | 6 | 2 | 1,007 | 1 | 1,006 | 1.560 | 1.560 |
| 1,000 | 外部污染 + 诊断 ×1 | 14 | 3 | 1,008 | 1 | 1,006 | 65.690 | 65.690 |
| 10,000 | 原始 ×20 | 120 | 40 | 40 | 0 | 0 | 0.471 | 0.560 |
| 10,000 | 诊断 ×20 | 300 | 80 | 80 | 0 | 0 | 306.870 | 487.690 |
| 10,000 | 受控写入 + 原始 ×5 | 60 | 15 | 50,020 | 0 | 0 | 3.008 | 5.333 |
| 10,000 | 外部污染 + 原始 ×1 | 6 | 2 | 10,007 | 1 | 10,006 | 12.679 | 12.679 |
| 10,000 | 外部污染 + 诊断 ×1 | 14 | 3 | 10,008 | 1 | 10,006 | 591.481 | 591.481 |

稳定诊断的 SQL 语句数由 600 降到 300，受控写入加召回由 90 降到 60。两条稳定路径的就绪扫描均为 0。外部污染后各执行一次 v2 完整校验。原始通道返回未就绪，诊断入口使用关键词并命中目标。在本次单样本测量中，诊断入口的关键词降级比此前的 v1 回退耗时更长。

### 5.2 默认配置回归

以下计数来自当时的联合工作区，包含同期的工作记忆前缀修复。

- 适配器 86 项通过，覆盖 SQLite 运行时、迁移、记忆可靠性、词法召回、维护存储和召回输入契约。
- 应用层 97 项通过，覆盖记忆上下文、团队授权、召回质量、记忆可靠性、本地检索评估、语义记忆、调度器回填及模型记忆召回。回填用例等待调度器发布完成计数后核对索引，避免在投影提交和完成计数发布之间读取中间状态。
- 服务层 6 项通过，覆盖服务组装、真实进程中断恢复，以及 v2 回填在第二次索引写入失败时整页回滚。
- `qualification_report::write_combined_qualification` 需要独立的 v0.22.3 组合验收产物和 `ZEN_V0223_QUALIFICATION_OUTPUT`。本次未生成这批产物，复跑时过滤了该报告用例，检索评估套件其余 8 项通过。
