# M2-T3 批 D：task 与 tool 域纯透传消除与职责拆分证据

- 前置提交：`ebf98f12`（批 C `extensions` 域）
- 范围：`task` 与 `tool` 域（`app/composition/accessors_and_sessions.rs`、`app/composition/extensions_memory_task_tool.rs`、`app/composition.rs`、`app/composition/{channel_stewardship_scheduler,prompt_execution_helpers,replay_compaction_helpers}.rs`、`app/runtime_architecture_session_delegates.rs`、`app/boundaries/{task,tool,model}.rs`、`app/runtime.rs`、`app/services/task.rs` 及拆分后的 `approvals.rs` / `background_jobs.rs`、`app/services/tool/tests.rs`、`tests/{runtime_architecture_smoke,v0200_m6_scoped_approval_handoff}.rs`）
- 契约：公共 `TaskAppService` / `ZenAgentApp::{task,list_registered_tools,list_visible_tools_for_model,list_tool_registry_conflicts}` 签名、owner/scope 校验、审批权威/过期 fail-closed 语义、回合取消恢复与 MCP OAuth 预刷新全部保持。

## 1. 调用链与独立职责矩阵

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（跨存储聚合/回合取消恢复/MCP OAuth预刷新/M2-T5执行编排） | 处置 |
|---|---|---|---|---|
| `TaskAppService` (`task/service.rs`) / `ZenAgentApp` 工具查询入口 (`app/runtime.rs`) | gRPC、CLI、HTTP、集成测试 | `TaskAppRuntimePort`、`ToolService` | 公开边界 Facade（零泛型，维持全部公共签名） | 保留全部公共签名；`app/runtime.rs` 3 个工具查询改为直连 `tool_service()` |
| `RuntimeArchitecture` task 纯透传（22 方法：3 个在 `runtime_architecture_session_delegates.rs`，19 个在 `extensions_memory_task_tool.rs`） | `boundaries/{task,tool,model}.rs`、`prompt_execution_helpers.rs`、`extensions_memory_task_tool.rs::inspect_task` | `self.services.task.*` | 无（纯参数转发，无跨服务状态协调） | 全部改接至 `self.task_service().*`（`create_submit_prompt_task` 直连 `TaskCommands::create_prompt_task(self.task_service(), ...)`），删除全部 22 个纯透传方法 |
| `RuntimeArchitecture` tool 纯透传（5 方法：`list_registered_tools`、`list_visible_tools_for_model`、`resolve_visible_tools_for_prompt_mode`、`list_tool_registry_conflicts`、`list_task_tool_calls`） | `app/runtime.rs`、`boundaries/task.rs`、`channel_stewardship_scheduler.rs`、`replay_compaction_helpers.rs`（其中 `resolve_visible_tools_for_prompt_mode` 为 **0 调用者**） | `self.services.tool.*` | 无（纯参数转发） | 新增 `RuntimeArchitecture::tool_service()`，所有调用方直连 `tool_service()`，删除全部 5 个纯透传方法及 `composition.rs` 中 9 个不再使用的顶层导入 |
| `RuntimeArchitecture` task/tool 真实协调与受保护方法 | `boundaries/{task,tool,model}.rs`、`DiagnosticsAppService` | 跨服务组合（`task` + `tool` + `session` + `turn_cancellations` + `mcp_authorization` + `diagnostics` + `prompt_execution`） | `inspect_task`（跨存储诊断聚合）、`resolve_approval_response`（回合取消上下文恢复与失败回滚）、`execute_tool_runtime_call` / `execute_approved_tool_runtime_call`（MCP OAuth 预刷新）、`inspect_tool_diagnostics*`（经 `DiagnosticsService` 路由）、`transition_task_record` 与 `PromptExecutionEngine` 编排接口（M2-T5 范围） | 保留在 `RuntimeArchitecture`（`inspect_task` 内部改为直连 `task_service()` / `tool_service()`） |
| `app/services/task.rs` 根文件 | `TaskAppRuntimePort`、`TaskCommands`、`TaskDiagnosticsReader`、`LearningTaskReader`、`ChannelTaskReader` | `TaskStorePort`、`TaskEventStorePort`、`RuntimeEventJournal` | 核心依赖/结构、任务与事件查询、任务/回合取消收敛、状态迁移与快照构建、核心 trait 入口（4513 → 1758 行，含约 920 行单测） | 保留根文件并拆出 2 个无环子模块 |
| `app/services/task/approvals.rs` | `TaskAppRuntimePort`、`ApprovedToolContinuationRuntimePort`、`ApprovalCommands`、`RuntimeArchitecture::resolve_approval_response` | `ScopedApprovalHandoff`、`PolicyToolApprovalHandoff`、`LegacyApprovalHistoryReader` | 审批回合绑定、策略声明对账、审批决策摘要/查询/记忆、分级与遗留审批裁决、待审批过期与 fail-closed 对账、续跑准备与拒绝终结（1665 行） | 新拆分独立职责子模块（无环） |
| `app/services/task/background_jobs.rs` | `TaskAppRuntimePort`、`BackgroundSchedulerRunner`、`boundaries/model.rs` | `BackgroundJobStorePort`、`MemoryDepositionStorePort`、`LearningIntentStorePort` | 后台作业查询、到期调度 tick、后台 prompt 登记、抢占执行与失败落盘、memory archivist 阈值/作业执行（1197 行） | 新拆分独立职责子模块（无环） |
| `app/services/tool.rs` 及现有子模块 | `ZenAgentApp`、`RuntimeArchitecture`、`ToolRuntime` | `catalog_resolver.rs`、`admission_gate.rs`、`diagnostics_reader.rs`、`container_dispatcher/*` | 已有清晰职责拆分（根文件 253 行，各子模块均受 `tool_service_modules_stay_under_line_budget` 行数预算约束） | 保持现有子模块结构，补充去透传契约测试 |
| `tests/{runtime_architecture_smoke,v0200_m6_scoped_approval_handoff}.rs` | 架构与审批安全守卫 | `app_source()` 及 `background_prompt_registration_runtime_method_is_only_an_architecture_adapter` | 扩展 `v0200_m6_scoped_approval_handoff::app_source` 聚合 `src/app/services/task/*.rs` 覆盖正负向审批守卫；同步 `background_prompt_registration` 断言为 `boundaries/model.rs` 直连 `self.task_service().register_background_prompt(...)` 且零 `RuntimeArchitecture` 透传 | 增强子模块级架构与审批契约守卫 |

