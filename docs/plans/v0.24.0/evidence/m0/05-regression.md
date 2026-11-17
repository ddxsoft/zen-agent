# M0-T2.1 既有回归基线

源码基线 `627f1ac4`，产品源码与 `fa72497c` 相同；环境沿用 01。按用户要求在 master 主 checkout 顺序执行，未使用子代理。每批 JSON 保存完整命令、启动时 commit、UTC、耗时和退出码；原始输出为同名 UTF-16LE `.log`。

## 配方与实际结果

Windows x86_64 / rustc 1.99.1 / Cargo 1.99.1；沿用专用 target-dir `target/v024-m0/win10-x64-rust1991/default`。`cargo check --locked --offline --workspace --all-targets -j1` 先行，测试使用默认 test profile（debug=0）、`-j1 -- --test-threads=1`。多目标命令增加 `--no-fail-fast`，确保一目标失败不会隐藏后续目标。默认 feature 与 service/local-embeddings 均按实际命令记录；未将本批外推为 service-minimal 配方通过。

| 批次 | 目标 | 状态 / 通过 / 失败 / ignored |
|---|---|---|
| t21-workspace-check | workspace/all-targets | PASS；exit 0；1292.555s；dev profile 编译检查，不是测试执行 |
| t21-app | app_smoke、tool_turn_loop_smoke、compression_recovery_smoke、memory_context_smoke、v0223_semantic_memory | FAIL；exit101；166 passed / 12 failed / 0 ignored；624.161s（含构建） |
| t21-adapters | v0200_m3_approval_migration、v0200_m3_sqlite_authority、v0222_document_bundle、v0222_document_staging_recovery | FAIL；exit101；28 passed / 6 failed / 1 ignored；281.395s（含构建） |
| t21-service | v0222_document_restart、team_auth、mobile_http_smoke | FAIL；exit101；6 passed / 5 failed / 0 ignored；884.698s（含构建） |

下表为本次原始日志的顶层汇总；命令退出码与测试通过数量分别记录。

| app 目标 | passed | failed | ignored | filtered | 实际 harness 秒 |
|---|---:|---:|---:|---:|---:|
| app_smoke | 3 | 0 | 0 | 0 | 4.97 |
| compression_recovery_smoke | 67 | 1 | 0 | 0 | 58.73 |
| memory_context_smoke | 44 | 0 | 0 | 0 | 73.54 |
| tool_turn_loop_smoke | 35 | 9 | 0 | 0 | 71.76 |
| v0223_semantic_memory | 17 | 2 | 0 | 0 | 21.34 |

日志解析复核：Windows PowerShell 将 native stderr 的长 `Running tests/...rs` 路径折行，解析器重组这些目标名；stdout 的目标汇总原样读取。document recovery 嵌套助手只取父目标最后一条汇总，防止重复计数。

## 本次 app 失败原始观察（已逐项复跑）

