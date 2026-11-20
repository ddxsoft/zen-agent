# M2-T1 剩余组合集成夹具、`dependency_count`、`grpc_smoke` 历史失败与编译警告保留／交接台账

日期：2026-11-21；起点 `b9b54eb2`。在当前 master 顺序执行，无子代理。汇总 01–29 批迁移后的 M0 259 项候选符号最新分布、剩余测试导出的组合／集成保留依据、C01 剩余 13 处 `dependency_count` 的 T3/T4 交接边界、M0 `grpc_smoke` 28 项历史失败的归属任务，以及收敛导出后暴露的 26 项 `zen-agent-app` 编译警告归口清单。

## 1. M0 259 项候选符号最新分布（`b9b54eb2`）

复跑官方审计脚本 `docs/plans/v0.24.0/evidence/m2/probes/audit-test-export-consumers.ps1`（输出见 [retained-fixtures-handoff-inventory.json](retained-fixtures-handoff-inventory.json) 与 [日志](logs/t13-retained-fixtures-audit.log)）：

| 分类 | M0 初始 | 证据19 | 证据21 | 当前（证据30） | 说明 |
|---|---:|---:|---:|---:|---|
| `baseline_candidate_names` | 259 | 259 | 259 | **259** | M0 基线候选名称总数 |
| `absent`（全仓零引用） | 0 | 26 | 36 | **74** | 已随纯单测迁回、无用根别名及重复转发器清理彻底退役 |
| `source_or_cfg_review`（仅源码／`cfg(test)` 命中） | — | 18 | 11 | **16** | 全部已完成逐项核对（见下表 1.1） |
| `with_test_paths`（`tests/` 路径命中） | — | 215 | 212 | **169** | 保留作为跨模块／跨 crate 组合集成夹具、源码边界锚点或后续任务交接项（见 1.2） |

### 1.1 16 项仅源码／`cfg(test)` 命中符号逐项核对

| 符号名称 | 当前所在位置 | 处置结论与归属 |
|---|---|---|
| `compose_projection_sections_for_test`、`compose_prompt_section_metadata_for_test`、`compose_prompt_source_sections_for_test` | `session/workflow/prompt_sections.rs`（`#[cfg(test)]`） | 已在证据25迁回模块私有测试内部，无对外导出 |
| `context_candidates_from_tools_with_active_names_for_test` | `session/context_planning/candidate.rs`（`#[cfg(test)]`） | 已在证据24迁回模块私有测试内部，无对外导出 |
| `reduce_fixture_for_test` | `session/reduction/pipeline.rs`（`#[cfg(test)]`）及 `reduction/mod.rs::tests` | 已在证据28收敛为 `#[cfg(test)]` 内部辅助函数，无对外导出 |
| `list_latest_memory_importance_for_test` | `app/services/memory.rs` → `memory/service.rs::list_latest_memory_importance` | 证据29已移除 `MemoryAppService` 重复 `*_for_test` 包装；底层 `MemoryService` 内部方法名交接 **M2-T3** 随 memory 域透传收敛统一正名 |
| `cancel_child_task_for_test` | `task/service.rs` | 证据20已确认由正式 `TaskAppService::cancel_child_task` 调用，承担生产取消职责；交接 **M2-T3** 随 task 域透传消除正名 |
| `build_static_task_graph_edge_for_test` | `task/workflow/graph.rs`、`task/graph_service.rs` | 证据20已确认由 `TaskGraphService` 创建静态边时实际调用；交接 **M2-T3** 正名 |
| `assert_production_orchestrator_constructible_for_test`、`build_http_mcp_operator_service_for_test`、`build_sse_mcp_operator_service_for_test`、`build_runtime_mcp_operator_service_for_test`、`connect_in_memory_for_test`、`with_in_memory_approved_handoffs_for_test`、`legacy_noop_for_test`、`prompt_section_kind_for_test` | `app/test_support/*`、`app/runtime_builder.rs`、`sqlite/approval_authority_store.rs`、`session/*` | 证据20已确认为 `RuntimeTestBuilder` 装配、内存审批账本或组合测试夹具的内部实现支撑，无冗余根重导出，**明确保留** |

