# M2-T4 显式依赖组合与 Store 审计证据

- 前置提交：`d8991731`（M2-T3 批 E 与出口收尾）
- 本批范围：`crates/zen-agent-app/src/app/runtime_builder.rs`、`crates/zen-agent-app/src/app/test_support/runtime_test_builder.rs`、`crates/zen-agent-app/src/app/test_support/fault_stores.rs`、`crates/zen-agent-app/tests/runtime_architecture_smoke.rs`，以及对 `crates/zen-agent-app/src/app/composition.rs`、`crates/zen-agent-app/src/app/composition/services_build.rs`、`crates/zen-agent-app/src/memory/semantic/index.rs`、`crates/zen-agent-ports/src/{lib,team_workspace}.rs` 与 `crates/zen-agent-adapters/src/sqlite/mod.rs` 的消费者/同事务/生命周期/替换实现审计。
- 契约：按实际生命周期与消费边界建立显式依赖组（`StorageRepos`、`RuntimeAdapters`、`RuntimeBootstrapContext`），不引入单一总存储 trait（`RuntimeStoragePort`）；保持 `SemanticMemoryIndex` / `MemoryVectorIndexPort` 独立注入、保持 `RuntimeDependencyHandles` 内部扁平与各服务窄 `*Deps`、保持所有 `BEGIN IMMEDIATE` 同事务边界、保持零 `zen-agent-adapters → zen-agent-app` 依赖边。

## 1. Store 消费者、同事务、生命周期与替换实现审计矩阵

### 1.1 `zen-agent-adapters` 具体存储类型与生命周期边界

| 具体存储类型 | 所在路径 | 覆盖 Port | 生命周期与信任边界 | 同事务边界（`BEGIN IMMEDIATE` / `pool.begin()`） | 替换 / 聚合裁定 |
|---|---|---|---|---|---|
| `SqliteRuntimeStateStore` | `crates/zen-agent-adapters/src/sqlite/mod.rs:104` | 69 个窄 `*Port`（按领域拆至 `sqlite/*.rs`） | 共享 SQLite WAL 连接池（`sqlx::SqlitePool`） | `session_store`、`memory_store`、`semantic_memory_{store,stage,schema,read}`、`calibration_store`、`channel_{store,pairing_store,delivery_governance_store}`、`maintenance_job_store`、`policy_tool_approval_store`、`repository{,_publish}`、`team_{tokens,storage,quotas,management,governance,execution,audit,open_gate,login_store}`、`workspace_files`、`session_workspace`、`frontier_store`、`stewardship_store`、`background_job_store`、`session_skill_store`、`history_*`、`knowledge_feedback_*`、`runtime_event_store`、`mcp_operator_store`、`skill_{registry,effectiveness_feedback}_store`、`provider_profile_store`、`scheduler_operations_store`、`local_session_ownership` | 保持 69 个窄 Port 独立，不合并为总存储 trait；在 `runtime_builder.rs` 经 `StorageRepos::from_sqlite_store(&store)` 共享单个 `Arc<SqliteRuntimeStateStore>` |
| `SqliteApprovalAuthorityStore` | `crates/zen-agent-adapters/src/sqlite/approval_authority_store.rs:56` | `ApprovalAuthorityStorePort` | 独立 v0.20.0 fencing 权威账本（`connect_v0200_fenced`） | `BEGIN IMMEDIATE` 原子租约/消费/撤销与 `approval_migration` | 独立经 `RuntimeOptions::{scoped_approval_handoff, policy_tool_approval_handoff}` 注入，不并入 `StorageRepos` |
| `SqliteLegacyApprovalHistory` | `crates/zen-agent-adapters/src/sqlite/approval_request_store.rs:498` | `LegacyApprovalHistoryReader` | 只读历史审批视图，严禁写权威状态 | 只读查询 | 在 `CoreRuntimeRepos.approvals` 中保持独立窄接口 |
| `SqliteAccessStore` | `crates/zen-agent-adapters/src/mobile_access/sqlite.rs:18` | mobile access 独立存储 | 独立移动端配对与访问控制库 | 独立连接与事务 | 保持独立生命周期，不并入主运行时 `StorageRepos` |
| `McpOAuthProtectedTokenStore<B>` | `crates/zen-agent-adapters/src/mcp_oauth_token_store.rs:105` | `McpOAuthTokenStorePort` | OS Keyring / 受保护密钥后端（非 SQLite） | 独立密钥存储 | 独立注入，不得耦合 SQLite |
| `DockerSnapshotStore` | `crates/zen-agent-adapters/src/sandbox/docker/snapshot.rs:344` | 沙箱快照持久层 | 文件系统 / Docker 沙箱生命周期 | 独立文件原子写 | 保持沙箱桥接内部管理 |

