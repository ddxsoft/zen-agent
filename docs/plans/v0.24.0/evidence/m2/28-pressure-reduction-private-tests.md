# M2-T1 pressure guard／reduction stage 纯测试归属与零引用根导出收敛

日期：2026-11-20；起点 `63359a15`。在当前 master 顺序执行，无子代理。将 `compression_recovery_smoke`（7项）、`submit_prompt_smoke`（5项）和 `composable_reduction_pipeline_smoke`（4项）中合计16项纯场景及2个仅该批使用的 `tool_messages`／`task_fact_events` 数据fixture迁回所属私有模块：`session/reduction/guard.rs::tests`（1项）、`session/workflow/submit_prompt.rs::tests`（1项）与 `session/reduction/mod.rs::tests`（14项），完整保留66处assert、原输入及分支。

覆盖：连续3次压缩失败后guard禁用并映射breaker为Open、LLM compaction压力门禁阈值判定、replay基线阻止重复microcompact、apply plan将source range映射至target、生产流水线按百分比而非原始units触发、软阈值优先microcompact及无可用工具区间时回退deterministic autocompact、guard-linked流水线连续失败禁用、noop orchestrator记录shadow统计及默认apply metadata、生产reduction上下文携带projection与guard状态、reduction结果合并至prompt trace、三种stage adapter输出契约以及replay覆盖区间仅跳过受影响stage。

删除12个仅供上述纯场景使用的根测试包装函数及重导出：`apply_context_guard_failures_for_test`、`llm_compaction_pressure_gate_allows_for_test`、`replay_sequence_guard_for_test`、`build_reduction_apply_plan_for_test`、`reduce_messages_with_production_pressure_for_test`、`run_guard_linked_pipeline_fixture_for_test`、`guard_linked_pipeline_failure_fixture_for_test`、`reduce_messages_noop_for_test`、`inspect_production_reduction_context_for_test`、`merge_production_reduction_trace_for_test`、`adapt_tool_projection_reload_stage_for_test`、`adapt_microcompact_stage_for_test`、`adapt_deterministic_autocompact_stage_for_test`、`accumulate_stage_controls_for_test`（共14项函数导出／别名，其中13项由 `session::reduction` 重导出、1项由 `session::workflow::submit_prompt` 重导出），移除根类型重导出 `StageAccumulationTestOutcome` 及5个全仓零外部引用的根类型别名 `FrontierAttemptIdentityForTest`、`PreparedBoundedReplayForTest`、`PreparedFrontierInvocationForTest`、`SelectedFrontierMessagesForTest`、`PreparedConstrainedProcessForTest`，合计收敛 `crates/zen-agent-app/src/lib.rs` 根导出 **20项**；同时将 `session/reduction/pipeline.rs` 的 `reduce_fixture_for_test` 与 `GuardLinkedPipelineFixtureResult` 收敛至 `#[cfg(test)]`。`ProductionReductionContextTestOutcome` 因仍供 `production_reduction_context_from_prompt_trace_for_test` 集成场景使用而保留。

## 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；运行用例时加 `-- --test-threads=1`，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-pressure-reduction-private-red.log) | `--lib session::reduction::guard::tests::guard_disables_compaction_after_three_failures -- --exact`；临时跳过 `bridge_guard_state_to_llm_breaker` 在 `compaction_disabled` 时的 Open 转换，原断言捕获 `left: "closed", right: "open"`；exit101，0 PASS／1 FAIL |
| [reduction unit GREEN](logs/t13-pressure-reduction-private-green.log) | 恢复原逻辑，`--lib session::reduction::`；exit0，15 PASS／0 FAIL／0 ignored |
| [pressure gate unit GREEN](logs/t13-pressure-gate-private-green.log) | `--lib session::workflow::submit_prompt::tests`；exit0，1 PASS／0 FAIL／0 ignored |
| [recovery core](logs/t13-pressure-reduction-recovery-core.log) | `--test compression_recovery_smoke hard_limit_with_disabled_compaction_returns_context_exhausted -- --exact`；exit0，1 PASS |
| [submit core](logs/t13-pressure-reduction-submit-core.log) | `--test submit_prompt_smoke submit_prompt_runs_guard_linked_pipeline_when_new_stages_enabled -- --exact`；exit0，1 PASS |
| [pipeline core](logs/t13-pressure-reduction-pipeline-core.log) | `--test composable_reduction_pipeline_smoke pipeline_applies_projection_reload_then_microcompact_in_one_invocation -- --exact`；exit0，1 PASS |
| [import compile](logs/t13-pressure-reduction-import-compile.log) | 将3个仅测试使用的导入收敛至 `#[cfg(test)] mod tests` 并对齐 `lib.rs` 折行后，`--test compression_recovery_smoke --no-run` 编译确认 exit0 |

最终19项独立核心场景（16项私有单测 + 3项集成核心）通过，阈值变异已恢复；非测试构建无新增 `unused_imports` 警告，收敛包装后暴露的 `bridge_guard_state_to_llm_breaker`、`NoopContextReductionOrchestrator` 等 `dead_code` 警告保留至 T3/T5/T7 领域审阅。去向见 [consumers](pressure-reduction-private-consumers.json)，源码／日志摘要见 [manifest](pressure-reduction-private-manifest.json)。

本项（批 A）完成，T1 仍进行中；下一步（批 B）核对 M0 点名符号 `recall_memory_on_demand_for_test` 及 `scheduler/stewardship` 等纯函数族。T2 未开放，T4.4 延期，implementation_complete／release_ready 保持 false。
