# M2-T1 tool output projection 纯测试归属

日期：2026-11-20；起点 `6be81799`。主工作区顺序执行，无子代理。核对实际调用后，将 app 的3项纯投影场景迁回 adapters 实现模块，保留组合恢复和真实提交场景。

## 消费者与接口处置

原 `compression_recovery_smoke` 的3项、共6次转发器调用，全部迁到 `tools/output_compactor.rs::tests`：

- `tool_result_tiers_budget_rules_markdown_and_truncate_are_deterministic`：原 inline budget、rule compaction、markdown projection、hard truncate 四组输入及输出断言。
- `tool_result_hard_truncate_projection_redacts_secret_like_prefix`：原 secret/token 前缀与 `[REDACTED]` 断言。
- `llm_tool_summarizer_is_not_executable_in_m2`：原可选 LLM flag 开启时，确定性投影结果仍属于确定性 tier 且不回显配置模型名。

共21处原 assert 断言和全部输入保持。最后一个名称是历史名称，只说明该投影函数的结果范围，不是产品整体禁用可选 LLM 或全路径模型零调用的证据。app 的可选 LLM 审核／降级场景保留，未改产品开关。

新测试使用私有 `ProjectionObservation/project` 直接调用真实 `reduce_tool_output_projection`，仅把真实 tier 转为原断言使用的名称，并从真实输入／输出字节数计算原 `bytes_freed` 观察值；不复制投影或脱敏算法，也不把测试测量称为新的生产统计接口。

app 的 `reduce_tool_output_projection_for_test` 只有这3项纯测试消费者，没有独立业务职责。迁移后删除根重导出、转发函数和无人使用的 `ToolOutputReductionTestOutcome`。实际 adapters 公开投影入口仍供 compactor Port、filesystem、feedback 和 registry 等消费者使用，保持不变；没有引入 adapters→app 依赖。

原 app 测试文件只删除上述3项，所有组合／恢复／raw truth 场景完整保留。生产 compactor 前缀与原源码格式化参考一致；app reduction 全文件与“只删除无人使用的转发函数／结果类型”的参考一致，其他恢复测试全文件与“只删除3项纯测试”的参考一致。活动 crates/bins/scripts/packaging 中，旧 app 函数／结果类型零命中；脚本没有迁入的单例名称过滤消费者，无需更新命令清单。

## 核心验证

共同参数：`--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`，harness 串行；单例另加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-tool-projection-private-red.log) | `-p zen-agent-adapters --lib tools::output_compactor::tests::tool_result_hard_truncate_projection_redacts_secret_like_prefix`：临时令真实 preview sanitizer 原样返回；exit101，0 PASS／1 FAIL，原断言实际发现 `raw-m2-secret`，不是编译错误 |
| [unit GREEN](logs/t13-tool-projection-private-green.log) | 恢复 sanitizer 后，`-p zen-agent-adapters --lib tools::output_compactor::tests`：exit0，3 PASS／0 FAIL／0 ignored，非零发现 |
| [Port integration](logs/t13-tool-projection-private-port.log) | `-p zen-agent-app --test compression_recovery_smoke tool_output_compactor_invalid_json_uses_bounded_sanitized_fallback`：exit0，1 PASS／0 FAIL；实际 compactor Port 保持 HardTruncate、明确 degraded reason、秘密不回显与原长度断言 |
| [raw truth integration](logs/t13-tool-projection-private-truth.log) | `-p zen-agent-app --test compression_recovery_smoke deterministic_tool_projection_preserves_raw_tool_truth`：exit0，1 PASS／0 FAIL；实际 session submit 后，原始 ToolCallCompleted 保留原正文且不混入截断标记，独立投影存储保留 HardTruncate tier |

最终5项独立核心场景通过。源码对照、消费者去向及 SHA256 见 [manifest](tool-projection-private-manifest.json)。没有运行整个 compression recovery／adapters 回归，也未重复未变的 Memory quality、Frontier、semantic、C07、CLI 或真实模型矩阵。

定向格式检查及 whitespace 检查通过；已有编译 warning 保留。按用户要求作者自审，无子代理。M2-T1 本项完成，下一步 service ecosystem mapper，再核对剩余消费者与完整出口；T4.4 继续延期，父任务完成计数不增加。