### 1.2 应用层显式依赖组与独立语义索引边界

| 显式组 / 边界 | 字段与 Port 组成 | 消费者 | 独立替换 / 隔离结论 |
|---|---|---|---|
| `CoreRuntimeRepos` (`runtime_builder.rs`) | `sessions`、`runtime_events`、`tasks`、`task_graphs`（`TaskGraphRuntimeStore`）、`task_events`、`tool_calls`、`approvals`（`LegacyApprovalHistoryReader`）、`background_jobs`、`budget` | `SessionService`、`TaskService`、`TurnService`、`ToolService`、`PromptExecutionEngine` | 每字段为独立 `Arc<dyn *Port>`；支持单字段最小替身 |
| `MemoryAndContextRepos` (`runtime_builder.rs`) | `memories`、`memory_evidence`、`memory_deposition`、`context_guard`、`context_projections`、`workspace_reduction_policy`、`reduction_metrics`、`canary_promotion` | `MemoryService`、`PromptContextService`、`SessionService`、`TurnService` | **显式不含** `memory_vector_index` 与 `semantic_memory`；`FaultInjectingMemoryStore` 可仅替换记忆 3 个 Port |
| `LearningAndSkillRepos` (`runtime_builder.rs`) | `experiences`、`learning_intents`、`profiles`、`skill_candidates`、`skill_registry`、`skill_effectiveness_feedback`、`skill_package_state` | `LearningService`、`PromptContextService`、`ExtensionService` | `NarrowProfileFactDouble` 与 `FaultInjectingProfileFactStore` 仅实现 `ProfileFactStorePort` 即可单口替换 |
| `ChannelAndStewardshipRepos` (`runtime_builder.rs`) | `gateway_bindings`、`channels`、`channel_pairings`、`channel_traces`、`channel_delivery_governance`、`stewardship`、`autonomy` | `ChannelService`、`StewardshipService`、`AutonomyService` | 解除原 `U: StewardshipStorePort + AutonomyStorePort` 泛型绑定；已删除 `FaultInjectingAutonomyStore` 上被迫实现的 **237 行纯转发 `impl StewardshipStorePort`** |
| `RuntimeAdapters` (`runtime_builder.rs`) | `tool_registry`、`tool_executor`、`prompt_guard`、`tool_output_compactor`、`chat_model`、`policy`、`sandbox_profiles`、`extensions` | `ToolService`、`TurnService`、`ExtensionService`、`ReadinessService` | 与存储层清晰分离，非泛型 `Arc<dyn *Port>` 组合 |
| `RuntimeBootstrapContext` (`runtime_builder.rs`) | `workspace_root`、`session_tool_budget_limit`、`skill_attachment_policy_source`、`runtime_options`、`memory_vector_index: Option<Arc<dyn MemoryVectorIndexPort>>` | `RuntimeArchitecture::new` | 承载运行时配置、策略与可选独立向量/语义索引 |
| `SemanticMemoryIndex` (`crates/zen-agent-app/src/memory/semantic/index.rs:21`) | 仅消费 `MemoryStorePort` + `SemanticMemoryStorePort` + `EmbeddingPort` + `SemanticRecallPolicy` + 可选 `BudgetLedgerPort` | 经 `RuntimeOptions::semantic_memory` 注入 `PromptContextService` | **完全独立于 `StorageRepos` 与 `MemoryAndContextRepos`**；embedding 服务仅需实现 `EmbeddingPort`，SQLite 可单独运行，语义不健康时降级且不影响 SQLite 核心会话读写 |
| `TeamWorkspaceStoreBundle` (`crates/zen-agent-ports/src/team_workspace.rs:89`) | 9 个 team/workspace 窄 `Arc<dyn *Port>` 结构体 + `from_store<S>` | `WorkspaceService` 及 team 服务 | 已有合规结构化聚合先例；本次审定 `zen-agent-ports` 保持现有窄 Port 粒度与 `TeamWorkspaceStoreBundle`，不人为合并无关 trait |

