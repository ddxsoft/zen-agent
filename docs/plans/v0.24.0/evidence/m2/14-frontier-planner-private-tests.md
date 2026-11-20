# M2-T1 planner 纯测试与导出收敛

日期：2026-11-20；起点 `a535fcdb`。主工作区顺序执行，无子代理。本批按[跨包审阅中 planner 消费者去向](13-cross-package-contract-review.md)迁移5项纯规划测试，生产算法及真实入口不变。

## 场景与消费者

`tests/frontier_planner_smoke.rs` 的全部 fixture、输入和17处 assert 断言迁到 `session/workflow/frontier/planner.rs::tests`，直接使用 `super::{plan_frontier, FrontierPlanInput}`，删除旧测试目标以免重复执行同一纯测试。

| 原测试名（保持） | 保留保护 |
|---|---|
| `planner_returns_identical_candidate_for_identical_complete_input` | 同一完整输入的 candidate 完全相等；frontier、checkpoint delta、system 消息及保护消息保留 |
| `present_base_advances_exactly_and_keeps_cumulative_coverage` | 已有 base 的累计范围、事件计数、delta 与原事实保持 |
| `facts_beyond_prefix_are_excluded_and_protected_messages_stay_exact` | 仅选中区间事实进入 summary，完整尾段逐项相等，诊断 evidence 不回显正文 |
| `canonical_fact_permutations_produce_identical_candidate` | 相同事实的不同输入顺序产生相同完整 candidate |
| `invalid_message_alignment_and_out_of_bounds_spans_fail_closed` | 消息越界和 source sequence 间隙拒绝 |

删除唯一旧纯测试消费者迁完后的 `plan_frontier_for_test`。另核对 `FrontierPlanWithRebuildContextForTest` 仅有声明、没有活动消费者，一并删除该库 alias 和 Frontier 模块中无人使用的返回类型重导出；planner 中实际 `FrontierPlanWithRebuildContext` 类型、字段及返回语义不改。

以下三项仍有 semantic runtime／assembler／共用 fixture 的实际消费者，继续保留：`plan_frontier_with_rebuild_context_for_test`、`FrontierPlanInputForTest`、`FrontierSemanticRebuildContextForTest`。真正的 `plan_frontier` 继续供 `bounded_frontier` 等内部路径使用。没有因迁移隐藏仍被集成测试调用的接口。

活动 `crates`／`bins`／`scripts`／`packaging` 的 Rust、PowerShell、shell、JSON、manifest 中，两个退役 alias 及旧目标名称零命中。旧计划与历史证据快照保持原样。最终 planner 全文件与“原生产前缀＋原测试仅改导入／alias／缩进”的 rustfmt 参考完全相等，保证生产算法、原输入、fixture 和断言未被顺手改写。

## 核心验证

共同前缀：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness `-- --test-threads=1`，单例另加 `--exact`。

| 日志 | 命令目标与结果 |
|---|---|
| [RED](logs/t13-planner-private-red.log) | `--lib session::workflow::frontier::planner::tests::facts_beyond_prefix_are_excluded_and_protected_messages_stay_exact`：临时在已验证 candidate 返回前 pop 最后一条消息；exit101，0 PASS／1 FAIL。原完整尾段相等断言明确得到4条消息而非预期5条，缺失 `current-invocation`；不是编译错误或未到达断言 |
| [unit GREEN](logs/t13-planner-private-green.log) | 完整恢复真实实现、完成消费者／导出清理后，`--lib session::workflow::frontier::planner::tests`：exit0，5 PASS／0 FAIL／0 ignored，非零发现 |
| [semantic component](logs/t13-planner-private-semantic.log) | `--test v0192_m5_semantic_assembler_smoke trusted_assembler_rebuilds_only_the_summary_and_preserves_authority`：exit0，1 PASS／0 FAIL；保留的重建入口及类型实际参与组合，身份／delta／来源／语义正文与 current user 断言保持 |
| [purity](logs/t13-planner-private-purity.log) | `--test runtime_architecture_smoke v0191_m2_frontier_planner_and_materializer_keep_pure_boundaries`：exit0，1 PASS／0 FAIL；planner 文件新增私有测试后仍保持不引用存储、模型、异步、随机身份或时钟的原边界 |

最终7项独立核心检查通过；源码／日志 SHA256、原场景名和实际消费者路径见 [manifest](frontier-planner-private-manifest.json)。没有重复运行已通过且未改动的其他 Frontier 单测、C07、CLI 门禁或真实模型矩阵，也未执行全量回归。这里的 semantic component 是组合测试，不冒充新的公共 submit／真实模型 QA。

定向 rustfmt 和 diff whitespace 检查通过；已有 deprecated／未使用依赖字段 warning 保留。按用户要求进行作者自审，不使用子代理。M2-T1 尚需 preflight、memory snapshot、tool projection、service mapper 等消费者及完整出口核对，父任务完成计数不增加；T4.4 继续延期。
