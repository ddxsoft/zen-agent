# M2-T1 LLM compaction breaker 纯测试归属

日期：2026-11-20；起点 `152255d4`。在当前 master 顺序执行，无子代理。将 `compression_recovery_smoke` 的4项纯场景及专用 `breaker_attempt` 数据fixture迁至 `workflow/llm_compaction_breaker.rs::tests`，保留18处assert、原输入和循环分支。覆盖禁用／开路跳过、瞬时失败阈值、半开探测成功关闭／失败重开、unsafe／cost等失败立即开路。

删除3个仅供上述纯测试使用的根函数别名：`apply_llm_compaction_attempt_for_test`、`plan_llm_compaction_attempt_for_test`、`run_planned_llm_compaction_attempt_for_test`；同时删除无外部消费者的2项根类型重导出 `LlmCompactionAttemptDisposition`、`LlmCompactionAttemptPlan`。实际函数、类型及其生产模块保持；真实orchestrator继续直接调用plan／apply并按disposition跳过。原 `run_planned_llm_compaction_attempt` 没有生产调用者，本批保留原纯测试覆盖，不把它的闭包计数断言当作生产接线证明。

根别名在活动源码零引用，迁走的测试名称无脚本命令消费者。其他integration源码仅删4项纯场景、1个专用fixture及悬空的2项导入，真实服务／数据库／orchestrator场景保持。生产模块前缀全文不变，新测试模块与原场景／fixture改为直接调用后的嵌套格式化参考全文一致。根库仅删除该5项导出的整个重导出块。

## 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；运行用例时加 `-- --test-threads=1`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-llm-breaker-private-red.log) | `--lib session::workflow::llm_compaction_breaker::tests::llm_compaction_breaker_opens_after_consecutive_transient_failures`，加 `--exact`；临时将阈值比较 `>=` 改为 `>`，原断言发现第2次失败后Closed而非Open；exit101，0 PASS／1 FAIL |
| [unit GREEN](logs/t13-llm-breaker-private-green.log) | 恢复原逻辑，`--lib session::workflow::llm_compaction_breaker::tests`；exit0，4 PASS／0 FAIL／0 ignored |
| [orchestrator core](logs/t13-llm-breaker-orchestrator-core.log) | `--test compression_recovery_smoke llm_compaction_orchestrator_`；exit0，3 PASS／0 FAIL／0 ignored；实际SQLite保存成功attempt／Closed状态、provider错误时确定性回退并保存失败记录、开路时不调summarizer且不新建attempt |
| [import compile](logs/t13-llm-breaker-import-compile.log) | 运行后清掉迁移遗留的 `Duration` 导入；`--test compression_recovery_smoke --no-run`，只确认最终源码可编译，不重复执行用例 |

最终7项独立核心场景通过，阈值变异已恢复；仅导入清理后的编译确认不计新增测试数。没有新增用例、整套recovery、全量回归或重跑此前未变的工作包。测试使用既有stub和真实本地SQLite，不扩大为live provider或故障资格证明。既有及导出收敛后显露的dead-code等warning不在本批扩修。

定向rustfmt、whitespace、引用与迁移全文比对、证据链接／SHA256检查通过。去向见 [consumers](llm-breaker-private-consumers.json)，源码／日志摘要见 [manifest](llm-breaker-private-manifest.json)。按用户要求作者自审，无子代理；没有发现本批必须修复的行为或覆盖缺口。

本项完成，T1仍进行中；下一步核对pressure guard／reduction stage的纯测试及组合消费者。T2未开放，T4.4延期，implementation_complete／release_ready保持false。
