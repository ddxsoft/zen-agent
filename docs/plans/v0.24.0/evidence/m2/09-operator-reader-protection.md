# M2-T1.3 C01 Operator reader 等价保护

日期：2026-11-20；起点 `cd016ecf`。主工作区、顺序执行、无子代理，仅受影响核心测试。本批不改变生产 reader 方法、鉴权、fencing、协议或 schema。

## 消费者与保护迁移

ReadinessService 的 dependency_count 返回常量8，DiagnosticsService 返回10；两者唯一生产调用都位于 service_names 的丢弃 tuple，均未进入 snapshot dependency_counts。删除两个方法及丢弃调用；tuple 中另一次被丢弃的 prompt_execution 计数也同时移除，但 PromptExecutionEngine 的方法及 snapshot 里的0行保留，其已有消费者没有被迁移或删除。service_names 现在只读取服务名。

原 `runtime_architecture_smoke::m3_operator_services_use_reader_contracts` 中有三项计数代码字符串／非零断言。该函数在旧 facade 已删除时会提前 return，本批不把它的 harness PASS 当作现行覆盖。只替换三项计数断言为实际测试去向说明；显式 reader 字段、接口、单向职责和其余断言原样保留，没有整体清空历史测试。

在当前真实 app 装配中，通过仅 cfg(test) 的 crate 内 fixture 克隆服务并注入计数 reader，不新增生产／库公开测试导出。新单测验证：

- Readiness 每个请求调用 session reader 恰好一次；成功结果保持 side_effects=none 和 provider 检查，失败时原错误传播；两次请求总计两次 reader 调用。
- Diagnostics 每个请求调用正确的 tool reader 恰好一次，完整载荷与真实 app 的工具诊断快照相等；错误原样传播；若误用预算／MCP／ecosystem 方法，替身直接失败。

先临时把两个生产入口都改为调用 reader 两次，新测试实际以2!=1失败；随后恢复入口原实现，再删除无用计数。没有保留重复调用的变异代码。

## 公共 MCP fixture 差异

公共 `diagnostics_reports_mcp_runtime_surface` 首次在装配阶段报缺少 approval_authority_metadata_v1，尚未到达诊断断言。根因为 `build_fake_mcp_runtime` 提供普通 runtime store，却没有显式测试 authority；生产 builder 正确拒绝了缺失权威表的路径。

仅此 fake MCP builder 增加与既有 build_with_chat_model 测试路径一致的真实内存 SqliteApprovalAuthorityStore，TTL 为600/28800/86400，并由同一 authority 提供 scoped 与 policy-tool 两个 handoff。未新建旧表迎合 fixture、未移除生产 fencing／authority 校验、未修改其他 builder。fake MCP 仍是受控替身，不构成真实 MCP 连接验收。

## 实际命令与结果

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；lib 过滤使用 `-- --test-threads=1`，集成单例另带 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [readers-red](logs/t13-c01-readers-red.log) | `--lib reader_tests`：exit101，0 PASS/2 FAIL，均因重复 reader 调用导致计数2而期望1 |
| [readers-green](logs/t13-c01-readers-green.log) | 同上：exit0，2 PASS，成功／错误两条分支均执行 |
| [metadata](logs/t13-c01-readers-metadata.log) | `--lib service_metadata_does_not_read_extension_configuration`：exit0，1 PASS，service_names 修改后元数据及身份保持 |
| [dry-run](logs/t13-c01-readiness-dry-run.log) | `--test diagnostics_runtime_smoke readiness_dry_run_does_not_create_tasks_approvals_tool_calls_or_budget_charges`：exit0，1 PASS；真实入口的事件、任务、审批、预算保持 |
| [provider](logs/t13-c01-readiness-provider.log) | 同目标的 `readiness_reports_provider_capabilities_without_calling_model`：exit0，1 PASS，模型调用计数为0 |
| [MCP初次](logs/t13-c01-diagnostics-mcp.log) | 同目标的 `diagnostics_reports_mcp_runtime_surface`：exit101，1 FAIL，缺失测试 authority 表导致初始化失败，不计为诊断覆盖 |
| [MCP修正后](logs/t13-c01-diagnostics-mcp-green.log) | 同上：exit0，1 PASS，原服务器／连接／工具／只读／最近调用字段断言保持 |

最终去重6项核心场景通过。最后仅 fake MCP builder 分支发生变化，其他已通过且不经过此分支的目标未重复运行。没有全量回归，也未重复未改动的 C07 进程专项、真实模型 QA 或 Linux／渠道现场；T4.4 继续延期。

删除计数的虚假读取后，编译器暴露 readiness 的 workspace_root/session_tool_budget_limit 和 diagnostics 的空 marker extension_reader 等未使用装配字段；本批保留，后续领域收敛按实际生命周期审计，未靠新增虚假读取抑制告警。前批扩展 bridge 字段告警也继续保留。

## 阶段边界

本批关闭 readiness/diagnostics 的丢弃计数与对应三项字符串断言迁移；snapshot 的13行计数、运行时／拓扑身份以及渠道装配保护仍保留当前消费者契约。后续实际领域改接前，仍须为其具体数字／布局约束提供等价行为与事务保护。

下一步继续 C03 历史接线冻结及其余跨包门禁的保留／替代审阅；M2-T1 尚未整体完成，T2–T7 未启动。发布标志 false。作者自审，按用户要求不派子代理；无数据迁移，可独立回退。本批源码和日志 SHA256 见 [manifest](operator-reader-manifest.json)。
