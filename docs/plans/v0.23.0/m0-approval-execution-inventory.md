# M0 审批迁移与执行链盘点（T1 Step 0 交付物）

日期：2026-11-11。实施分支：`v0.23-m0`（自 `master@24935bd`）。源码基线 `fb27835c75832d8325f618c0c9b7414c5a87aa27` + 文档提交 `24935bdc`。
状态：**T1 已完成**（盘点、fencing 重入测试、模块契约注释、迁移/恢复回归均实测通过）。

### T1 实测证据（2026-11-11）

| 命令 | 结果 |
| :--- | :--- |
| `cargo test -p zen-agent-adapters --test v0200_m3_approval_migration` | 6 passed（含新增 `fenced_runtime_store_is_idempotent_and_blocks_legacy_runtime_writes`） |
| `cargo test -p zen-agent-adapters --lib sqlite::approval_migration::tests` | 4 passed，含 `every_exact_marker_phase_resumes_without_changing_the_verified_backup` 十个中断点 |
| `cargo test -p zen-agent-adapters --test v0200_m6_atomic_scope_admission m3_upgrade_stales_authority_but_preserves_execution_prefix_and_is_idempotent` | 1 passed |
| `cargo test -p zen-agent-adapters --test v0201_memory_migration_smoke fenced_authority_migrates_actual_database_and_repeats` | 1 passed（既有 baseline，用于确认环境差异） |

环境说明（如实记录，不是测试跳过）：本机受限沙箱令牌无法执行 `copy_backup_permissions` 的 Windows DACL 复制（`os error 5`），既有测试 `fenced_authority_migrates_actual_database_and_repeats` 在受限模式下同样失败。上述测试因此在完全权限、`TEMP`/`TMP` 指向工作区内可写目录（`.dsh-tmp`）的条件下执行并如实通过；这属于运行环境限制，未修改任何生产代码或断言来绕过。symlink 测试 `rejects_symlinked_final_and_migration_artifacts_without_following` 在本机实际执行并通过，未跳过。

## 0. 盘点方法

计划给出的 `rg` 命令在本机 PATH 中不可用（`rg` 未被识别），改用 DSH 的等价内容检索（同一正则、同一路径范围）执行，命中数与文件行号均来自实际检索结果。对应查询：

| 计划命令 | 实际查询 | 命中 |
| :--- | :--- | :--- |
| `connect_v0200_fenced\|migrate_approval_authority_v0200\|scoped_approval_handoff` | 同正则，`crates bins` | 42 + 133 |
| `ApprovalRequestStorePort\|RememberedApprovalDecision\|remember_approval_decision\|find_remembered_approval_decision` | 同正则，`crates bins` | 102 |
| `request_policy_tool_approval\|resolve_scoped_approval_response\|dependency_count` | 同正则，`crates/zen-agent-app/src` | 41 |
| `readonly_git\|brokered_output\|m6_approval_count\|for_p4_m4` | 同正则，`crates bins` | 335（截断于 250 显示，完整结果在工具输出） |

## 1. 启动迁移与连接 Fencing（保留，禁止误删）

`migrate_approval_authority_v0200` 是**运行期启动路径**，不是死代码：

| 入口 | 位置 | 作用 |
| :--- | :--- | :--- |
| `SqliteRuntimeStateStore::connect_v0200_fenced` | `crates/zen-agent-adapters/src/sqlite/mod.rs:91` | 先迁移/fencing，再建 authority、执行 memory reliability 迁移、`apply_schema` |
| `SqliteApprovalAuthorityStore::connect_v0200_fenced` | `crates/zen-agent-adapters/src/sqlite/approval_authority_store.rs:63` | authority 自身连接与 epoch 校验 |
| mobile 服务连接 | `bins/zen-agent-service/src/mobile.rs:446` | 产品启动 |
| gRPC 服务连接 | `bins/zen-agent-service/src/grpc.rs:799` | 产品启动 |
| 兼容性源码断言 | `bins/zen-agent-service/tests/v0200_m5_sandbox_composition_smoke.rs:19` | 断言启动源码含该调用 |

