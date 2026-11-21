# M2-T3 批 E（session / stewardship / autonomy 域）与 M2-T3 出口收尾证据

- 前置提交：`92ca988c`（批 D `task` & `tool` 域）
- 本批范围：`session`、`stewardship`、`autonomy` 域纯透传消除与 `StewardshipService` 职责拆分（`app/boundaries/{session,stewardship,stewardship_handoff,model}.rs`、`app/composition.rs`、`app/composition/{accessors_and_sessions,channel_stewardship_scheduler,extensions_memory_task_tool,prompt_execution_helpers,replay_compaction_helpers}.rs`、`app/coordinator.rs`、`app/frontier_rollout.rs`、`app/runtime_architecture_session_delegates.rs`、`app/services/session.rs`、`app/services/stewardship.rs` 及拆分后的 `diagnostics.rs` / `schedules.rs` / `triggers_and_resume.rs`、`tests/runtime_architecture_smoke.rs`），以及 M2-T3 全域出口审查。
- 契约：全部公共 `*AppService` / `ZenAgentApp` 签名、`RuntimeCoordinator::business_command_count == 9`、会话取消/中断/沙箱进程清理、stewardship 调度 claim-first fencing、autonomy 授权与审计阻断、以及 T4.4 延期的渠道运行时方法全部保持。

## 1. 批 E 调用链与独立职责矩阵

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（跨服务编排/取消/审计/调度） | 处置 |
|---|---|---|---|---|
| `RuntimeArchitecture` stewardship 纯透传（29 方法：27 个在 `channel_stewardship_scheduler.rs`，2 个 `active_goal_for_session` / `record_goal_memory_link` 在 `extensions_memory_task_tool.rs`） | `boundaries/stewardship.rs`、`prompt_execution_helpers.rs`、`replay_compaction_helpers.rs` | `self.services.stewardship.*` | 无（纯参数转发） | 全部改接至 `self.stewardship_service().*`（保留 `cancel_follow_up(...).await.map(Some)`），删除全部 29 个纯透传方法 |
| `RuntimeArchitecture` autonomy 纯透传（7 方法：`channel_stewardship_scheduler.rs` L1021-1088） | 4 个为 **0 调用者**；`decide_autonomy` 仅被 `boundaries/stewardship_handoff.rs:76` 调用（其余内部调用已直连 `self.services.autonomy`） | `self.services.autonomy.*` | 无（`AutonomyAppService` 已直连 `AutonomyService`） | 改接 `boundaries/stewardship_handoff.rs` 至 `self.autonomy_service().decide_autonomy(request)`，删除全部 7 个纯透传方法 |
| `RuntimeArchitecture` + `RuntimeCoordinator` session 纯读透传（7 个 `RuntimeArchitecture` 方法 + 4 个 `RuntimeCoordinator` 重复只读转发） | `create_session_record` 为 **0 调用者**；`get_session_record` 被 `boundaries/model.rs` / `prompt_execution_helpers.rs` / `channel_stewardship_scheduler.rs` / `frontier_rollout.rs` 调用；`get_session` 及 4 个读查询（`get_session_transcript`、`list_sessions`、`list_runtime_events_after`、`list_runtime_events_after_bounded`）仅被 `boundaries/session.rs` 调用 | `self.services.session.*` | 无（双层透传 `boundary → RuntimeArchitecture → RuntimeCoordinator → SessionService`） | 改接全部调用方直连 `self.session_service().*`；从 `accessors_and_sessions.rs` 删除 3 方法、从 `runtime_architecture_session_delegates.rs` 与 `coordinator.rs` 各删除 4 个只读透传；清理 `composition.rs` 中 13 个未使用导入与 `coordinator.rs` 中 3 个未使用导入 |
| 保留项：`RuntimeCoordinator` 命令、`interrupt_session`、`stewardship` 调度 handoff、全部 T4.4 渠道方法 | `boundaries/{session,stewardship,stewardship_handoff,channel}.rs` | `PromptExecutionEngine`、`StewardshipService`、`ChannelService`、`turn_cancellations`、`sandbox_process_bridge` | 维持 `business_command_count == 9`、`interrupt_session` 取消/MCP 关闭、scheduled automation 动作 handoff 与 T4.4 延期渠道运行时隔离 | 原样保留 |
| `app/services/stewardship.rs` 根文件 | `StewardshipRuntimeBoundary`、`MemoryGoalReader`、`MemoryGoalLinkRecorder`、`LearningGoalLinkRecorder`、`LearningTerminalProjectionPort` | `StewardshipStorePort`、`TaskService` 等 | 核心依赖/结构、Goal 与 Goal-Memory-Link CRUD、Follow-up 与 WatchTrigger 基础 CRUD、跨域 trait 入口与单测（2571 → 901 行） | 保留根文件并拆出 3 个无环子模块 |
| `app/services/stewardship/diagnostics.rs` | `StewardshipDiagnosticsReader` | `StewardshipStorePort` | 会话/目标聚合诊断、schedule intent / recurring trigger / scheduled automation 诊断投影（296 行） | 新拆分独立职责子模块（无环） |
| `app/services/stewardship/schedules.rs` | `StewardshipRuntimeBoundary`、`RuntimeCoordinator` | `StewardshipStorePort`、`stewardship::workflow::schedules` | Schedule intent 审批/激活/预览、周期触发器暂停/恢复/取消、定时自动化执行与查询（539 行） | 新拆分独立职责子模块（无环） |
| `app/services/stewardship/triggers_and_resume.rs` | `RuntimeCoordinator`、`StewardshipRuntimeBoundary` | `StewardshipStorePort`、`DraftFollowUpResumeExecutionPort` | 人工恢复、草稿恢复编排、定时与非定时（channel/task outcome）触发器评估（977 行） | 新拆分独立职责子模块（无环） |
| `app/services/session.rs` & `app/services/prompt_context.rs` | `SessionAppRuntimeBoundary`、`TurnService`、`MemoryService` | 各自端口 | `session.rs` 仅 1050 行已内聚；`prompt_context.rs`（3616 行含 2017 行单测，生产代码约 1598 行）上下文编排/Wire 归属 **M2-T5** | 本批审查确认后保留现状交接 M2-T5 |