## 2. 签名与依赖图变化

1. **装配签名收敛（`crates/zen-agent-app/src/app/runtime_builder.rs`）**：
   - `build_runtime_architecture`：由 **24 个泛型参数、33 个位置参数**（其中 `build_sqlite_runtime_architecture_with_tooling` 重复传入 `&store` 19 次）收敛为 **0 泛型、3 个显式命名组参数**：
     `pub(crate) fn build_runtime_architecture(repos: StorageRepos, adapters: RuntimeAdapters, bootstrap: RuntimeBootstrapContext) -> RuntimeArchitecture`。
   - `RuntimeBuilder::build()`：折叠原 6 分支 `match (database_url, workspace_root, session_tool_budget)` 为单一路径，退役冗余封装 `build_budgeted_sqlite_runtime_architecture` 与 `default_session_tool_budget`。
   - `apply_sqlite_store_option_defaults(&mut runtime_options, &store)`：将 `build_sqlite_runtime_architecture_with_tooling` 中 12 处分散的 `if runtime_options.<store>.is_none() { ... = Some(Arc::new(store.clone())); }` 统一共享单个 `Arc<SqliteRuntimeStateStore>`（保持 `semantic_memory`、`scoped_approval_handoff`、`sandbox_process_bridge` 与 `mcp_client` 等独立生命周期选项不变）。
2. **测试装配去重与强制耦合消除**：
   - `crates/zen-agent-app/src/app/test_support/runtime_test_builder.rs`：6 个故障注入 builder（`build_profile_recall_failing`、`build_memory_recall_failing`、`build_memory_deposition_slow`、`build_memory_write_failing`、`build_memory_quality_rollup_failing`、`build_autonomy_audit_write_failing`）全部改为 `StorageRepos::from_sqlite_store(&store)` + 单字段替换 + 共享 `fault_test_runtime_options` / `fault_test_adapters` / `fault_test_bootstrap`（净减 160 行重复接线）。
   - `crates/zen-agent-app/src/app/test_support/fault_stores.rs`：删除原受 `U: StewardshipStorePort + AutonomyStorePort` 迫使编写的 `impl StewardshipStorePort for FaultInjectingAutonomyStore`（净减 243 行）。
3. **依赖方向图验证**：
   - `cargo tree --locked --offline -p zen-agent-adapters --edges normal --depth 2`：工作区依赖仅含 `zen-agent-core`、`zen-agent-domain`、`zen-agent-ports`、`zen-agent-sandbox-init`、`zen-agent-sandbox-protocol`，**零 `zen-agent-app` 边**。
   - `cargo tree --locked --offline -p zen-agent-adapters --edges all --depth 1` 与 `-p zen-agent-ports --edges all --depth 1`：包含 `[dev-dependencies]` 在内均 **零 `zen-agent-app` 边**。
   - `crates/zen-agent-app/tests/runtime_architecture_smoke.rs`：`session_runtime_direct_core_store_access_is_limited_to_runtime_architecture_wiring` 同步校验 `sessions: repos.core.sessions` 等 6 项核心存储接线，原有全部负向守卫保留。