因此 M0 期间 `approval_migration.rs` 与 `connect_v0200_fenced` 保持原样；T1 Step 3 只补充模块级 CONTRACT 注释。

## 2. Legacy `ApprovalRequestStorePort` 运行期读写清单

| 入口/调用者 | 表 | 运行期读写 | 替代责任 | 处置 | 现有测试 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `TaskService::request_policy_tool_approval`（`app/services/task.rs:3446`；调用者 `app/services/tool.rs:1822`） | `approval_requests`、`remembered_approval_decisions` | 读 remembered；经 Legacy 端口建 PENDING | `PolicyToolApprovalHandoff`（Once，绑定 `policy_tool_bindings`） | T3 迁移 | `tool_approval_runtime_smoke` |
| `TaskService` 响应审批路径（`app/services/task.rs:561-601`） | `approval_requests`、`remembered_approval_decisions` | `resolve_pending_approval` CAS；`remember_for_profile` 时写 remembered | `decide_scoped_request` + 原子 Once claim；remember 不再写 grant | T3 迁移 | `tool_approval_runtime_smoke`、`approval_expiry_fail_closed_smoke` |
| `TaskService::resolve_scoped_approval_response`（`app/services/task.rs:645`，调用点 `:438`） | scoped authority 表 | 读/决策 scoped 请求（process/output/document） | 保留原边界 | T3 扩充分派分支 | `v0200_m6_scoped_approval_handoff` |
| `TaskService` MCP 消费（`app/services/task.rs:511`） | `approval_requests` | `consume_mcp_approval_if_pending` 原子消费 | scoped 单轨 Once 消费 | T3 退役运行期第二授权源 | `v0200_m3_sqlite_authority`、`sqlite_tool_approval_runtime_smoke` |
| `ToolService` MCP 消费（`app/services/tool.rs:3987`） | `approval_requests` | 同上 | 同上 | T3 退役 | 同上 |
| 审批到期清扫（`bins/zen-agent-service/src/approval_expiry.rs:90`） | `approval_requests` | `list_expired_pending_approvals` + resolve | `list_expired_scoped_requests`（含 policy binding） | T3 迁移 | `approval_expiry_fail_closed_smoke` |
| gRPC 查询 remembered（`bins/zen-agent-service/src/grpc.rs:4547`） | `remembered_approval_decisions` | 只读快照列表 | `LegacyApprovalHistoryReader` 历史读取 | T3 保留只读 | `grpc_smoke` |
| CLI/TUI/客户端（`crates/zen-agent-client/src/approval.rs:127`） | — | 只读快照 | 同上 | 不新增写路径 | client 映射测试 |
| `TaskServiceDeps::approvals`（`app/services/task.rs:88`）、`SessionServiceDeps::approvals`（`services/session.rs:50`）、`ToolServiceDeps::approval_requests`（`services/tool.rs:116`）、`RuntimeServices::approvals`（`composition.rs:452`） | — | 注入 Legacy 端口 | 改为只注入只读历史 reader + 统一 authority | T3 装配迁移 | `runtime_architecture_smoke` |
| 显式 `approval:` 提示 | `approval_requests` | 建 PENDING、响应、到期 | scoped Once（`approval.prompt`，无 binding） | T3 改造 | `approval_expiry_fail_closed_smoke` |
| 计划任务审批 | `approval_requests` | 建/响应 | scoped Once | T3 改造 | `tool_approval_runtime_smoke` |

Legacy adapter 的写方法在 epoch 激活后统一返回 `approval.legacy_authority_inactive`（`adapters/src/sqlite/approval_request_store.rs:22,112,219,310`），只读历史查询保留（`:91-92` 注释）。该 fencing 是 T1 Step 1 的刻画对象。

## 3. 保留边界：v0.20 scoped 审批（process/output/document）

