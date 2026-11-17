# M0-T1.2 消费者与退役候选

源码基线 `4e01b2cd`（与执行起点产品源码一致）。环境和证据格式沿用 01。状态：静态消费者核查完成，不是运行能力验收；未删除任何候选。

## CLI 逐文件结果

`logs/t12-placeholders.{json,log}` 实际扫描命中 31 个文件；`logs/t12-marker-inventory.json` 逐文件保存路径、行数、是否纯注释和父模块声明名称。17 个 args、11 个 commands、3 个 dispatch 均为注释标记；其父模块保留 `mod` 注册，布局测试仍消费这些文件，不能称作完全不可达。

| 候选 ID | 文件组/逐文件清单 | 生产/测试职责与处置 |
|---|---|---|
| C01 | args 下 17 个文件，完整路径见 marker-inventory（逐项读取）；每项 4 行注释 | 实际嵌套 enum 仍在 args/mod.rs；父 mod 声明和源码契约仍在。候选清理，先迁移 M2-T1 保护，再 M2-T7 |
| C02 | commands 下 11 个纯注释文件，完整路径见 marker-inventory；每项 1 行 | domain ownership marker；保留父模块/边界测试映射后方可退役 |
| C03 | dispatch/core.rs、extensions.rs、registry.rs；每项 1 行 | 注册但无独立实现；候选清理须先处理 cli_dispatch_boundary_smoke / cli_canonical_execution_source_contract |
| C04 | dispatch/channels.rs | 有 route/dispatch 实现与 ChannelCommand 消费；活跃保留 |
| C05 | dispatch/stewardship.rs | 有 dispatch_typed 和领域命令处理；活跃保留 |
| C06 | commands/channels.rs、mcp.rs、scheduler.rs | pub(crate) use 真实命令 helper；不是注释占位，活跃保留 |

父模块和测试取证见 `logs/t12-cli-gates.log`；配置/feature/打包检索见 `logs/t12-responsibilities.log`、`logs/t12-registration.log`。命中注释不构成删除批准；C01/C02 的精确文件清单以机器可读 JSON 为准，无未列出的推定候选。

## 活跃职责与入口闭合

| ID / 对象 | 已核实消费者、注册与证据 | 必须保留职责 / 后续 |
|---|---|---|
| C07 filesystem_broker | adapters/lib.rs 注册及导出；app/runtime_builder.rs:1112、document_delivery/backend.rs:144 组装；adapters/document_delivery/bundle.rs 实现 DocumentBundleReadPort；文档 execution 和重启测试使用 | full 平台适配（unix/windows），bundle/输出路径、链接/权限安全与恢复；M2-T7 仅在等价消费者迁移后清理局部 |
| C08 approval_migration | sqlite/mod.rs:116 启动迁移；approval_authority_store.rs、local_session_ownership.rs 和 team_open_gate.rs 调用；v0200_m3_approval_migration 测试 | 安装、旧库迁移、fencing、旧授权隔离、备份恢复；M0-T3.2 先决定窗口；不能整删 |
| C09 本地 Skill/Plugin 执行器 | 实际文件在 adapters/src/tools/local_*_executable_tool_executor.rs；对应 adapters tests；app runtime_builder / sandbox_process_bridge / admission_gate 有生产能力分支 | execute_tool 返回 sandbox.backend_unavailable，禁止宿主回退；注册和错误契约保留。首次错误搜索路径退出 2，原日志 t12-failclosed 保留；修正后 t12-failclosed-corrected 退出 0，不把搜索错误当产品缺陷 |
| C10 channeld | 独立 main/lib、packaging/team/README.md 明确要求；lib run_channeld_runtime 只等待 shutdown；client forward_feishu_callback 携带桥接头，submit_ingress/submit_channel_ingress 未注入相同头 | 入口仍被承诺；M1-T4 修复实际循环/鉴权/时间戳/游标，不能以空壳删包。源码证据不等于真实进程复现 |
| C11 maintenance | sqlite/mod.rs:216 run_due_maintenance_jobs_once；仅当前查询发现的测试调用，runtime_builder 无生产注入；store runnable 仅 PENDING | memory_fts.backfill 和已有排队数据；RUNNING 崩溃恢复缺口归 M1-T5，结果未知恢复归 M3-T3 |
| C12 service/http.rs | 定义 serve_feishu_callback_http_with_listener_shutdown；crates/bins/packaging/scripts 检索仅 feishu_callback_http_smoke.rs:365 调用，无生产调用 | 仅测试旧监听器候选，须与 TeamIngress 生产 webhook/鉴权和测试替代比较（T3.3），再决定 M2-T7；不是生产 HTTP 全面删除目标 |

broker 全部直接引用见 `logs/t12-broker-consumers.log`；审批/HTTP/maintenance 全仓调用见 `logs/t12-responsibilities.log`。M0 仅判定活跃/候选与后续条件，不决定退役窗口；所有未完成迁移项继续保留。

验证：受控 rg 命令及更正搜索均有参数、commit 和退出码；逐文件 JSON 已检查 comment_only；没有执行删除、宿主执行或数据库修改。后续动态证据归 T2/T3。
