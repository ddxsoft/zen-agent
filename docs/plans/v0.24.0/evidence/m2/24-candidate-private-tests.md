# M2-T1 context candidate 测试归属

日期：2026-11-20；起点 `87d47b50`。主工作区顺序执行，无子代理。原 `context_candidate_adapter_smoke` 的5项纯场景迁至 `context_planning/candidate.rs::adapter_tests`，原41处assert与section fixture保持；比较legacy render、规范化顺序、metadata和dropped sections的1项组合场景及4处assert留在原集成目标。

迁移覆盖原section来源／required／trim规则、显式优先级与双重cap／origin、空section及排列稳定性、replay／current-user／active-tool-chain身份、tool schema计量与活动工具保护／render rank。输入矩阵及断言不缩减，未新增用例。

删除库根 `context_candidates_from_tools_with_active_names_for_test` 和 `context_source_render_rank_for_test` 两项导出。active helper仍被保留的tool wrapper内部调用，改为模块私有；删除无剩余消费者的rank wrapper，单测直接调用真实 `source_render_rank`。section input及section／message／tool公开测试入口仍被projection budget、model reliability组合场景使用，保留。prompt section组合入口也保持；没有为了减少导出而隐藏实际使用者。

## 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-candidate-private-red.log) | `--lib session::context_planning::candidate::adapter_tests::unused_visible_tools_are_droppable_schema_candidates_and_render_ranks_are_frozen`；临时令真实活动工具required为false，原 `zeta.required` 断言失败；exit101，0 PASS／1 FAIL |
| [unit GREEN](logs/t13-candidate-private-green.log) | 恢复原规则后，`--lib session::context_planning::candidate::adapter_tests`；exit0，5 PASS／0 FAIL／0 ignored |
| [composition GREEN](logs/t13-candidate-composition.log) | `--test context_candidate_adapter_smoke shared_section_normalization_preserves_legacy_render_and_metadata_contracts`；exit0，1 PASS／0 FAIL／0 ignored；原legacy字节一致、顺序、selected状态及无dropped sections保护保持 |

最终6项独立核心场景通过，变异已恢复。这些断言保护候选预算／呈现元数据，不扩大为实际工具授权或模型执行证明。不重复此前未变的估算／renderer、Frontier、breaker、C07或模型矩阵，不做全量回归，也不重采全量候选清单。

源码对照确认生产逻辑和既有Frontier tail单测相对于原源码仅有已列wrapper删除／helper可见性变化及格式整理；新模块全文等于原5项场景的嵌套格式化参考。原集成目标只删除迁走场景／fixture及无用import，组合场景保持。定向rustfmt及whitespace检查通过，既有warning保留。去向与对照见 [consumers](candidate-private-consumers.json)，源码／日志SHA256见 [manifest](candidate-private-manifest.json)。按用户要求作者自审，无子代理。

本项完成，T1仍需其余纯测试消费者和完整出口核对；下一步审阅prompt section的剩余纯测试／组合入口。T2未开放，T4.4延期，发布标志保持false。
