# M2-T1.3 C01 计数与 snapshot 消费者首批收敛

日期：2026-11-20；起点 `4df40159`。当前主工作区顺序执行，无子代理；仅受影响核心测试。本包不将 C01 或 M2-T1 记为整体完成。

## 消费者核对与处置

| 数据／方法 | 当前实际消费者 | 本批处置及依据 |
|---|---|---|
| snapshot dependency_identity | app `runtime_wiring_smoke::architecture_identity_stays_stable_while_legacy_runtime_executes`；service `mobile_http_smoke::http_and_grpc_share_one_runtime_and_mcp_client` | 保留，用于同一实例及共享运行时身份保护；不能迁成仅 lib 可见而破坏跨 crate 消费者 |
| snapshot topology_identity | app `runtime_builders_are_mirrored_into_runtime_options`；上述 HTTP/gRPC 共享实例场景 | 保留；本批不改装配拓扑或这些字段 |
| snapshot service_names/service_count/coordinator/business_command_count | runtime_architecture、runtime_wiring、session_skill_state 既有入口 | 保留当前注册信息，不能以删除测试导出数量为目的丢掉装配观察能力 |
| snapshot dependency_counts | `runtime_service_dependency_counts_match_m1_design` 的13行冻结；`runtime_builder_injects_session_skill_dependencies_without_prompt_activation` 的 session_skill_state=3 | 保留现值；本批实际执行两项消费者。不直接改数字或将表结构冻结当作行为覆盖 |
| `ExtensionService::dependency_count` | 唯一生产调用是 `RuntimeServices::service_names` 中被丢弃的 tuple 元素；不在 snapshot dependency_counts 中，未找到其他 crates/bins 消费者 | 删除该方法及唯一调用。它读取／克隆 MCP catalog 计算 optional_count，结果却无消费者；元数据查询因此不必要地依赖配置锁 |
| prompt_execution/readiness/diagnostics 的丢弃计数 | service_names 中的其他调用；其中 readiness/diagnostics 还被源码职责门禁引用，prompt_execution 当前 deps 是空结构且 snapshot 仍有0行 | 本批保留，后续逐项补等价行为／编译保护，不批量删门禁 |
| channel dependency_count 与源码中的 transport/traces/control/delivery 检查 | snapshot 的 channel 行及 `channel_service_dependency_count_includes_transport_registry` | 保留，不能因计数脆弱顺带删除渠道装配保护；T4.4 仍延期 |

上述保留来自**当前消费者**，不是历史发布兼容要求。新项目、未发布的基线决定保持不变。

## 等价行为保护

新增 lib 单测在实际 app 中先取 snapshot，再用仅 cfg(test) 的 crate 内 fixture 使 MCP catalog 写锁中毒，最后再次取 snapshot。旧实现因无用计数读取配置锁而 panic；删除计数后服务名、服务数、原计数、运行时及拓扑身份全部保持。此处只证明静态元数据不读取扩展配置，不宣称中毒的配置本身恢复或 MCP 操作仍健康。没有新增生产／库对外测试导出。

增强既有公共提交集成：单轮 native.echo 场景要求 UserPromptSubmitted、ToolCallRequested/Started/Completed、AssistantTurnCompleted 各一次，两次 ModelCallStarted/Completed 成对，工具到回答事件按顺序，并经公共 task.get_task 回读同任务／会话的 COMPLETED 状态。原回答、权限／预算事件和单次工具结果断言全部保留。它是该代表场景的行为保护，不替代所有领域事务或独立语义索引的验收。

## 实际核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`，单例均 `-- --exact --test-threads=1`，lib 过滤只用 `--test-threads=1`。

| 记录 | 目标与实际结果 |
|---|---|
| [metadata-red](logs/t13-c01-metadata-red.log) | `--lib service_metadata_does_not_read_extension_configuration`：exit101，1 FAIL，实际在 MCP catalog read 的 PoisonError 处失败；不是编译或 fixture 初始化失败 |
| [metadata-green](logs/t13-c01-metadata-green.log) | 同上：exit0，1 PASS |
| [tool-flow](logs/t13-c01-tool-flow.log) | `--test tool_turn_loop_smoke submit_prompt_executes_model_requested_tool_before_final_answer`：exit0，1 PASS，新增事件基数、顺序及任务回读断言已执行 |
| [counts](logs/t13-c01-counts.log) | `--test runtime_architecture_smoke runtime_service_dependency_counts_match_m1_design`：exit0，1 PASS，保留原13行数值 |
| [identity](logs/t13-c01-identity.log) | `--test runtime_wiring_smoke architecture_identity_stays_stable_while_legacy_runtime_executes`：exit0，1 PASS |
| [session-skill](logs/t13-c01-session-skill.log) | `--test session_skill_state_smoke runtime_builder_injects_session_skill_dependencies_without_prompt_activation`：exit0，1 PASS，注入和零提前调用断言保持 |

最终5项核心场景通过。HTTP/gRPC 目标仅核对源码消费者，本批未运行，不记通过。没有全量回归，也没有重复 C07 进程专项；本批未改进程构造、allowlist 或扫描规则，前批 C07 的原始通过证据保持。

删除无用计数也暴露 `ExtensionServiceDeps.sandbox_process_bridge` 原先仅在计数中被读取的 dead_code 告警；当前保留其装配，待对应领域核对生命周期后处理，没有补虚假读取掩盖告警，也未顺带删除桥接职责。

## 后续边界

下一步继续核对 readiness/diagnostics 等剩余丢弃计数与其真实 reader 保护，及 C01 的其他布局断言、C03 和跨包契约的保留／替代去向。M2-T1 仍进行中，T2–T7 未启动；T4.4 继续延期，发布标志 false。

按用户要求由作者自审，无子代理；变更不涉及数据、schema 或协议，可独立回退。源码与日志身份见 [manifest](dependency-count-manifest.json)。