## 3. TDD RED → GREEN 与核心验证结果

全部 Cargo 命令使用 `--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`（测试附 `-- --test-threads=1`）。

1. **RED 阶段**（改动生产代码前于 `runtime_builder.rs::t4_dependency_composition_tests` 新增测试）：
   - 命令：`cargo test ... -p zen-agent-app --lib t4_dependency_composition_tests -- --test-threads=1`
   - 结果：`exit 1`；`runtime_builder_uses_explicit_dependency_groups_without_24_generic_positional_wiring` 按预期 RED 失败于 `runtime_builder.rs must define explicit dependency group: pub(crate) struct CoreRuntimeRepos`；`sqlite_only_runtime_runs_without_semantic_memory_index` 与 `adapters_crate_has_no_dependency_on_app_crate` 通过。
2. **GREEN 阶段 & 受影响核心验证**：
   - `cargo test ... -p zen-agent-app --lib "app::runtime_builder::" -- --test-threads=1` → **`6 passed; 0 failed`**（含 `sqlite_only_runtime_runs_without_semantic_memory_index`、`semantic_memory_enabled_and_unhealthy_degrades_without_touching_sqlite_storage`、`storage_repos_allows_swapping_single_narrow_port_without_omnibus_trait`、`adapters_crate_has_no_dependency_on_app_crate`、`runtime_builder_uses_explicit_dependency_groups_without_24_generic_positional_wiring`、`m6_fixture_registry_tests`）。
   - `zen-agent-app` 受影响集成测试：
     - `runtime_architecture_smoke`：**`236 passed; 0 failed; 1 ignored`**
     - `v0223_semantic_memory`：**`19 passed; 0 failed`**
     - `memory_context_smoke`：**`44 passed; 0 failed`**
     - `profile_projection_smoke`：**`6 passed; 0 failed`**
     - `autonomy_policy_smoke`：**`9 passed; 0 failed`**
     - `autonomy_revocation_smoke`：**`1 passed; 0 failed`**
     - `v0200_m6_scoped_approval_handoff`：**`4 passed; 0 failed`**
     - `v0201_memory_reliability_smoke`：**`8 passed; 0 failed`**
     - `v0200_m5_process_bridge`：`bridge_is_carried_once_via_runtime_options` 与 `runtime_builder_recovers_before_installing_process_bridge` **2 passed**；`production_tool_runtime_without_typed_authority_denies_before_legacy_executor` 为既有非 fenced 测试库缺 `approval_authority_metadata_v1` 表失败。
     - `v0200_m6_process_product_handoff`：`default_catalog_does_not_advertise_the_alpha_count_tool` **1 passed**；其余 3 项为既有 `src/app/services/tool.rs` 源码扫描路径遗留失败。
     - `diagnostics_runtime_smoke`：**`142 passed; 10 failed`**（含 `memory_write_failure_is_visible_in_diagnostics_without_blocking_turn` 通过；10 项失败均为既有工具数 25 vs 17、Windows `os error 32`、`approval_authority_metadata_v1` 与旧 recall score 字符串问题）。
   - `zen-agent-ports`：
     - `cargo test ... -p zen-agent-ports -- --test-threads=1` → **`exit 0`**（全部 Port 契约 smoke 0 失败）。
   - `zen-agent-adapters`（本批未修改 `zen-agent-adapters` 源码，执行受影响 SQLite 核心事务与库单测）：
     - `sqlite_frontier_atomic_smoke`：**`5 passed; 0 failed`**
     - `sqlite_memory_runtime_smoke`：**`50 passed; 0 failed`**
     - `sqlite_runtime_state_smoke`：**`6 passed; 0 failed`**
     - `v0223_semantic_store`：**`12 passed; 0 failed`**
     - `policy_tool_approval_atomicity`：**`8 passed; 1 failed`**（`consumed_state_survives_restart` 为未改动适配器中既有 `FOREIGN KEY constraint failed` 夹具失败）
     - `zen-agent-adapters --lib`：**`63 passed; 30 failed`**（30 项均为未改动适配器在 Windows 沙箱无 Docker/DACL/hardlink 与既有 `approval_migration` 夹具环境限制）
   - 全工作区编译检查：
     - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，`zen-agent-app (lib)` 维持 **26 个既有警告（0 新增）**。

