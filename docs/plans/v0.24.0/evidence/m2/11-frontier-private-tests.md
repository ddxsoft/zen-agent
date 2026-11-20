# M2-T1 Frontier 纯测试与导出消费者迁移

日期：2026-11-20；起点 `6b41ee59`。当前主工作区顺序执行，无子代理。本批将 selection 的6项、materialize 的3项纯函数测试迁回各自文件的私有 `#[cfg(test)] mod tests`。

## 场景和消费者

| 原消费者 | 新位置／保留场景 | 删除的库导出 |
|---|---|---|
| `tests/frontier_selection_smoke.rs` | `selection.rs::tests`：最短最旧前缀、触发与滞回、序列及消息间隙、保护帧／未知帧下界、排除 invocation-local 单位、工具交换原子性与溢出拒绝 | `select_frontier_prefix_for_test`、`FrontierSelectionInputForTest`、`FrontierSelectionDecisionForTest`；无消费者的 `FrontierPrefixSelectionForTest` |
| `tests/frontier_materialization_smoke.rs` | `materialize.rs::tests`：调用方身份及同一时间快照、Absent/Present 的精确关联与计量、非法／非规范 draft 拒绝 | `materialize_frontier_candidate_for_test`；无消费者的 `MaterializedFrontierCandidateForTest` |

迁移只替换 `zen_agent_app` 导入及对应 alias 名称、增加模块缩进，并按 rustfmt 格式化；所有原输入、fixture、分支、期望值和断言保留。迁移前后的测试文本先规范名称与缩进逐段对比，再将格式化参考文件与最终源码比较，均一致。旧两个集成测试文件删除，避免重复执行相同纯测试。

`FrontierSelectionDecision::selected()` 原来只被迁入的测试使用，现限制到 `cfg(test)`，方法为模块私有。Frontier 模块中无其他消费者的 `FrontierPrefixSelection` 重导出一并删除。`MaterializedFrontierCandidate` 的内部生产消费者 `bounded_frontier` 仍保留，planner 和真实 workflow 的内部接口没有隐藏或删除。

全仓活动 Rust／脚本消费者扫描覆盖 `crates`、`bins`、`scripts`、`packaging`，上述6项名称零命中。历史证据快照中的旧源码和历史计划保持原样，不算活动消费者。仍被其他测试使用的 planner、fold、validation、semantic 和 bounded workflow 导出保留，后续按消费者继续迁移。

## 核心验证

共同命令前缀：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness `-- --test-threads=1`。

| 日志 | 操作与结果 |
|---|---|
| [mutation RED](logs/t13-frontier-private-mutation-red.log) | `--lib session::workflow::frontier::`：临时跳过保护帧检查，并将 checkpoint 的 source_projection_id 改为 None；exit101，6 PASS／3 FAIL。保护下界场景报告 `frontier_prefix_ineligible`；两个关联场景明确断言 None != 预期 projection UUID。无编译失败冒充 RED |
| [unit GREEN](logs/t13-frontier-private-green.log) | 恢复真实算法、完成消费者与导出清理后运行相同目标；exit0，9 PASS／0 FAIL／0 ignored，非零发现 |
| [planner integration](logs/t13-frontier-private-planner.log) | `--test frontier_planner_smoke planner_returns_identical_candidate_for_identical_complete_input -- --exact --test-threads=1`；exit0，1 PASS／0 FAIL；保留公共测试入口，覆盖整个 planner 的完整 candidate 确定性与保护后缀 |

GREEN 后仅按 rustfmt 调整测试格式，已通过格式化参考文件的整文件等价检查；算法与断言未变化，不为格式变化重跑相同单测。planner 集成测试在最终格式化源码上编译执行。源码和日志 SHA256、最终计数见 [manifest](frontier-private-tests-manifest.json)。已有废弃 API 及未使用依赖字段的编译 warning 保留，不在本批添加假读取或扩大修复。

本批没有修改 planner、commit、预算、持久化或真实入口的行为，不重复运行 C07 全静态扫描、真实模型矩阵或全量回归。此前的 M1/C03 证据继续按其原始运行范围解释。本批采用作者自审，遵循用户不使用子代理的要求。

M2-T1 仍未完成：继续核对其余纯测试／测试导出消费者与跨包保留／替代契约，随后按完整出口判定；不提前开放 T2。M1-T4.4 继续延期，发布标志不变。
