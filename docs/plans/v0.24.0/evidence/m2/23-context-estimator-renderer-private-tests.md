# M2-T1 上下文估算与 renderer 纯测试

日期：2026-11-20；起点 `97ed6b43`。主工作区顺序执行，无子代理；本批验证范围限定为8项迁移单测和1项Planned请求组装场景。

| 原目标 | 新归属与保持内容 |
|---|---|
| `context_unit_estimator_smoke` | `context_planning/estimator.rs::tests`：2项原场景、7处assert；revision、请求组成只计一次及饱和行为保持 |
| `replay_load_estimator_smoke` | 同上：2项原场景、2处assert；原7组文本含中文、emoji、组合字符与NUL，及usize极值输入保持 |
| `context_plan_renderer_smoke` | `context_planning/renderer.rs::tests`：4项原场景、27处assert和5个fixture；结构化消息／工具字段、origin拒绝、协议／schema重测、有符号drift及output reserve边界保持 |

共8项原场景、36处assert。测试直接调用真实estimator；原3参数重测wrapper的调用改为真实 `remeasure_context_plan` 加相同的 `CharFallbackContextUnitEstimator`，没有复制估算／渲染算法。删除唯一消费者迁走后的wrapper、只复制结果字段的 `ContextPlanRemeasurementTestSnapshot` 及2个根导出；真实重测结果和生产函数保持。

`estimate_request_units_for_test`／`estimate_text_units_for_test`／`upper_bound_units_for_bytes_for_test` 仍有candidate、reduction、calibration、replay loader和Frontier组合消费者，保留；正常 `render_context_plan` 入口也保留。删除3个旧纯目标；活动源码旧重测API零引用，已跟踪非文档文件没有旧目标命令消费者。具体处置及源码对照见 [consumers](context-estimator-renderer-consumers.json)。本批不重复全量候选扫描。

## 核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例加 `--exact`。

| 日志 | 目标／验证内容 |
|---|---|
| [estimator RED](logs/t13-context-estimator-private-red.log) | `--lib session::context_planning::estimator::tests::char_fallback_estimator_is_revisioned_stable_and_accounts_request_parts_once`；真实总量临时重复加协议开销，原断言发现139≠132，exit101 |
| [renderer RED](logs/t13-context-renderer-private-red.log) | `--lib session::context_planning::renderer::tests::renderer_builds_stable_system_messages_and_preserves_structured_message_fields`；临时清空真实tool_calls，原断言发现空列表与原call-1不等，exit101 |
| [estimator GREEN](logs/t13-context-estimator-private-green.log) | 恢复原算法后，`--lib session::context_planning::estimator::tests`：4 PASS |
| [renderer GREEN](logs/t13-context-renderer-private-green.log) | `--lib session::context_planning::renderer::tests`：4 PASS |
| [Planned component](logs/t13-context-planned-component.log) | `--test provider_attempt_preparation_smoke planned_mode_sends_only_rendered_prompt_assembly_plan`：实际请求准备链验证Planned来源、不同于Legacy请求且guard safe；不是实际模型调用 |

最终9项独立核心场景通过（4＋4单测、1项组装），0 FAIL／0 ignored；没有增加验证范围。

首次estimator定向编译在续接时已无进程且日志没有测试结果，因此未记RED或通过；同一单例重试后才取得上述实际断言失败。两个变异均恢复。没有重跑此前未变的breaker、Replay、Frontier、C07、其他provider场景或全量回归，不增加额外用例。

源码对照确认：estimator生产前缀与原源码相同；renderer只删除无职责测试API，生产渲染／重测算法保持；迁移单测全文等于保持原输入及直接调用语义的嵌套格式化参考。实际preparation／Frontier validator及组合测试源码未改。定向rustfmt和whitespace检查通过；既有warning保留。源码／日志SHA256见 [manifest](context-estimator-renderer-manifest.json)。按用户要求作者自审，无子代理。

本项完成后T1仍进行中，下一步核对context candidate／prompt section的纯测试与组合消费者；未替代门禁保持，T2未开放，T4.4延期，发布标志保持false。
