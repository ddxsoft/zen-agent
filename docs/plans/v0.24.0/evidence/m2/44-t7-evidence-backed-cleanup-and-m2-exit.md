# M2-T7：有证据的清理及 M2 阶段出口审查

- **日期**：2026-11-21
- **父任务**：`M2-T7`（按证据清理占位、fixture 与退役分支，对应设计决策 `RD02`）及 **M2 阶段出口审查（M2-T1 至 M2-T7）**
- **前置提交**：`a478ef62`（M2-T6 完成基线）；M2-T7 Batch A 提交 `735f0e61`
- **环境与构建参数**：Windows 10 x64 / Rust 1.99.1，`--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`，`-- --test-threads=1`

---

## 1. M2-T7 逐项候选审计与处置表（基于 M0 `02-consumers.md` 与 `t12-marker-inventory.json`）

| 候选 ID / 对象 | 生产 / 测试 / Feature 消费者复查 | 处置决定 | 证据与保留/替代职责 |
|---|---|---|---|
| **C01**：`bins/zen-agent-cli/src/args/` 17 个文件（`approval`、`autonomy`、`channels`、`core`、`diagnostics`、`extensions`、`knowledge`、`mcp`、`memory`、`profile`、`provider`、`registry`、`scheduler`、`session`、`sources`、`stewardship`、`task`） | 全量扫描 `code_lines = 0`（每文件仅 4 行注释），仅在 `args/mod.rs` 存在空 `mod <x>;` 声明，无任何生产/测试/feature 引用 | **已退役（Batch A：`735f0e61`）** | 先在 `cli_dispatch_boundary_smoke` 增加 `args_commands_and_dispatch_contain_no_comment_only_placeholders_and_keep_active_entries`（RED 捕获全部 31 文件）再删除并清理 `mod` 声明；保留全部 9 个活跃 `args/` 文件 |
| **C02**：`bins/zen-agent-cli/src/commands/` 11 个纯注释文件（`approval`、`autonomy`、`core`、`diagnostics`、`extensions`、`memory`、`profile`、`provider`、`registry`、`sources`、`stewardship`） | 全量扫描 `code_lines = 0`（每文件仅 1 行注释），无任何导出/消费者 | **已退役（Batch A：`735f0e61`）** | 同上；完整保留 `commands/channels.rs`（12 行）、`commands/mcp.rs`（6 行）、`commands/scheduler.rs`（6 行）等活跃重导出及 `lib.rs` `pub use commands::` 兼容表面 |
| **C03**：`bins/zen-agent-cli/src/dispatch/{core,extensions,registry}.rs`（3 文件） | 全量扫描 `code_lines = 0`（每文件仅 1 行注释），无任何消费者 | **已退役（Batch A：`735f0e61`）** | 同上；完整保留 `dispatch/channels.rs`（272 行，C04）、`dispatch/stewardship.rs`（142 行，C05）及全部其余 24 个活跃分发器 |
| **Constrained Process Fixture 耦合**（`crates/zen-agent-app/src/app/constrained_process_descriptor.rs`、`app/mod.rs`、`lib.rs`、`tests/v0200_m6_constrained_process_reuse.rs`） | `ConstrainedProcessDescriptorForTest` 与 `ConstrainedProcessBuildContextForTest` 全仓仅被 `tests/v0200_m6_constrained_process_reuse.rs` 消费；跨包测试 `zen-agent-service/tests/v0200_m6_{fixture_host,product_approval_live}.rs` 与 `v0200_m6_fixture_registration.rs` 仅依赖 `#[doc(hidden)] ConstrainedProcessDescriptorRegistrationForTest` 与 `constrained_process_tool_spec_for_test` | **已收敛（Batch B）** | 3 项纯单测原样迁入 `constrained_process_descriptor.rs::tests` 并删除外部包装测试文件；`app::constrained_process_descriptor` 由 `pub mod` 收紧为 `pub(crate) mod`；移除 2 项多余根导出及 1 个死方法 `descriptor_id(&self)`；默认目录零暴露由 `default_catalog_does_not_advertise_the_alpha_count_tool` 与新增 `constrained_process_descriptor_stays_internal_and_shrinks_public_test_exports` 守护 |
| **Tool 进程/技能路由源码契约**（`v0200_m6_process_product_handoff.rs`、`tool_turn_loop_smoke.rs`） | 自 M2-T3 拆分 `tool.rs` 为 `tool/admission_gate.rs` 与 `tool/container_dispatcher/{mod,process,special_tools}.rs` 后，原源码文本断言仍只读单文件 `tool.rs` | **已同步（Batch B）** | 保持全部安全断言（`execute_scoped_process_continuation` 仅走类型化桥接、`native.shell.run` 先于旧策略且无授权拒绝、`skill.recommend`/`skill.preview` 先于外部执行器并拒绝未知字段）不变，指向拆分后的真实归属模块 |
| **C12**：`bins/zen-agent-service/src/http.rs`（`serve_feishu_callback_http_with_listener_shutdown`） | 仅 `bins/zen-agent-service/tests/feishu_callback_http_smoke.rs:365` 调用，属飞书渠道回调测试监听器 | **有证据保留（受 T4.4 门槛约束）** | **M1-T4.4 仍按用户决定延期**；遵循 M2 计划“http/渠道相关项未满足 T4.4 时记录保留，不以清理绕过延期门槛”，待 T4.4 Linux/Team 现场验收闭合后再评估与 TeamIngress 合并/退役 |
| **C07**：`filesystem_broker`（`crates/zen-agent-adapters/src/filesystem_broker/`） | 活跃生产消费者：`app/runtime_builder.rs`、`app/document_delivery/backend.rs`、`adapters/document_delivery/bundle.rs` | **活跃保留** | 承担文档交付与受控输出的路径/符号链接/硬链接/权限安全与 fail-closed 边界（无已验证后端时返回 `sandbox.backend_unavailable`，绝不回退宿主） |
| **C08**：`approval_migration.rs`（`crates/zen-agent-adapters/src/sqlite/approval_migration.rs`） | 活跃生产消费者：`sqlite/mod.rs` 启动迁移、`approval_authority_store.rs`、`local_session_ownership.rs`、`team_open_gate.rs` | **活跃保留** | 承担 fresh/legacy/fenced/中断库启动、升级隔离与备份恢复，已由 M2-T6 `magic_fields_and_in_memory_continuation_are_retired_while_approval_migration_stays_active` 显式守护 |
| **C09**：本地 Skill/Plugin 执行器（`crates/zen-agent-adapters/src/tools/local_*_executable_tool_executor.rs`） | `execute_tool` 均显式返回 `Err(anyhow!("sandbox.backend_unavailable"))`，零宿主回退 | **活跃保留** | 实测 `local_plugin_executable_tool_executor_smoke`（5/5）与 `local_skill_executable_tool_executor_smoke`（5/5）全绿 |