| ID / 目标中的完整函数名 | 原始失败与源码定位 | 归属与尚待核实项 |
|---|---|---|
| A01 / compression / `tool_result_tiers_budget_rules_markdown_and_truncate_are_deterministic` | test:258，tier 实际 `hard_truncate`、期望 `rule_compaction` | M2-T1 回归契约；调用 app/reduction→adapters/output_compactor，后者仅接受不大于原 JSON 的 rule 投影；不能归为 authority schema 冻结 |
| A02 / tool_loop / `explicit_shell_rerun_reason_still_requires_fresh_approval` | test:1860，模型请求未包含 `shell.duplicate_successful_command` | M2-T6/T7；重放/审批行为待单独复跑与 fixture 审阅，不能视为布局断言 |
| A03 / tool_loop / `local_skill_executable_denied_approval_does_not_execute` | SQLite `no such table: approval_authority_metadata_v1` | M2-T1/T6；fixture 装配未抵达拒绝/无执行断言 |
| A04 / tool_loop / `local_skill_executable_tool_runs_after_policy_approval` | 同上；该函数实际期待 approval.execution_admission_denied，不允许宿主执行 | M2-T1/T6；不能按旧函数名把 fail-closed 改成宿主执行 |
| A05 / tool_loop / `mcp_tool_execution_uses_policy_sandbox_budget_and_executor` | 同一缺表错误 | M2-T1/T6；`RuntimeTestBuilder::build_fake_mcp_runtime` 在 runtime_test_builder:660 使用非 fenced connect |
| A06 / tool_loop / `mcp_transport_tool_call_records_http_transport_evidence` | 同一缺表错误 | M2-T1/T6；模拟 MCP 回归未到 transport 断言 |
| A07 / tool_loop / `optional_llm_tool_summarizer_runs_in_tool_loop_projection` | test:1673，`approval id` 缺失 | M2-T6/T7；审批前置失败，不能宣称 summarizer 断言通过 |
| A08 / tool_loop / `repeated_successful_shell_call_is_skipped_before_approval` | test:1860，同 A02 | M2-T6/T7；去重保护尚未被本用例证明 |
| A09 / tool_loop / `skill_discovery_routing_precedes_external_tool_executor_dispatch` | test:19，缺 `recommend route` | M2-T1/T7；路由/目录装配待核实，不能由此推断外部工具安全绕过 |
| A10 / tool_loop / `tool_output_compaction_stores_original_and_compacted_projection_separately` | test:1635，`approval id should exist` | M2-T6/T7；未到原文/投影分离断言 |
| A11 / semantic / `product_on_demand_preserves_caller_limit_with_semantic_backend` | SQLite `no such table: approval_authority_metadata_v1` | M1-T2/T3、M2-T1/T6；本次不证明 caller limit 的产品装配 |
| A12 / semantic / `product_runtime_uses_injected_index_and_one_background_builder` | 同一缺表错误 | M1-T3、M2-T1/T6；fixture/运行时装配待查，不扩展为真实 embedding 故障 |

这些为本次实际失败，并非 v0.23.1 报告已经逐名确认的历史失败。单独复跑均再次失败，日志对应关系见本页末尾；断言和生产代码未修改。

源代码归因补充（结合逐项复跑；源码推断与运行结果分开）：

- A03–A06/A11–A12：`runtime_builder.rs:1637` 明确拒绝“提供非 fenced store 且无显式测试 authority”的装配，1644 调用 `v0200_approval_authority_store`，后者直接读取 authority metadata。fake MCP/skill builder 使用普通 `connect`，semantic 用例把 `setup()` 的普通 store 注入 RuntimeBuilder。故障发生在 authority 装配前置，不能称作 embedding 算法或 MCP 运输回归；后续需修复测试装配，保留非 fenced 拒绝保护。
- A02/A07/A08/A10：`tool/admission_gate.rs::execute_registered_tool_request` 对 shell 先检查 `shell_execution_ready`，无已验证 backend 时返回 `sandbox.backend_unavailable`，且注释明确禁止创建 legacy approval；这个检查位于 duplicate 查询之前。上述 fixture 没有提供 ready 的 typed backend，却期待 legacy approval ID 或去重结果，所以本批没抵达原本想保护的分支。新回归应分别断言“无后端：无审批/无执行”和“已验证替身后端：重复/显式重跑审批契约”，不能恢复宿主回退。
- A09：纯文本测试只读 `tool.rs`；实际 recommend/preview 路由已在 `tool/container_dispatcher/mod.rs:387/392`，早于 executor 的 564/569。此项为路径冻结漂移；源码次序只说明分支存在，M2-T1 仍须以可观察的计数替身证明内部路由不落到外部 executor，并保留未知参数拒绝。
- A01：`output_compactor.rs:132` 的 rule 分支要求 `compacted.len() <= original_output_json.len()`；cargo summary 带四个 workspace/sandbox 元数据字段（本输入均 null），短 fixture 不再满足不膨胀条件，落入 hard truncate。该证据来自当前分支与失败输入；后续应覆盖小输入不膨胀、较大 cargo 输入确定性摘要、Markdown 与安全截断，不能仅把期待值改成实际值。

## adapters 数量与失败观察（已逐项复跑）

| 目标 | passed | failed | ignored | filtered | harness 秒 |
|---|---:|---:|---:|---:|---:|
| v0200_m3_approval_migration | 3 | 3 | 0 | 0 | 4.13 |
| v0200_m3_sqlite_authority | 19 | 3 | 0 | 0 | 57.86 |
| v0222_document_bundle | 4 | 0 | 0 | 0 | 1.19 |
| v0222_document_staging_recovery | 2 | 0 | 1 | 0 | 0.23 |

