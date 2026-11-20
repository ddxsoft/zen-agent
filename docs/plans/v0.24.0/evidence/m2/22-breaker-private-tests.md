# M2-T1 breaker 纯测试归属

日期：2026-11-20；起点 `872f7f4b`。主工作区顺序执行，无子代理；本批仅运行迁移场景及一个受影响组合场景，不做全量回归。

| 原目标 | 新归属／保持内容 |
|---|---|
| `frontier_store_breaker_smoke` | `frontier_store_breaker.rs::tests`：原3项场景、12处assert，覆盖中性冲突／拒绝、故障开断、冷却／半开探测／成功恢复、operator disabled |
| `v0192_m5_semantic_breaker_smoke` | `semantic_fold/breaker.rs::tests`：原2项场景、8处assert和record fixture，覆盖计数故障／冷却／恢复、中性结果及route身份漂移拒绝 |

原输入、时间边界、场景名称及断言保持，直接调用所在模块的真实函数。删除两个旧纯测试目标和8个无剩余消费者的库根导出：`apply_frontier_store_observation_for_test`、`plan_frontier_store_attempt_for_test`、`apply_semantic_breaker_observation_for_test`、`plan_semantic_breaker_attempt_for_test` 四个alias，以及 `FrontierStoreAttemptPlan`／`FrontierStoreObservation`／`SemanticBreakerAttemptPlan`／`SemanticBreakerObservation` 四个根类型重导出。

底层返回类型、observation枚举和真实函数保留；`frontier_commit.rs` 与 `semantic_fold/coordinator.rs` 的生产调用保持。仅额外移除 `semantic_fold/mod.rs` 无消费者的 `SemanticBreakerAttemptPlan` 重导出，保留实际返回struct和coordinator所用observation重导出。活动源码／脚本的旧alias零引用，旧目标没有可执行命令消费者。处置及原文对照见 [consumers](breaker-private-consumers.json)。未重跑全量259项候选扫描。

## 核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [store RED](logs/t13-breaker-store-private-red.log) | `--lib session::workflow::frontier_store_breaker::tests::cooldown_allows_one_half_open_probe_and_success_resets`；临时令真实cooldown为0，原59秒拒绝断言发现提前放行；exit101，0 PASS／1 FAIL |
| [semantic RED](logs/t13-breaker-semantic-private-red.log) | `--lib session::workflow::semantic_fold::breaker::tests::neutral_outcomes_do_not_increment_and_identity_drift_fails_closed`；临时跳过真实身份一致性检查，原secondary route的is_err断言失败；exit101，0 PASS／1 FAIL |
| [store GREEN](logs/t13-breaker-store-private-green.log) | 恢复原实现后，`--lib session::workflow::frontier_store_breaker::tests`；exit0，3 PASS／0 FAIL／0 ignored |
| [semantic GREEN](logs/t13-breaker-semantic-private-green.log) | `--lib session::workflow::semantic_fold::breaker::tests`；exit0，2 PASS／0 FAIL／0 ignored |
| [isolation component](logs/t13-breaker-isolation-component.log) | `--test v0192_m5_semantic_fault_safety_smoke duplicate_and_open_breaker_do_not_amplify_or_mutate_other_breakers`；exit0，1 PASS；实际coordinator经三次provider故障开断，open时零provider调用，duplicate不重复派发，非semantic写入计数0，deterministic fallback保持 |

最终6项独立核心场景通过，两处变异均由原运行时断言捕获并已恢复。组合场景使用受控Port替身，不扩大为真实provider／数据库／跨平台证明。没有重跑源码未变且此前已通过的Replay、Frontier commit、其他semantic、C07或模型矩阵；没有执行整套app／跨包回归或额外扩展用例。

两个实现文件的生产前缀与原源码相同；嵌套cfg(test)模块全文等于原测试仅替换直接调用后的格式化参考，保留5项／20处assert。根文件和semantic模块均仅删除已列导出，生产coordinator／组合fixture未变。定向rustfmt、whitespace及证据链接检查通过；已有或移除导出后显露的warning保留，不添加虚假读取。源码／日志SHA256见 [manifest](breaker-private-manifest.json)。按用户要求作者自审，无子代理。

本项完成，T1仍进行中；下一步继续上下文规划相关测试的消费者归属与完整出口核对。未替代布局／跨包门禁保留，T2未开放；T4.4延期，`implementation_complete`／`release_ready`保持false。