### 1.2 169 项 `tests/` 命中符号（含 `crates/zen-agent-app/src/lib.rs` 剩余 87 项 `*_for_test`／`ForTest` 导出）分类保留与交接台账

| 符号族 | 代表符号／数量 | 实际消费者（`tests/` 或跨 crate） | 保留依据与后续交接门槛 |
|---|---|---|---|
| **Runtime Architecture Snapshot & Topology** | `runtime_architecture_snapshot_for_test`、`runtime_options_for_test`、`RuntimeArchitectureSnapshot`、`RuntimeOptionsSnapshot` | `runtime_architecture_smoke`、`runtime_wiring_smoke`、`session_skill_state_smoke`、`tool_registry_runtime_smoke`、跨 crate `bins/zen-agent-service/tests/mobile_http_smoke.rs` | **明确保留**：验证 HTTP/gRPC 共享单一 runtime 实例、装配拓扑与门禁开关；按 M2-T1 契约不得为减少导出数量破坏跨 crate 装配观察能力 |
| **Readiness & Diagnostics 组合检查入口** | `build_*_readiness_check_for_test`（17项）、`build_basic_readiness_snapshot_for_test`、`build_readiness_snapshot_for_test`、`readiness_check_for_test`、`build_latest_compaction_checkpoint_diagnostics_for_test`、`build_llm_compaction_diagnostics_for_test` | `diagnostics_runtime_smoke`、`managed_runtime_bootstrap_workflow_smoke`、`provider_check_workflow_smoke`、`v0200_m6_sandbox_readiness`；其中 `build_provider_profile_readiness_check_for_test`、`build_readiness_snapshot_for_test` 另由 `bins/zen-agent-service/src/grpc/task_knowledge_diagnostics_control.rs` 调用 | **明确保留并交接 M2-T3/T4**：跨 service/gRPC 与真实 SQLite checkpoint/attempt 存储的组合诊断入口；gRPC 侧直接调用的2项在 **M2-T3** readiness 域收敛时去掉 `_for_test` 后缀 |
| **Reduction Pipeline／Pressure／Context Planning 组合夹具** | `run_composable_reduction_pipeline*_for_test`、`reduce_messages_with_*_for_test`、`run_tool_projection_reload_stage_for_test`、`run_transcript_llm_autocompact_stage_for_test`、`summarize_tool_output_with_optional_llm_for_test`、`final_pressure_recheck*_for_test`、`evaluate_final_hard_limit_for_test`、`build_prompt_pressure_trace_for_messages_for_test`、`prepare_provider_attempt_for_test`、`estimate_*_units_for_test`、`context_candidates_from_*_for_test` 等（约31项） | `compression_recovery_smoke`、`composable_reduction_pipeline_smoke`、`reduction_replay_corpus_smoke`、`submit_prompt_smoke`、`tool_turn_loop_smoke`、`final_context_guard_smoke`、`provider_attempt_preparation_smoke`、`v0191_m4_*`、`v0192_m3_*`、跨 crate `bins/zen-agent-service/tests/v024_frontier_live_qa.rs` | **明确保留并交接 M2-T5**：驱动多阶段 reduction 流水线、replay corpus、provider attempt 准备及跨包 live QA 的组合夹具；在 **M2-T5（上下文编排与 Wire）** 抽取公共编排与 breaker 矩阵时同步收敛 |
| **Bounded Frontier／Frontier Commit／Semantic Fold 组合夹具** | `bounded_frontier::*`（13项）、`commit_frontier_with_recompute_for_test`、`plan_frontier_with_rebuild_context_for_test`、`FrontierPlanInputForTest`、`FrontierSemanticRebuildContextForTest`、`execute_semantic_fold_for_test`、`assemble_semantic_candidate_for_test`、`extract_semantic_render_input_for_test`、`semantic_attempt_telemetry_for_test`、`semantic_fold_evaluation_from_execution_result_for_test`、`resolve_context_evidence_for_test`（约25项） | `bounded_frontier_workflow_smoke`、`frontier_bootstrap_smoke`、`frontier_commit_coordinator_smoke`、`v0191_m5_support/frontier_endurance.rs`、`v0192_m4_context_evidence_*`、`v0192_m5_semantic_*`、`v0192_m6_integrated_qualification_smoke`、`v024_frontier_fact_retention_smoke` | **明确保留并交接 M2-T5**：验证 CAS 冲突重算有界性、quarantined projection 修复、semantic fold 端到端故障降级与 M1 R01 事实保留的组件级组合测试入口；在 **M2-T5** 统一编排时评估收敛 |
| **Constrained Process Descriptor & Sandbox 跨包夹具** | `constrained_process_tool_spec_for_test`、`ConstrainedProcessBuildContextForTest`、`ConstrainedProcessDescriptorForTest`、`ConstrainedProcessDescriptorRegistrationForTest` | `v0200_m6_constrained_process_reuse`、`v0200_m6_fixture_registration`、`v0200_m6_process_product_handoff`、跨 crate `bins/zen-agent-service/src/grpc.rs` 与 `bins/zen-agent-service/tests/v0200_m6_*` | **明确保留并交接 M2-T7**：跨 `zen-agent-app` 与 `zen-agent-service` 的受控进程 descriptor 注册夹具；在 **M2-T7** 清理生产 fixture 耦合时按等价入口保护处置 |
| **`RuntimeTestBuilder`／App Facade 状态注入与观测辅助方法** | `app::test_support::*`（`http/sse/stdio_mcp_trust_policy_for_test`、`build_skill_package_catalog_service_for_test`）、`ZenAgentApp`／各 Service 上的 `*_for_test` 状态注入或查询（如 `upsert_context_guard_state_for_test`、`captured_messages_for_test`、`captured_requests_for_test`、`with_llm_compaction_policy_for_test`、`recurrence_next_after_for_test` 等） | `crates/zen-agent-app/tests/*_smoke.rs` 及 `bins/zen-agent-service/tests/*` 集成测试 | **明确保留并交接 M2-T3/T4/T6**：集成测试用于注入故障、预设 SQLite 状态或捕获模型请求的测试夹具；其中经 `app/boundaries` 与 `app/services` 纯透传的包装在 **M2-T3** 随域收敛 |
| **非 `zen-agent-app` 包的模块级测试辅助导出** | `zen-agent-adapters`（`classify_shell_command_for_test`、`classify_workspace_path_for_test`、`classify_glob_pattern_for_test`、`build_mcp_json_rpc_request_for_test`、`extract_mcp_json_rpc_result_for_test`、`fake_for_test`、`encrypt_payload_for_test`、`is_fts_recall_enabled_for_test`）、`zen-agent-cli`（`doctor::classify_*_for_test`、`inspect_local_checks_for_test`）、`zen-agent-client`（`empty_for_test`）、`zen-agent-service`（`history_supervisor_for_test`） | 对应包集成测试 `native_tool_executor_smoke`、`native_filesystem_tools_smoke`、`mcp_protocol_smoke`、`cli_doctor_smoke`、`cli_smoke`、`feishu_callback_http_smoke` 等 | **明确保留并交接 M2-T2/T7**：各终端／适配器包的集成测试夹具；其中 `cli::doctor` 与 `client` 相关项在 **M2-T2（客户端依赖与包边界）** 核对，`service`／`cli` 其余项在 **M2-T7** 核对 |
| **源码切分锚点（非跨包函数调用）** | `normalize_resource_uri_for_test` | 位于 `mcp/resource_read.rs` 的 `#[cfg(test)]` 内；`runtime_architecture_smoke` 仅将其名称字符串用作源码切分边界 | **明确保留**（已在证据19核实） |