| ID / 完整失败名 | 实际观察与根因证据 | 处置 |
|---|---|---|
| D01 / migration / `fenced_runtime_store_is_idempotent_and_blocks_legacy_runtime_writes` | `team.migration_required`，未到 legacy-write 拒绝断言 | M0-T3.2/M2-T6：旧库升级路径与所有权前置必须衔接，不能放松 owner 校验 |
| D02 / migration / `legacy_fixture_is_fenced_with_byte_identical_backup_and_inactive_authority` | 同上，fixture 有无 owner 的历史 session | M0-T3.2/M2-T6：本次没有证明备份完成/旧权失活；恢复与后续破坏性变更保持阻塞 |
| D03 / migration / `rollback_copy_is_explicit_non_overwriting_and_deauthorized` | 同上，初次迁移先失败 | M0-T3.2/M2-T6：未到 rollback 断言，不能宣称本次恢复副本通过 |
| D04 / authority / `legacy_authority_paths_fail_closed_when_v0200_epoch_is_active` | `NOT NULL constraint failed: sessions.owner_id`；test:878 的 raw INSERT 省略 owner | M2-T1/T6：历史 fixture 与现有必填列漂移，原 fail-closed 行为仍需真实断言保护 |
| D05 / authority / `legacy_metadata_footprints_never_reactivate_legacy_authority` | 同上；test:1047 的 raw INSERT 省略 owner | M2-T1/T6，同 D04；不能把该用例记为已证明无旧权激活 |
| D06 / authority / `schema_is_separate_fenced_and_uses_exact_tables_and_pragmas` | test:1909；实际在旧27列后增加 `approver_route,target_project_id,owner_id,project_id`，期望仍旧列；完整左右值在原日志 | M2-T1：列集合冻结漂移；鉴权、route immutable、索引/PRAGMA 保护须分离保留 |

迁移源码链：`approval_migration.rs::migrate_staged_database` 先调用 `schema::apply_schema`；后者 `schema.rs:39` 对任何无 owner 的历史 session 返回 `team.migration_required`，因此本 fixture 不会继续到 authority 初始化/旧授权清理。这是可复现的升级阻塞风险，不是纯列名断言，也不是 SQLite 环境缺失。

范围补充：service/grpc.rs:579 的个人模式分支在 fenced connect **之前**调用 `prepare_session_ownership(..., true)`；Team 分支先检查 `inspect_team_open_gate`，不自动认领旧 session。prepare 函数只在显式 local_dev 下给历史 session 赋 local sentinel、保留 workspace id；调用它的 Team 检查模式会拒绝缺 owner/nil owner。`team_auth::local_legacy_ownership_is_idempotent_and_team_rejected` 使用旧 session/memory 最小 schema 检查这条前置及重复启动。因此上述三个直接迁移失败不等同于个人 service 组合启动必然失败；T3.2 仍需用审批历史 fixture 核实“前置所有权→一致备份→fenced 迁移→去授权恢复”的组合流程，保持 Team 拒绝。

authority 最终数量与历史报告相同（19/3），row mapper 仍通过；历史报告没有逐名列出三个失败，因此只确认同类 schema/fixture 漂移，不能声称逐个历史失败完全相同。单独复跑结果均为 0 passed / 1 failed，见复跑索引。

## service 数量与失败观察（已逐项复跑）

| 目标 | passed | failed | ignored | filtered | harness 秒 |
|---|---:|---:|---:|---:|---:|
| mobile_http_smoke | 1 | 3 | 0 | 0 | 19.84 |
| team_auth | 5 | 0 | 0 | 0 | 23.32 |
| v0222_document_restart | 0 | 2 | 0 | 0 | 2.03 |

| ID / 完整失败名 | 本次错误 / 定位 | 处置 |
|---|---|---|
| S01 / `disabled_http_preserves_existing_service` | `program not found` | 环境/跨平台 fixture 调查；入口 mobile_common/mod.rs 的 child 与 signal，不能据此宣称 HTTP 禁用产品失败 |
| S02 / `real_http_discovery_and_grpc_observe_the_same_session` | 同上 | M0-T3.3/M3-T5，保留实进程与身份断言，不改为仅 in-process router |
| S03 / `running_mcp_outage_does_not_block_owned_history_reads` | 同上 | M0-T3.3/M3-T5，停机与可读历史的实际保护须完整复跑 |
| S04 / `restart_keeps_ready_bytes_readable_when_disabled_and_never_replays_interrupted_work` | support/document_service.rs:151，fixture 初始化返回 `no such table: approval_authority_metadata_v1`，未到关闭/reopen/禁止重放断言 | M2-T1/T6：修复 fenced 测试装配，当前重启安全行为未验证 |
| S05 / `shutdown_uses_remaining_deadline_and_fences_a_worker_that_has_not_stopped` | 同上，未到 deadline/fencing 断言 | M2-T1/T6：当前不能宣称停机 fencing 通过 |

