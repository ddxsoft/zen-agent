# M2-T1 prompt section 纯测试归属

日期：2026-11-20；起点 `2c62d9c4`。主工作区顺序执行，无子代理。将submit／compression recovery目标中各3项纯场景迁至 `prompt_sections.rs::tests`，保持6项原场景、17处assert及全部输入，覆盖稳定顺序、source section、assembly metadata、projection／recovery顺序与脱敏。

三个仅为这些场景构造数据的函数 `compose_prompt_source_sections_for_test`、`compose_projection_sections_for_test`、`compose_prompt_section_metadata_for_test` 原函数体迁为cfg(test)私有fixture，删除3项库根导出。生产source／projection builder、规范化、脱敏及metadata算法保持。仍供规范化组合场景使用的 `compose_prompt_sections_for_test`／`compose_prompt_sections_contract_for_test` 及其根导出保留。两个原集成文件只删除迁走的6个场景，其他代码全文保持；组合场景也保留。

## 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [首次编译错误](logs/t13-sections-setup-error.log) | 迁移顺序漏同步3个根导出，且新测试模块漏导入anyhow::Result；E0432／E0107，exit101，未运行用例，不计RED或通过。同步根导出和测试import后，仅重试原单例 |
| [实际RED](logs/t13-sections-private-red.log) | `--lib session::workflow::prompt_sections::tests::projection_and_recovery_sections_redact_raw_secret_like_values`；临时跳过真实normalize sanitizer，原 `!rendered.contains(value)` 断言发现synthetic secret，exit101，0 PASS／1 FAIL |
| [unit GREEN](logs/t13-sections-private-green.log) | 恢复原脱敏后，`--lib session::workflow::prompt_sections::tests`；exit0，6 PASS／0 FAIL／0 ignored |
| [真实提交核心](logs/t13-sections-submit-core.log) | `--test submit_prompt_smoke default_policy_keeps_prompt_sections_untrimmed_under_budget`；exit0，1 PASS，真实app提交后核对原预算内section保持行为 |

最终7项独立核心场景通过，变异已恢复。没有新增用例、重复此前未变的candidate／renderer／breaker／Frontier／C07或模型矩阵，也没有运行整套submit／recovery或全量回归。真实提交场景使用既有测试模型，不扩大为live provider或发布证明。

源码对照确认：生产前缀等于原源码仅移走3个fixture的格式化参考；新测试模块等于原6项场景／3个fixture移入私有模块后的格式化参考；原submit与recovery其余全文保持。定向rustfmt、whitespace和证据链接检查通过，既有warning保留。去向见 [consumers](sections-private-consumers.json)，源码／日志SHA256见 [manifest](sections-private-manifest.json)。按用户要求作者自审，无子代理。

本项完成，T1仍需其余测试导出消费者及完整出口审阅；下一步核对pressure／reduction决策的纯测试与组合消费者。T2未开放，T4.4延期，发布标志保持false。