## 2. TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前在 `app/services/task.rs::t3_task_convergence_tests` 与 `app/services/tool/tests.rs` 新增 3 项测试）：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib t3_task_convergence_tests -- --test-threads=1` → `exit 1`（1 passed, 1 failed）：行为测试通过（非法 task_id / 未知取消错误传播且零落盘、未知审批查询无副作用、工具目录查询正常），契约测试按预期 RED 失败于 `async fn list_session_tasks(`。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib tool_domain_eliminates_runtime_architecture_pass_throughs_and_direct_wires_runtime -- --test-threads=1` → `exit 1`（0 passed, 1 failed），按预期 RED 失败于 `async fn list_registered_tools(`。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- --test-threads=1 app::services::task tool_domain_eliminates_runtime_architecture_pass_throughs_and_direct_wires_runtime tool_service_modules_stay_under_line_budget` → **`12 passed; 0 failed`**（含 `app::services::task` 全部 10 项与 2 项 tool 契约/行数预算单测；另全跑 `app::services::tool::tests` 为 8 passed / 1 failed，唯一失败 `workspace_binding_dispatch_revalidates_canonical_containment` 为 Windows 沙箱禁止创建 NTFS junction 的既有环境限制）。
   - 受影响集成测试（均带 `--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -- --test-threads=1`）：
     - `approval_expiry_fail_closed_smoke`：**`2 passed; 0 failed`**
     - `background_job_runtime_smoke`：**`17 passed; 0 failed`**
     - `runtime_architecture_smoke`：**`236 passed; 0 failed; 1 ignored`**
     - `task_control_runtime_smoke`：**`3 passed; 0 failed`**
     - `task_runtime_smoke`：**`18 passed; 0 failed`**
     - `v0200_m6_scoped_approval_handoff`：**`4 passed; 0 failed`**
     - `visible_tool_contract_smoke`：**`7 passed; 0 failed`**
     - `tool_registry_runtime_smoke`：**`20 passed; 16 failed`**（失败的 16 项均为既有基线测试夹具问题：15 项 `no such table: approval_authority_metadata_v1` 为旧内存库夹具缺表，1 项 `remote_catalog_entries_and_staged_proposals_are_not_model_visible_tools` 为 Windows `ensure_no_live_sidecars` `os error 32` 共享冲突；非本批改动引入）。
   - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，全工作区 20 包通过，`zen-agent-app (lib)` 维持 26 个既有警告（0 新增）。