---

## 2. C01 剩余 13 处 `dependency_count` 与 C06 架构断言交接台账

- **M2-T1 已完成处置**：
  - [证据08](08-dependency-count-consumers.md) 已删除 `ExtensionService::dependency_count`（消除静态元数据读取配置锁的副作用）并补齐单轮工具调用事件基数／顺序保护；
  - [证据09](09-operator-reader-protection.md) 已删除 `ReadinessService::dependency_count`、`DiagnosticsService::dependency_count` 及 `service_names` 中对 `prompt_execution` 计数的丢弃调用，并以单次 reader 调用与错误传播单测接替 `m3_operator_services_use_reader_contracts` 中的3处计数断言。
- **明确保留并交接后续任务的 13 处 `dependency_count()`**：
  - 位置：`RuntimeServices::dependency_counts()`（`crates/zen-agent-app/src/app/composition/services_build.rs:376`）汇总的 13 个服务计数（`session`、`session_skill_state`、`turn`、`task`、`tool`、`memory`、`autonomy`、`learning`、`stewardship`、`channel`、`knowledge`、`prompt_context`、`prompt_execution`）。
  - 当前活动消费者：`runtime_architecture_smoke::runtime_service_dependency_counts_match_m1_design`（冻结13行）、`runtime_architecture_smoke::channel_service_dependency_count_includes_transport_registry`（检查 channel 装配）、`session_skill_state_smoke::runtime_builder_injects_session_skill_dependencies_without_prompt_activation`（检查 `session_skill_state=3`）。
  - **交接规则**：
    1. 非渠道 12 个域交接至 **M2-T3（逐域消除透传）** 与 **M2-T4（显式依赖组合与 Store 审计）**：每修改一个域的句柄或聚合 Port 前，先补齐该域“单次仓储写入、同事务原子性、独立语义索引可替换”的行为保护，再同步更新或退役对应行的固定数字断言；
    2. `channel` 域计数与 transport/traces/control/delivery 装配检查受 **M1-T4.4 延期门槛** 约束，在 T4.4 恢复验收前保持原样，不借结构清理删除渠道装配保护；
    3. C06 其余 `runtime_architecture_smoke` 委派／只读来源断言默认全部保留，在 **M2-T3/T4** 触及具体方法时逐条配对替换。

