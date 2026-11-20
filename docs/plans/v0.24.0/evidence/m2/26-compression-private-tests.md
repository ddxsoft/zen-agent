# M2-T1 compression 决策纯测试归属

日期：2026-11-20；起点 `e23b77f2`。主工作区顺序执行，无子代理。将 `compression_recovery_smoke` 的8项纯场景迁至 `workflow/compression.rs::tests`，保留44处assert和原输入，覆盖请求／结果校验、deterministic与stub摘要fallback、microcompact、session checkpoint和reactive retry决策。

5个数据fixture函数体保持：4个专用fixture迁走，summarizer request fixture因仍供orchestrator使用而在原集成文件保留，并复制到私有单测。没有复制业务算法。原集成文件仅删除迁走的8个场景及4个专用fixture，其他代码全文保持。

删除5项无剩余消费者的根别名：`build_microcompact_decision_for_test`、`build_reactive_retry_compaction_decision_for_test`、`build_session_memory_checkpoint_decision_for_test`、`checkpoint_record_from_decision_for_test`、`deterministic_compaction_summary_for_test`。实际函数及结果类型保留。`stub_llm_compaction_summary_for_test` 仍供两项orchestrator场景调用，保留；其provider evidence是原stub场景的输出，不是实际模型资格证明。活动源码旧5个alias零引用，迁移单例没有脚本命令消费者。

## 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-compression-private-red.log) | `--lib session::workflow::compression::tests::compaction_summarizer_result_rejects_empty_oversize_secret_and_tool_call_outputs`；临时跳过真实secret-like结果拒绝，原 `expect_err("secret")` 发现Ok，exit101，0 PASS／1 FAIL |
| [unit GREEN](logs/t13-compression-private-green.log) | 恢复原校验后，`--lib session::workflow::compression::tests`；exit0，8 PASS／0 FAIL／0 ignored |
| [persistence core](logs/t13-compression-persistence-core.log) | `--test compression_recovery_smoke replay_rebuild_persists_microcompact_checkpoint_evidence`；exit0，1 PASS；实际app提交和replay rebuild后，checkpoint block含MICROCOMPACT、持久化evidence层及source range保持 |

最终9项独立核心场景通过，变异已恢复。没有新增用例、重复此前未变的prompt section、candidate、renderer、breaker、C07或模型矩阵，也不运行整套recovery或全量回归。持久化核心使用既有测试模型，不扩大为live provider或完整恢复矩阵证明。

生产文件前缀与原源码相同；新测试模块全文等于原场景／fixture改为直接调用后的嵌套格式化参考。库根仅删除5行alias，实际生产函数及其他integration源码保持。定向rustfmt、whitespace和证据链接检查通过，既有warning保留。去向见 [consumers](compression-private-consumers.json)，源码／日志SHA256见 [manifest](compression-private-manifest.json)。按用户要求作者自审，无子代理。

本项完成，T1仍进行中；下一步核对LLM compaction breaker／pressure guard及reduction stage的其余纯测试消费者。T2未开放，T4.4延期，发布标志保持false。