Team 五个用例实际通过，包括 `local_legacy_ownership_is_idempotent_and_team_rejected`，证明其最小旧 session/memory 形状的个人前置、重复调用与 Team 拒绝。证据仍限于 fixture；审批旧 remembered/request 数据组合由 T3.2 另做演练。

初始回归总计：12 个 integration targets，200 passed / 23 failed / 1 ignored（224 顶层用例），filtered=0；workspace 编译检查单列，不计测试数。随后单独复跑不加入这组总数。

## 单独复跑、环境诊断与可复跑索引

23 个失败分别用原 package/default feature、原 target-dir、`--test <目标> <完整函数名> -- --exact --nocapture --test-threads=1` 复跑；每条实际执行 1 个失败用例，exit101，无通过/ignored。过滤数量分别为 compression 67、tool_loop 43、semantic 18、migration 5、authority 21、mobile 3、document restart 1。没有以 0 用例成功替代复现。

- A01–A12 对应 `logs/t21-app-r01` 至 `r12` 的 JSON/log。
- D01–D06 对应 `logs/t21-adapters-r01` 至 `r06`。
- S01–S05 对应 `logs/t21-service-r01` 至 `r05`。

逐名、目标、退出码及过滤数量汇总见 [t21-rerun-results.json](logs/t21-rerun-results.json)。[verify-regression.ps1](probes/verify-regression.ps1) 与 [summarize-tests.ps1](probes/summarize-tests.ps1) 重新读取日志，检查 12 目标/23 失败与 23 个独立复跑的一一对应。固定数量只用于审计这一批原始基线，不是未来版本质量门禁。[t21-verificationr2](logs/t21-verificationr2.json) exit0 表示核对一致，**不表示产品回归全绿**。

S01–S03 增加 `RUST_BACKTRACE=1` 的独立诊断（`t21-mobile-diagnostic`、`-02`、`-03`）均再次失败，堆栈在 `Fixture::stop`。源码 `mobile_common/mod.rs:333` 用外部 `kill -TERM <pid>`；PowerShell 的 `kill` 是 Stop-Process 别名，不能被 Rust Command 调用。实际 service.exe 存在；[check-native-kill.cjs](probes/check-native-kill.cjs) 通过 spawnSync 只读查找 `kill --help`，返回 ENOENT（[t21-kill-lookupr2](logs/t21-kill-lookupr2.json)，诊断 exit0）。三项归为 **原测试 FAIL / Windows fixture 环境 BLOCKED**；已运行到停机前断言，但完整实进程场景仍未通过，不能把停机替换为强杀来填 PASS。需 Linux/兼容信号环境或后续正式的平台测试适配。

两次诊断工具错误同样保留：`t21-kill-lookup` 的 Node `-e` 参数被 Windows PowerShell 去掉双引号，改用 `.cjs` 后恢复；`t21-verification` 通过 `-File` 传数组时成为一个逗号字符串，改为 PowerShell 数组 wrapper 后 `t21-verificationr2` 通过。它们是 **TOOL_ERROR**，不加入产品用例失败数，也未修改产品实现。

主批次完整参数及 UTC/source_commit： [workspace check](logs/t21-workspace-check.json)、[app](logs/t21-app.json)、[adapters](logs/t21-adapters.json)、[service](logs/t21-service.json)，各配套同名 UTF-16LE log。复跑与诊断均仍为 `627f1ac4`，未夹入产品变更。

本包验收：已建立真实回归、失败和后端等级基线。后续 M2-T1 先提供等价保护再处理历史路径/数字冻结；M2-T6 保留 authority、所有权、fencing 与无重放保护；M0-T3.2 补旧库前置/备份/恢复组合；M3-T5 补 Mobile 平台信号证据。本包完成不解除这些风险，也不表示实现或发布就绪。