---

## 3. M0 `grpc_smoke` 28 项历史失败（`t22-failures.json`）归属与前置门槛裁定

依据 [M0 06-contracts.md](../m0/06-contracts.md#L93-L107) 与 [证据13](13-cross-package-contract-review.md#L49)，M0 基线记录的 `bins/zen-agent-service/tests/grpc_smoke.rs` 28 项历史 FAIL 均属于测试 fixture 前置条件或后续专项领域，不在 M2-T1 跨包门禁修改范围内（M2-T1 仅内聚了 `map_local_ecosystem_snapshot_for_test` 1项并验证通过 `grpc_maps_local_ecosystem_snapshot_without_client_side_truth`）。现正式裁定交接归属如下：

| 失败分类 | 数量 | 根因与 M2-T1 已验证模式 | 正式交接归属与验收门槛 |
|---|---:|---|---|
| `fenced_path_fixture` | 18 | service 将配置数据库路径升级为 fenced 目录，旧测试随后仍按普通单文件 SQLite 打开（SQLite code 526）。M2-T1 在 [证据09](09-operator-reader-protection.md) 与 [证据20](20-source-only-consumer-review.md) 已验证标准修复模式：复用已初始化 store 并注入 `with_in_memory_approved_handoffs_for_test()`，不放宽生产 fencing | 交接 **M2-T6（审批语义与安全恢复）／M2-T7（有证据的清理与出口）／M3-T4**；触及对应 RPC 或清理 fixture 时按受校验 fenced layout 或共享 store 初始化，严禁恢复无 fencing 连接 |
| `explicit_auth_config_fixture` | 6 | 旧 fixture 重写 `service.json` 未显式设置 `auth.mode`（生产要求显式选择 `team_enforced` 或 `local_dev_single_user`） | 交接 **M2-T7／M3-T5（HTTP 模式与鉴权回归）**；测试 fixture 须显式声明所测 `auth.mode` 与配套身份，保留缺失模式 fail-closed 拒绝 |
| `bridge_auth_precondition` | 1 | `channeld_feishu_callback_bridge_rejects_oversized_body_without_logging_payload` 因缺少桥接凭据返回 `Unauthenticated`，未到达 oversized 断言 | 受 **M1-T4.4 延期门槛** 约束并交接 **M2-T7**；须先提供受控桥接可信身份再验证 oversized 拒绝与零载荷日志，保持无凭据拒绝 |
| `no_verified_backend` | 1 | `grpc_approval_safety_and_remembered_approvals_smoke` 因 `sandbox.backend_unavailable` 返回 `Internal` | 交接 **M2-T6／M2-T7**；区分无后端 fail-closed 拒绝与已验证后端审批路径，保持无宿主执行回退 |
| `catalog_cardinality_freeze` | 1 | `grpc_session_diagnostics_returns_tool_catalog_metadata` 期望 `registered_tool_count=21`、实际为 `25` | 交接 **M2-T7**；按唯一目录项、配置允许的 descriptor 集与 `model_visible/availability` 关系建立契约断言，禁止仅将常量 21 改为 25 |
| `health_startup_unresolved` | 1 | `mcp_registry_apply_maps_redacted_cas_conflict` 的 gRPC 测试服务未在时限内就绪 | 交接 **M2-T7**；为测试启动 helper 补齐连接／RPC deadline 与 `server_task` 初始化错误传播，定位根因前保持未验证状态 |

---

## 4. `zen-agent-app` 编译警告（26 项 `dead_code`）登记与交接清单

M2-T1 删除无消费者测试导出与虚假 `dependency_count` 后，`cargo test -p zen-agent-app --lib --no-run` 显露的编译警告（`lib` 26 项、`lib test` 9 项）全部为此前仅被测试导出或丢弃计数读取的内部字段／函数。遵循“不新增虚假读取掩盖告警、不在 T1 越界删改生产结构”的约束，全量登记并归口如下：

| 序号 | 文件与行号 | 符号／字段 | 暴露原因 | 交接归属任务 |
|---:|---|---|---|---|
| 1 | `app/services/diagnostics.rs:44` | `DiagnosticsServiceDeps::extension_reader` | 证据09移除 `DiagnosticsService::dependency_count` 虚假计数后显露 | **M2-T3 / M2-T4**（服务依赖与装配审计） |
| 2 | `app/services/extensions.rs:300` | `ExtensionServiceDeps::sandbox_process_bridge` | 证据08移除 `ExtensionService::dependency_count` 后显露 | **M2-T3 / M2-T4**（扩展服务装配审计） |
| 3 | `app/services/readiness.rs:41-42` | `ReadinessServiceDeps::{workspace_root, session_tool_budget_limit}` | 证据09移除 `ReadinessService::dependency_count` 后显露 | **M2-T3 / M2-T4**（就绪服务装配审计） |
| 4 | `session/service.rs:182` | `SessionAppService::skill_attachment_policy_source` | 证据20移除未使用 `disable_skill_package_for_test` 后显露 | **M2-T3**（Session 域透传与职责拆分） |
| 5 | `app/services/model_loop_context.rs:132` | `run_bounded_frontier` | 证据19移除无消费者 `run_tool_loop_bounded_frontier_for_test` 根别名后显露 | **M2-T5 / M2-T7**（上下文编排与死代码清理） |
| 6 | `session/workflow/submit_prompt.rs:59` | `run_bounded_frontier` | 证据19移除无消费者 `run_submit_bounded_frontier_for_test` 根别名后显露 | **M2-T5 / M2-T7**（上下文编排与死代码清理） |
| 7 | `session/reduction/guard.rs:93` | `bridge_guard_state_to_llm_breaker` | 证据28迁回 `guard_disables_compaction_after_three_failures` 至 `#[cfg(test)]` 后显露（仅单测调用） | **M2-T5**（breaker 矩阵与公共编排） |
| 8 | `session/reduction/orchestrator.rs:121` | `NoopContextReductionOrchestrator` | 证据28迁回 `reduction_orchestrator_noop_*` 至 `#[cfg(test)]` 后显露（仅单测构造） | **M2-T5 / M2-T7**（reduction 编排清理） |
| 9 | `session/workflow/frontier_store_breaker.rs:11-12` | `FrontierStoreObservation::{Conflict, Rejected}` | 证据22迁回 breaker 纯单测后显露（非测试构建未构造这两个变体） | **M2-T5**（breaker 键、触发与恢复矩阵） |
| 10 | `session/workflow/llm_compaction_breaker.rs:18,147` | `LlmCompactionAttemptDisposition::as_str`、`run_planned_llm_compaction_attempt` | 证据27迁回 LLM compaction breaker 纯单测后显露 | **M2-T5 / M2-T7**（breaker 编排与死代码清理） |
| 11–20 | `session/workflow/replay_frames.rs:10,13,23,52,57,161,225,236,271,290,309` | `ReplayAtomicGroupKey`、`ReplayFrameSeed`、`ReplayFrameBuildResult`、`WorkingFrame`、`build_replay_frames` 及 6 个私有辅助函数（共11项告警） | 证据21迁回 `replay_frame_builder_smoke` 纯单测后显露（`replay_frames.rs` 当前仅被自身 `#[cfg(test)]` 调用） | **M2-T5 / M2-T7**（replay／上下文编排与死代码清理） |
| 21 | `session/workflow/semantic_fold/breaker.rs:12-15` | `SemanticBreakerObservation::{PolicyDenied, DuplicateCandidate, StoreFault}` | 证据22迁回 semantic breaker 纯单测后显露 | **M2-T5**（semantic breaker 矩阵与恢复） |
| 22 | `session/workflow/semantic_fold/preflight.rs:20,24` | `PreparedSemanticRequest::{route, estimated_input_units}` | 证据15迁回 semantic preflight 纯单测后显露 | **M2-T5**（上下文编排与 semantic fold） |
| 23 | `stewardship/workflow/schedules.rs:776` | `compute_next_due_after` | 证据29迁回 `recurrence_daily/weekly_next_due` 至 `#[cfg(test)]` 后显露（仅单测调用） | **M2-T3 / M2-T7**（stewardship 域清理） |

*(注：以上共覆盖 `zen-agent-app` 非测试构建全部 26 条 `dead_code` 警告，无任何未解释或新增的其它类别警告。)*

## 5. 结论与下一步

本批（批 C）已将 M0 259 项候选符号、剩余 `lib.rs` 测试导出、C01 13 处 `dependency_count`、`grpc_smoke` 28 项历史失败及 26 项 `dead_code` 编译警告全部建档并明确保留依据或交接归属，相关清单与摘要见 [inventory](retained-fixtures-handoff-inventory.json) 与 [manifest](retained-fixtures-handoff-manifest.json)。

下一步（批 D）：执行 M2-T1 最终出口核心验证（`zen-agent-app --lib` 全量单测、`runtime_architecture_smoke`、`app_smoke`、`tool_turn_loop_smoke` 及跨包门禁零漂移确认），汇总 M2-T1 出口关闭报告并更新版本台账（M2 父任务 `0/7` → `1/7`，开放 M2-T2/T3/T6/T7）。