`ScopedApprovalHandoff`（`crates/zen-agent-app/src/app/scoped_approval_handoff.rs`）是 process、brokered output、document continuation 的现役单轨，T3 只在其旁增加 policy tool 绑定，不替换：

| 边界 | 入口 | 说明 |
| :--- | :--- | :--- |
| process | `tool.rs:456,539,627,715`（admit_*） | typed admission + `begin_execution_intent` |
| brokered output | `task.rs:1219`、`document_delivery` | `prepare/resume/apply/discard_brokered_output` |
| document | `document_delivery/backend.rs:67`、`execution.rs:432` | document continuation |
| 装配 | `runtime_builder.rs:927`、`composition.rs:636,677,847` | 共享 `Arc<dyn ApprovalAuthorityStorePort>` |

依赖计数保留要求：`composition.rs:971` 调用 `ToolService::dependency_count()`（`tool.rs:170`，当前返回 23）；T2 拆分不得改动签名与值，也不得用架构快照掩盖。

## 4. 支持基线矩阵

| 基线 | fixture/已有证据 | 必验结果 | 现状 |
| :--- | :--- | :--- | :--- |
| 新安装 | 不存在的 configured path（`v0200_m3_approval_migration.rs::missing_source_creates_fresh_fenced_store_without_migration_artifacts`） | 生成 fenced 目录与 epoch，拒绝 Legacy 新授权 | 已有测试，T1 Step 4 复跑 |
| v0.19.2 Legacy | `crates/zen-agent-adapters/tests/fixtures/v0192-approval-store.sql`（2 条 remembered、2 条 approval） | 字节相同备份；2 条 remembered 转 `legacy_remembered_approval_audit_v1`、`approval_grants_v1`=0；2 条旧审批 `DENIED/v0200_legacy_inactive` | 已有测试断言 (remembered, audit, grants)=(0,2,0)、(history)=2 |
| v0.20 M3 authority | `v0200_m6_atomic_scope_admission.rs::m3_upgrade_stales_authority_but_preserves_execution_prefix_and_is_idempotent` | 旧 authority 失效、执行历史前缀保留、重入/中断不扩大权限 | 已有测试，T1 Step 4 复跑 |
| 当前 fenced 基线 | 当前 schema/epoch + process/output/document scoped 数据 | 不重复迁移、不丢历史；T3 新表迁移不破坏已有审批 | T1 新增重入测试 + T3 原子性测试 |

未知 epoch、损坏 schema、布局冲突或备份散列不符的拒绝路径已由 `malformed_legacy_authority_aborts_before_source_rename`、`rerun_is_idempotent_but_layout_collisions_are_refused` 覆盖。

## 5. 持久数据计数基线

| 数据 | v0.19.2 fixture 迁移后 | 说明 |
| :--- | :--- | :--- |
| `approval_requests` | 2（均为 DENIED） | 历史只读 |
| `remembered_approval_decisions` | 0 | 不再承载授权 |
| `legacy_remembered_approval_audit_v1` | 2 | 迁移审计 |
| `approval_grants_v1` | 0 | 迁移不生成 grant |
| `scoped_approval_requests_v1` | 由运行时创建 | T3 复用 |
| `policy_tool_bindings` | 不存在 | T3 新增 |

`remembered_approval_decisions`/`approval_grants_v1` 的存在只为历史与迁移兼容；运行期新授权一律进入 `ApprovalAuthorityStorePort`。

## 6. T2/T3 交接结论

1. T2 只做职责拆分：`dependency_count()` 值 23、`ToolRuntime`/`ToolDiagnosticsReader`/`ReadinessToolReader` 签名、live epoch 源码定位测试（`include_str!`）必须保留。
2. T3 的创建/决策/消费/续跑统一走 `ApprovalAuthorityStorePort`；Legacy 只保留迁移、fencing、历史读取与显式 Legacy fixture 测试入口。
3. 本清单在 T3 Step 9 前逐条勾选实际迁移结果；未迁移条目不得以“改名”或“默认不调用”冒充退役。