---

## 2. M2-T7 TDD RED → GREEN 与验证结果

### 2.1 RED 阶段记录

1. **Batch A RED**：在 `bins/zen-agent-cli/tests/cli_dispatch_boundary_smoke.rs` 新增 `args_commands_and_dispatch_contain_no_comment_only_placeholders_and_keep_active_entries`，运行确认失败并精确列出全部 31 份纯注释文件（17 `args` + 11 `commands` + 3 `dispatch`）。
2. **Batch B RED**：在 `crates/zen-agent-app/tests/v0200_m6_process_product_handoff.rs` 新增 `constrained_process_descriptor_stays_internal_and_shrinks_public_test_exports`，运行确认因 `pub mod constrained_process_descriptor;` 与根导出仍存在而失败。

### 2.2 GREEN 阶段与核心验证汇总

| 验证命令 / 目标 | 结果 | 说明 |
|---|---|---|
| `cargo test -p zen-agent-cli --lib --test cli_dispatch_boundary_smoke --test cli_canonical_execution_source_contract --test cli_v0_18_4_source_contract -- --test-threads=1` | **`8/8` + `11/11` + `3/3` + `1/1`（共 `23 passed; 0 failed`）** | 全部 CLI 单测、零注释占位与活跃入口守护、canonical dispatch 与兼容性退役契约通过 |
| `cargo test -p zen-agent-cli --test cli_smoke -- --test-threads=1` | **`82 passed; 44 pre-existing failed`** | 全部 44 项失败均为 M0 建档的旧 fixture 缺显式 `auth.mode`（`auth.mode must explicitly select team_enforced or local_dev_single_user`），0 回归 |
| `cargo test -p zen-agent-app --lib -- constrained_process_descriptor::tests --test-threads=1` | **`3 passed; 0 failed`** | 原 `v0200_m6_constrained_process_reuse.rs` 3 项用例原样迁回模块内并全绿 |
| `cargo test -p zen-agent-app --test v0200_m6_process_product_handoff --test v0200_m6_fixture_registration -- --test-threads=1` | **`5/5` + `1/1`（共 `6 passed; 0 failed`）** | 拆分后 `tool` 进程桥接/不透明 shell 顺序/拒绝契约与 `constrained_process_descriptor` 内部化守护全部通过 |
| `cargo test -p zen-agent-app --test tool_turn_loop_smoke -- skill_discovery_routing_precedes_external_tool_executor_dispatch --test-threads=1` | **`1 passed; 0 failed`** | 拆分后 `skill.recommend`/`skill.preview` 路由契约恢复全绿（全目标其余 33 通过 / 9 项既有基线差异：M1-T2 记忆正文与旧未 fenced fixture） |
| `cargo test -p zen-agent-app --test runtime_architecture_smoke -- --test-threads=1` | **`236 passed; 0 failed; 1 ignored`** | 全架构与依赖守卫全绿 |
| `cargo test -p zen-agent-adapters --test local_plugin_executable_tool_executor_smoke --test local_skill_executable_tool_executor_smoke -- --test-threads=1` | **`5/5` + `5/5`（共 `10 passed; 0 failed`）** | C09 本地执行器 fail-closed（无宿主回退）全绿 |
| `cargo test -p zen-agent-adapters --test v0200_m5_source_closure -- --test-threads=1` | **`27 passed; 1 env-artifact failed`** | `document_worker`、`sandbox_init`、`session_worker` 精确边界检查全过；唯一失败 `repository_process_sources_match_the_closed_allowlist` 经核查系工作区内未跟踪 `.dsh-tmp/review-s0-*` / `review-s1-*` 旧副本目录被 `scan_repository` 扫描命中 `ToolRunner::run::std::process::Command::new#1`（非仓库源码漂移；真实仓库源码 `bins/zen-agent-document-worker/src/render.rs` 匹配 allowlist） |
| `cargo test -p zen-agent-adapters --test v0222_document_bundle --test v0222_document_engine -- --test-threads=1` & `zen-agent-app --test v0222_document_delivery` | `v0222_document_engine` 3/9、`v0222_document_bundle` 0/4（均报 `sandbox.backend_unavailable`）；`v0222_document_delivery` 0/4（测试支持模块 `document_service.rs:151` 缺 `approval_authority_metadata_v1`） | 证实 `filesystem_broker` 在无已验证沙箱后端下 fail-closed 拒绝且不回退宿主；既有测试 fixture 限制如实记录 |
| `cargo check --workspace --lib --bins` | **`exit 0`** | 全工作区 20 成员包全部编译通过；`zen-agent-app (lib)` 维持 25 项既有代码警告（含硬链接提示共报 26 项），**0 新增警告** |