## 4. M2-T4 出口裁定

1. 显式依赖组（`CoreRuntimeRepos`、`MemoryAndContextRepos`、`LearningAndSkillRepos`、`ChannelAndStewardshipRepos`、`StorageRepos`、`RuntimeAdapters`、`RuntimeBootstrapContext`）已替代 24 泛型 / 33 位置参数装配，消除生产与测试故障注入装配重复，并解除 `FaultInjectingAutonomyStore` 的 237 行跨 Port 强制实现。
2. `SemanticMemoryIndex` 与 `MemoryVectorIndexPort` 保持独立注入；SQLite 单独运行、语义开启与单 Port 最小替身已通过运行时测试验证；语义不健康时公共召回的词法降级及 SQLite 读写隔离由第 5 节补充验证；`zen-agent-adapters` / `zen-agent-ports` 均保持零 `zen-agent-app` 依赖边。
3. 事务原子性、窄服务端口与 `TeamWorkspaceStoreBundle` 保持不变，不按 trait 数量硬合并。
4. **M2-T4 父任务完成（M2 4/7、全版 11/21）**；M1 仍计 `4/5`、`15/16`（T4.4 延期），Cargo `0.20.0-alpha.1`，`implementation_complete=false`、`release_ready=false`。

## 5. 审评修复：公共召回降级回归保护（2026-11-21）

审评发现：原 `semantic_memory_enabled_and_unhealthy_degrades_without_touching_sqlite_storage` 仅在关闭 embedding 后检查索引不可用及已有会话可读取，没有调用公共召回入口，不能单独证明语义不可用时仍能返回词法结果。本次只增强 `runtime_builder.rs` 的测试夹具与该测试，生产装配逻辑未改动。

补充的验证链路：

1. 通过真实 SQLite 运行时写入 50 条记忆、5 条人工重要性标注，并准备 100 条历史召回未命中事件与 1 条已接受沉淀候选；显式配置准入与查询边界，断言生产质量门禁为 `CandidateReady`，重建后语义分区为 `Ready`。
2. 健康时调用 `app.memory().recall_memory_on_demand`，断言路径为 `hybrid_vector_fts`、无降级原因，且返回仅向量可命中的 `deployment procedure`，证明公共装配确实消费注入的索引。
3. 关闭同一 embedding 后，经同一公共入口召回 `target`，断言 `state=ok`、`adapter_path=fts`、`degraded_reason=vector_index_unavailable`，只返回词法目标记忆；embedding 调用计数（包含失败尝试）不再增加，确认不可用后未进入推理。
4. 故障后读取原会话、新建并读取会话、写入并从底层 SQLite 读取新记忆，验证存储读写仍可用。

验证命令与结果（均使用 `--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`）：

- 反向验证：临时将故障切换从 `healthy=false` 改为 `true`，运行单项测试，按预期在公共路径断言失败：实际 `hybrid_vector_fts`、期望 `fts`（`exit 101`）；随后恢复故障注入。
- `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib t4_dependency_composition_tests -- --test-threads=1` → **5 passed; 0 failed**。
- `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test v0223_semantic_memory -- --test-threads=1` → **19 passed; 0 failed**。

本次相关回归合计 **24 passed; 0 failed**，未重跑第 3 节中的全量历史检查。保留既有 dead-code 与增量缓存 hardlink 警告；不改变里程碑计数或发布状态。