## 证据等级

SQLite 存储/迁移、文件、Windows DACL/junction 与回环 HTTP/gRPC 使用实际本地后端；app 的模型/embedding 有 StubChatModel、Controlled 等 fixture。`team_auth` 使用模拟 Docker 身份探测，源码将测试二进制作为 CLI identity fixture；即使通过也不证明 Docker/Session 容器或飞书公网闭环可用。Linux Docker daemon 缺口仍见 01。

`v0222_document_staging_recovery::create_view_without_running_drop` 是故意 ignored 的子进程助手；父用例以 `--ignored --exact` 显式调用并用 `process::exit(0)` 模拟未运行 Drop 的中断。其顶层 ignored 不能被删去或当作产品场景通过；也不能把嵌套子进程的 `running 1 test` 重复累加为顶层用例数。

## 历史 authority 失败对照

v0.23.1 验收报告第 52 行记录：相同 authority 目标在 `--no-default-features --features full` 配方为 19 passed / 3 failed，归因为 owner_id/approver_route 新列与旧冻结断言差异，row mapper 用例当时通过。本次默认 full 配方已实际运行并逐项复跑；数量、失败名与原因见 adapters 台账，没有按历史数字预填。

源码审阅定位：`v0200_m3_sqlite_authority.rs:1819` 固定表/列/索引与 PRAGMA；1989 的 prepared/digest 检查通过 1945 的 insert_request fixture 进入约束；2050 的 row mapper 检查非规范 UUID、未知 enum 和时间。本次完整失败名、左右 schema 差异及单独复跑见 adapters 台账与原始日志；所有测试期待值与默认门禁保留。

归因规则：布局/冻结断言交 M2-T1；迁移兼容交 M0-T3/M2-T6；真实授权、fencing、事务或结果未知副作用回归仍为安全阻塞。M0 只建档与复现，不改产品实现或削弱断言。

## 关键断言的实际边界

- `v0200_m3_approval_migration::legacy_fixture_is_fenced_with_byte_identical_backup_and_inactive_authority` 使用 `fixtures/v0192-approval-store.sql`，先关闭 fixture 连接再计算主库摘要；设计断言要求备份字节相同、旧 remembered 清空、旧 audit=2、新 grants=0、旧请求 DENIED 且绑定/到期为空。本次迁移前置失败，未证明这些后续断言；单个 schema fixture 也不能代表所有历史发布版本。
- 同目标的 `rollback_copy_is_explicit_non_overwriting_and_deauthorized` 设计检查恢复副本 remembered/authorizing 均为 0，重复覆盖被拒；`fenced_runtime_store_is_idempotent_and_blocks_legacy_runtime_writes` 设计检查重复连接与 `approval.legacy_authority_inactive`。本次同样在迁移前置失败。没有启动历史二进制，也没有中途杀进程，完整中断/恢复证据仍交 T3.2。
- `v0222_document_bundle::a_hard_link_cannot_be_read_even_when_content_is_unchanged` 与 `a_symbolic_link_or_junction_cannot_replace_the_sealed_root` 覆盖实际文件链接替换，Windows junction fixture 必须创建成功，不是跳过即通过。
- `v0222_document_restart::restart_keeps_ready_bytes_readable_when_disabled_and_never_replays_interrupted_work` 设计关闭/reopen 实际 access SQLite，比较 PDF/preview 字节，并检查 queued→Interrupted/不阻塞/配额0、running→Interrupted/阻塞/保留16MiB、删除409及 model/worker 调用不增加。本次 fixture 初始化缺表，未执行这些恢复断言；执行引擎也仅为 fixture。
- 已通过的 `v0223_semantic_memory::index_identity_privacy_scope_and_stale_are_enforced` 覆盖本地 owner/workspace、私有内容不调 embedding、错误 identity 与更新后 stale；不证明 Team 可信会话绑定。`product_on_demand_preserves_caller_limit_with_semantic_backend` 设计经无 session 的 `recall_memory_on_demand_for_test` 检查 caller limit/citations 数量，本次缺表、未到相关断言；其入口本身也不覆盖模型实际工具路由与跨租户拒绝。

以上为源代码断言审阅，运行状态以本次日志为准。未使用源码中的函数名称推定 PASS。