---

## 3. M2 阶段完整出口审计（M2-T1 至 M2-T7）

起点 `a55d9019` → 本批收尾提交；全部 7 项 M2 父任务均在当前 `master` 顺序完成并具独立证据：

| 任务 ID | 关键提交范围 | 证据文档 | 核心交付与出口核对 | 出口状态 |
|---|---|---|---|---|
| **M2-T1** | `beef42e5`..`6d232faf` | [01](01-test-protection.md)–[31](31-t1-exit-closeout.md) | 递归 SQLite/facade 依赖守卫、C01–C35 跨包门禁审阅与 C07 静态进程 allowlist 28 项闭合、135+ 纯单测迁回、74 项零引用根导出退役 | **通过** |
| **M2-T2** | `57834af0`..`52796914` | [32](32-client-profile-config-decoupling.md)–[34](34-t2-package-boundaries-and-exit-review.md) | client/CLI/TUI/ACP `normal` 后端工作区依赖清零、剥离 `client→adapters/protected-secrets`、CLI dev 关闭 `local-embeddings`、4 个边界包凭证据保留 | **通过** |
| **M2-T3** | `75c56a5c`..`d8991731` | [35](35-t3-memory-domain-convergence.md)–[40](40-t3-session-stewardship-and-exit-closeout.md) | 6 批逐域独立收敛，消除 164 个 `RuntimeArchitecture` 透传、4 个 Coordinator 重复转发与 5 个内部重复转发，6 个大型服务无环拆出 16 个子模块 | **通过** |
| **M2-T4** | `86dd2b07` | [41](41-t4-dependency-composition-and-store-audit.md) | 全量 Store 消费者/事务/生命周期矩阵、`StorageRepos`/`RuntimeAdapters`/`RuntimeBootstrapContext` 替换 24 泛型 33 参数装配、独立 `SemanticMemoryIndex`、零 `adapters→app` 边 | **通过** |
| **M2-T5** | `31adce29`..`764cd58f` | [42](42-t5-context-orchestration-and-wire.md) | 四故障域独立隔离与恢复验证、`preparation.rs`/`pipeline.rs` 公共编排抽取并退役零消费者 `compute_context_planning_shadow`、`context_evidence_wire.rs` 分节模块化与 8192B 根预算/防绕过脱敏 | **通过** |
| **M2-T6** | `60b7e3a2`..`a478ef62` | [43](43-t6-approval-semantics-and-safe-recovery.md) | 五维正交审批语义与 Role×Risk×Scope 矩阵、`StructuredApprovalContinuation`/`SealedToolBinding`/`scoped_process_continuations_v1` 持久化恢复与临时 staging 重建/未知效果拒重放、退役魔术键与内存 `pending` map、保留 `approval_migration.rs` | **通过** |
| **M2-T7** | `735f0e61`..本批 | [44](44-t7-evidence-backed-cleanup-and-m2-exit.md) | 退役 31 份零代码 CLI 占位文件、收紧 `constrained_process_descriptor` 为 `pub(crate)` 并迁回 3 项纯单测、恢复拆分后 `tool` 进程/技能契约、凭证据保留 `http.rs`（受 T4.4 约束）/`filesystem_broker`/`approval_migration`/fail-closed 本地执行器 | **通过** |

### 阶段出口边界与未验证范围声明

- **M2 阶段出口状态**：**7/7 父任务完成（全版 14/21）**。
- **仍未通过 / 延期的范围（不得宣称全版完成或发布就绪）**：
  1. **M1-T4.4 仍延期**：`channeld` / Team 现场与 Linux 实进程端到端验证未闭环（M1 仍保持 `4/5` 父任务、`15/16` 工作包）；`bins/zen-agent-service/src/http.rs` 继续按延期门槛保留。
  2. **M3 全部 6 项待实施**：M3-T1 至 M3-T6 尚未启动。
  3. **沙箱与宿主环境未覆盖项**：本批全部验证在 Windows 10 x64 受控沙箱执行，未执行真实 Docker 容器、真实外部模型 API、Linux 原生运行或需要回环 TCP 监听的 `zen-agent-service` HTTP/gRPC 端到端用例；既有基线 fixture 失败（`cli_smoke` 缺 `auth.mode`、`v0200_m3_approval_migration` 旧 fixture `team.migration_required` 等）均如实保留、未通过削弱鉴权/沙箱/fencing 绕过。
  4. **版本与发布标志保持**：Cargo `0.20.0-alpha.1`、`implementation_complete=false`、`release_ready=false`。