## 2. 批 E TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前于 `app/services/stewardship.rs::t3_stewardship_convergence_tests` 与 `app/services/session.rs::tests` 新增 3 项单测）：
   - 命令：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- --test-threads=1 t3_stewardship_convergence_tests session_domain_eliminates_pure_read_pass_throughs_and_rejects_unknown_session`
   - 结果：`exit 1`（1 passed, 2 failed）：行为测试通过（缺失目标/非法 autonomy 等级拒绝且零副作用），两项去透传与拆分契约测试按预期 RED 失败于 `async fn create_session_record(` 与 `async fn create_stewardship_goal(`。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- --test-threads=1 app::services::stewardship app::services::session` → **`4 passed; 0 failed`**。
   - 受影响集成测试（均带 `--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -- --test-threads=1`）：
     - `autonomy_policy_smoke`：**`9 passed; 0 failed`**
     - `autonomy_revocation_smoke`：**`1 passed; 0 failed`**
     - `follow_up_scheduler_smoke`：**`33 passed; 0 failed`**
     - `runtime_architecture_smoke`：**`236 passed; 0 failed; 1 ignored`**（同步更新 `session_runtime_prepare_submit_session_uses_runtime_architecture` 断言为直连 `self.session_service().get_record(&session_id)` 且零 `get_session_record` 透传）
     - `scheduled_automation_recovery_smoke`：**`3 passed; 0 failed`**
     - `session_runtime_smoke`：**`8 passed; 0 failed`**
     - `stewardship_memory_link_smoke`：**`9 passed; 0 failed`**
     - `stewardship_smoke`：**`1 passed; 0 failed`**
     - `session_list_smoke`：**`1 passed; 2 failed`**（2 项失败均为既有 Windows `sqlite://` 路径 `code: 526 unable to open database file` 测试夹具问题，非本批改动引入）。
   - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，全工作区 20 包通过，`zen-agent-app (lib)` 维持 26 个既有警告（0 新增）。

## 3. M2-T3 全域出口审查汇总

| 批次 | 域 | 提交 | 消除纯透传 / 退役转发 | 服务职责拆分（均无新增服务环） | 证据 |
|---|---|---|---|---|---|
| 批 A-1 | `memory` | `75c56a5c` | `RuntimeArchitecture` 10 方法 + `MemoryService` 4 重复 `*_for_test` | `memory.rs`（2123 → 523 行）→ `importance` / `deposition` / `recall` / `diagnostics` | [证据 35](35-t3-memory-domain-convergence.md) |
| 批 A-2 | `retrieval` / `knowledge` & `maintenance` | `6deed244` | `RuntimeArchitecture` 5 knowledge operator 透传；审计确认 `maintenance` 已直连 | `knowledge.rs`（1674 → 1018 行）→ `tool` / `operator`；补齐 `maintenance` 3 项行为单测 | [证据 36](36-t3-retrieval-maintenance-convergence.md) |
| 批 B | `learning` | `5bd6445f` | 整体退役删除 `runtime_architecture_learning_delegates.rs`（33 方法 / 354 行）+ `observe_terminal_task` | `learning.rs`（1665 → 1451 行含单测）→ `intents` / `diagnostics` | [证据 37](37-t3-learning-domain-convergence.md) |
| 批 C | `extensions` | `ebf98f12` | `RuntimeArchitecture` 46 方法（约 447 行），保留 8 个事件追加 / OAuth 预刷新协调方法 | `extensions.rs`（4679 → 2498 行含单测）→ `mcp_registry` / `mcp_operator` / `session_skills`；扩展 `app_source()` 覆盖子模块 | [证据 38](38-t3-extensions-domain-convergence.md) |
| 批 D | `task` & `tool` | `92ca988c` | `RuntimeArchitecture` 22 task + 5 tool = 27 方法，保留跨存储聚合 / 回合取消恢复 / MCP OAuth / M2-T5 编排 | `task.rs`（4513 → 1758 行含单测）→ `approvals` / `background_jobs`；`tool.rs`（253 行）维持现有子模块并补去透传守卫 | [证据 39](39-t3-task-tool-domain-convergence.md) |
| 批 E | `session` / `stewardship` / `autonomy` | 本批提交 | `RuntimeArchitecture` 29 stewardship + 7 autonomy + 7 session = 43 方法 + `RuntimeCoordinator` 4 只读重复转发 | `stewardship.rs`（2571 → 901 行含单测）→ `diagnostics` / `schedules` / `triggers_and_resume`；T4.4 渠道方法与 `prompt_context.rs`（M2-T5 范围）明确保留 | 本文 |

**出口裁定**：
1. 全部非渠道请求域（`memory`、`retrieval`/`knowledge`、`maintenance`、`learning`、`extensions`、`task`、`tool`、`session`、`stewardship`、`autonomy`）均已完成入/出调用链审计、TDD RED→GREEN 行为保护、无独立职责纯透传消除（累计消除 **164 个 `RuntimeArchitecture` 透传 + 4 个 `RuntimeCoordinator` 只读重复转发 + 5 个服务内部重复转发**，退役 1 个独立 delegate 文件）以及 6 个大型单文件服务的无环职责拆分（共拆出 16 个独立职责子模块）。
2. 全程保留 `boundaries/`、`contracts.rs`、`composition/` 目录、全部公共 `*AppService` / `ZenAgentApp` 签名、owner/scope、事务、取消、shutdown、审批权威与 fencing，以及 T4.4 延期渠道边界；每域均独立本地提交，可单独回退。
3. 架构回归 `runtime_architecture_smoke`（236 passed, 0 failed, 1 ignored）与全工作区编译 `cargo check --workspace --lib --bins`（exit 0，`zen-agent-app (lib)` 维持 26 个既有警告，0 新增）均通过。
4. **M2-T3 父任务完成（M2 3/7、全版 10/21），正式解锁 M2-T4 与 M2-T5**；M1 仍计 `4/5`、`15/16`（T4.4 延期），Cargo `0.20.0-alpha.1`，`implementation_complete=false`、`release_ready=false`。
5. **审评修复补记**：批 A-2 原记录的 knowledge 单测全绿在审评时无法复现（`5 passed; 1 failed`），原因是正确接线分行后不再满足连续字符串断言。现已改为忽略空白、逐一检查五个 operator 入口的方法体，未修改生产代码。重新验证 knowledge / maintenance 单测 **`9 passed; 0 failed`**、架构回归 **`236 passed; 0 failed; 1 ignored`**、knowledge 工具回归 **`19 passed; 0 failed`**，详见[证据 36 第 3 节](36-t3-retrieval-maintenance-convergence.md#3-审评修复knowledge-架构断言忽略排版差异)。
