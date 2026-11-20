# M2-T1 on-demand recall 转发器清理及 memory／scheduler 纯测试归属

日期：2026-11-21；起点 `423d184c`。在当前 master 顺序执行，无子代理。完成 M0 点名符号 `recall_memory_on_demand_for_test` 核对及 `MemoryAppService` 无职责1行测试转发器清理，并将 `diagnostics_runtime_smoke`（2项）、`follow_up_scheduler_smoke`（6项）与 `scheduler_time_semantics_smoke`（全部12项）合计 **20项纯场景（84处assert）** 迁回所属私有模块，同时退役已全部内聚的 `crates/zen-agent-app/tests/scheduler_time_semantics_smoke.rs`。

## 1. M0 点名符号 `recall_memory_on_demand_for_test` 与 `MemoryAppService` 转发器处置

- `memory/workflow/on_demand_recall.rs::tests` 已内聚2项纯单测（`on_demand_recall_rejects_unbounded_or_invalid_input`、`on_demand_recall_projects_metadata_without_raw_content`），覆盖查询输入边界拒绝与无正文元数据投影。
- `crates/zen-agent-app/src/memory/service.rs` 中 `MemoryAppService` 的 `recall_memory_on_demand_for_test`、`inspect_memory_quality_for_test`、`list_latest_memory_importance_for_test` 均是对已公开同名正式方法 `recall_memory_on_demand`、`inspect_memory_quality`、`list_latest_memory_importance` 的1行重复转发。
- 将 `memory_context_smoke`（6处）、`tool_registry_runtime_smoke`（1处）、`v0223_semantic_memory`（1处）和 `diagnostics_runtime_smoke`（2处）共10处调用直接切换至正式公开方法，并删除 `MemoryAppService` 上上述3个冗余 `*_for_test` 方法。

## 2. Memory Privacy／Hybrid Recall Gate 与 Scheduler／Stewardship 纯测试内聚

- `memory/privacy.rs::tests`（1项，11处assert）：从 `diagnostics_runtime_smoke` 迁入 `embedding_privacy_boundary_denies_uncommitted_and_secret_remote_queries`，整块移除 `lib.rs` 中7项 `memory::privacy` 根导出（`evaluate_embedding_query_privacy_for_test`、`evaluate_memory_embedding_content_privacy_for_test`、`EmbeddingQueryPrivacyDecision`、`EmbeddingQueryPrivacyInput`、`MemoryEmbeddingContentPrivacyInput`、`MemoryEmbeddingContentSourceKind`、`MemoryEmbeddingPrivacyDecision`）。
- `app/services/memory.rs::quality_tests`（1项，18处assert）：从 `diagnostics_runtime_smoke` 迁入 `hybrid_recall_gate_requires_policy_candidate_ready_and_triage`，移除 `lib.rs` 中2项根导出（`build_hybrid_recall_gate_decision_for_test`、`HybridRecallGateInput`；保留仍有消费者的 `HybridRecallGateDecision`、`HybridRecallTriageEvidenceInput`）。
- `stewardship/workflow/schedules.rs::tests`（8项，32处assert）：从 `follow_up_scheduler_smoke`（6项）与 `scheduler_time_semantics_smoke`（2项）迁入自然语言日程解析、UTC 下次到期计算及无副作用运行预览纯场景，移除 `schedules.rs` 与 `lib.rs` 中3项测试包装函数（`build_schedule_run_preview_for_test`、`compute_next_due_after_for_test`、`parse_schedule_intent_text_for_test`）。
- `scheduler/recurrence.rs::tests`（10项，23处assert）：从 `scheduler_time_semantics_smoke` 迁入时区墙钟、夏令时跳变／重迭、固定偏移、月末跳月、五段Cron列表／步长／拒绝扩展及missed-run有界扫描纯场景，移除 `lib.rs` 中4项根导出（`evaluate_missed_runs_for_test`、`recurrence_upcoming_for_test`、`MissedRunEvaluation`、`ScheduleTimeAdjustment`；保留仍供 `follow_up_scheduler_smoke::activation_recalculates_a_stale_due_with_the_shared_calculator` 集成场景使用的 `recurrence_next_after_for_test`），并删除已无剩余用例的 `tests/scheduler_time_semantics_smoke.rs`。
- 本批合计收敛 `crates/zen-agent-app/src/lib.rs` 根导出 **16项**，删除 `MemoryAppService` 冗余 `*_for_test` 方法 **3项**。

## 3. 限定验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；运行用例加 `-- --test-threads=1`，单例加 `--exact`。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-memory-scheduler-private-red.log) | `--lib memory::privacy::tests::embedding_privacy_boundary_denies_uncommitted_and_secret_remote_queries -- --exact`；临时放行 `evaluate_memory_embedding_content_privacy` 非 `CommittedMemory` 来源，原断言 `assert!(!denied.allowed)` 失败；exit101，0 PASS／1 FAIL |
| [memory unit GREEN](logs/t13-memory-privacy-gate-private-green.log) | 恢复原逻辑，`--lib memory::`（17项，含 `privacy::tests` 1项与 `on_demand_recall::tests` 2项）及 `--lib app::services::memory::quality_tests::hybrid_recall_gate_requires_policy_candidate_ready_and_triage -- --exact`（1项）；exit0，合计18 PASS／0 FAIL |
| [scheduler unit GREEN](logs/t13-scheduler-private-green.log) | `--lib stewardship::workflow::schedules::tests`（8项）及 `--lib scheduler::recurrence::tests`（10项）；exit0，合计18 PASS／0 FAIL |
| [integration core](logs/t13-memory-scheduler-integration-core.log) | 5个受影响集成目标的6项核心场景（`on_demand_recall_uses_existing_store_and_returns_bounded_citations`、`importance_proposal_skips_duplicate_pending_learning_intent`、`on_demand_recall_uses_service_owned_importance_breakdown`、`product_on_demand_preserves_caller_limit_with_semantic_backend`、`hybrid_recall_planner_preserves_fts_when_gate_denied_and_combines_when_allowed`、`activation_recalculates_a_stale_due_with_the_shared_calculator`）；exit0，6 PASS／0 FAIL |

去向见 [consumers](memory-scheduler-private-consumers.json)，源码／日志摘要见 [manifest](memory-scheduler-private-manifest.json)。本项（批 B）完成，T1 仍进行中；下一步（批 C）建立剩余组合集成夹具及 `grpc_smoke` 28项历史失败的显式保留／交接台账。T2 未开放，T4.4 延期，implementation_complete／release_ready 保持 false。
