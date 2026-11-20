# M2-T1 仅源码命中消费者审阅

日期：2026-11-20；起点 `84804b0a`。主工作区顺序执行，无子代理。消费[首轮清单](19-unused-root-exports.md)中18个仅在源码命中的名称，完成这18项的具体处置，不把“没有 tests 路径命中”当成无人调用。

## 18项处置

| 名称／族 | 结论与实际消费者 |
|---|---|
| `assert_production_orchestrator_constructible_for_test` | 保留；RuntimeTestBuilder 的显式 production orchestrator 构造分支调用 |
| `build_http_mcp_operator_service_for_test`、`build_sse_mcp_operator_service_for_test`、`build_runtime_mcp_operator_service_for_test` | 内部函数保留；RuntimeTestBuilder 的三个公开 build 方法调用，`mcp_operator_workflow_smoke` 等使用这些方法。仅删除 app 库根三个无外部消费者的重导出 |
| `build_static_task_graph_edge_for_test` | 保留；TaskGraphService 创建静态边时实际调用 |
| `cancel_child_task_for_test` | 保留；正式 `TaskAppService::cancel_child_task` 调用，gRPC handler 再调用正式入口。它有生产职责，不能因后缀删除；名称／转发归属留待T3 |
| `connect_in_memory_for_test` | 保留；真实审批账本的内存测试构造器，RuntimeBuilder／RuntimeTestBuilder 与 task 内部场景使用 |
| `legacy_noop_for_test`、`reduce_fixture_for_test` | 保留；reduction 的 fixture／组合入口实际调用 |
| `prompt_section_kind_for_test` | 保留；prompt section 与 context candidate 适配入口实际调用 |
| `with_in_memory_approved_handoffs_for_test` | 保留；RuntimeTestBuilder 给 policy/scoped handoff 注入共享真实测试账本，本批HTTP fixture也复用它 |
| `compute_next_due_after_in_timezone_for_test` | 删除无调用包装和根导出；真正 RecurrenceCalculator 与其余 parser/runtime 入口保持 |
| `get_workspace_reduction_metrics_rollup_for_test` | 删除无调用 getter；实际 metrics store 和诊断查询保持 |
| `disable_skill_package_for_test`、`disable_for_test` | 删除未使用的 SessionAppService 包装及它唯一调用的旧 policy mutator；正式 extension disable 与 session skill usage 入口保持 |
| `with_scoped_approval_handoff_for_test`、`with_policy_tool_approval_handoff_for_test`、`with_sandbox_process_bridge_for_test` | 删除三个无调用 setter；配置字段、真实账本／handoff 构造及 sandbox bridge 实现保持 |

共删除7个无调用函数、4个根导出；保留11个有消费者的候选名称。逐项位置和理由见 [dispositions](source-only-dispositions.json)。复跑既有审计 probe 得到[新快照](source-only-consumer-inventory.json)：259个M0名称中33个无引用、215个命中tests路径、11个仅源码命中。11项的本批处置已完成；215项仍须按所属模块区分纯测试／组合消费者，不代表215个应删除接口。该词法快照仍不做Rust名称／cfg解析或新候选发现。

## HTTP fixture 故障与修复

清理前运行 `mcp_operator_http_check_requires_trusted_network_policy_before_connecting`，[首次日志](logs/t13-source-only-mcp-baseline.log) exit101，0 PASS／1 FAIL，错误为 Windows os error 32；没有到达信任断言。[带栈复现](logs/t13-source-only-mcp-baseline-backtrace.log)同样失败，定位到 `ensure_no_live_sidecars → connect_v0200_fenced → RuntimeBuilder::build → build_http_mcp_operator_service_for_test`。

原因是HTTP fixture先打开普通 SQLite store，再让 builder 对同一路径做 fenced 初始化，迁移检查遇到仍打开的 sidecar。修复只在该 fixture增加三行：复用已打开的 store，并调用既有 `with_in_memory_approved_handoffs_for_test().await?`，显式使用真实内存审批账本。没有关闭鉴权、放宽 trust、修改生产 fencing 或伪造批准结果。SSE／runtime factory原样保留，本批没有扩展其行为验证范围。

准备删除代码时，临时PowerShell命令的 hashtable 分组方式曾产生空路径，命令在写入前失败；核对Rust工作树未改后，修正为脚本块取键。因而首次MCP失败确实发生在未修改基线上。该准备错误记入ledger，不算测试RED；两个fixture初始化失败也不算信任行为保护已到达。

## 定向验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；每个目标仅运行所列单例，加 `-- --exact --test-threads=1`。

| 目标／单例 | 结果与证明范围 |
|---|---|
| `mcp_operator_workflow_smoke::mcp_operator_http_check_requires_trusted_network_policy_before_connecting` | [exit0，1 PASS](logs/t13-source-only-mcp.log)；missing policy继续blocked／denied，初始化次数0，operator inspect仍给原错误／next action |
| `mcp_operator_workflow_smoke::mcp_operator_http_check_runs_when_trust_allows_transport_and_network` | [exit0，1 PASS](logs/t13-source-only-mcp-trusted.log)；显式允许trust后ready／allowed，初始化次数1，避免fixture变成一律拒绝 |
| `tool_approval_runtime_smoke::native_fs_edit_denied_approval_does_not_write` | [exit0，1 PASS](logs/t13-source-only-approval.log)；真实审批拒绝后DENIED／CANCELED，文件保持原内容 |
| `v0210_skill_usage_smoke::usage_pages_are_read_only_and_old_tokens_fail_after_selection_or_readiness_change` | [exit0，1 PASS](logs/t13-source-only-skill.log)；实际extension disable后旧令牌page_stale，原只读／分页／无proposal断言保留 |

最终4项核心场景通过；两个MCP初始化失败原样存档，不冒充断言变异。没有修改测试输入／断言，没有运行整套MCP、审批、skill、app或跨包回归，未重跑此前未变的mapper／Frontier／C07等核心。原时区计算算法未变，本批不重复scheduler场景。

源码对照确认除7个函数及4个根导出删除、HTTP fixture三行装配修复外，无其他改动；生产取消链、配置／账本实现和原测试保持。已有及清理后暴露的未使用字段 warning 留待归属审阅，不增加虚假读取。本批按用户要求作者自审，无子代理；源码／日志SHA256见 [manifest](source-only-consumer-manifest.json)。

T1仍进行中：下一步按215项测试引用的归属族审阅纯函数／组合入口，并核对完整出口；未替代跨包／布局门禁保留，T2暂未开放。T4.4延期，`implementation_complete`／`release_ready`为false。
