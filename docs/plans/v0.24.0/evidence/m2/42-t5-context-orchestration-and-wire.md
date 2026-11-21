# M2-T5：上下文编排、故障隔离与 Wire 契约收敛证据

- **日期**：2026-11-21
- **父任务**：`M2-T5`（上下文编排、故障隔离与 Wire，对应设计决策 `RD07`）
- **前置提交**：`86dd2b07`（M2-T4 完成基线）；Batch A 提交 `31adce29`
- **环境与构建参数**：Windows 10 x64 / Rust 1.99.1，`--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`，`-- --test-threads=1`

---

## 1. 四故障域（容量/Guard、LLM Compaction、Frontier Store、Semantic Fold）键、触发、恢复与回退矩阵

| 故障域 | 持久化表 & 作用域状态键 | 触发条件 & 阈值 | 冷却与恢复语义 | 中性观测（不累计失败） | 回退策略与隔离边界 |
|---|---|---|---|---|---|
| **容量 / Context Guard & Final Hard Limit** | `context_guard_states`（主键 `session_id`）+ 无状态 `FinalGuardDecision` | (1) `consecutive_compaction_failures >= max_consecutive_compaction_failures` 置 `compaction_disabled = true`；(2) `compaction_disabled && utilization_pct >= hard_limit_percent` → `ReductionOutcome::ContextExhausted`；(3) `evaluate_final_hard_limit`：`total_input_units > hard_input_limit_units`（有剩余阶段 → `ContinueReduction`，无 → `ContextExhausted`） | 仅 `record_compaction_success` 复位 `consecutive_compaction_failures = 0` 与 `compaction_disabled = false`；Final Guard 每次 attempt 独立按单位重评 | `record_observation` 仅刷新利用率，不改变失败计数或熔断状态 | 超硬限 fail-closed 阻断 provider 调用（`ProviderAttemptPreparationError::FinalGuard`）；绝不修改 LLM、Frontier Store 或 Semantic Fold 熔断表 |
| **LLM Compaction Breaker** | `llm_compaction_breakers`（主键 `session_id`；尝试记录携带 `provider_label` / `model_label`） | 瞬态错误（`ProviderTimeout` / `ProviderUnavailable`）累计 `>= failure_threshold`（默认 3）→ `Open(ConsecutiveFailures)`；严重/安全错误（`ProviderAuthFailed` / `ProviderPromptTooLong` / `UnsafeOutput` / `OutputOversize` / `CostOverrun`）或 `HalfOpen` 探针失败 → 立即 `Open` | `Open` 经过 `open_cooldown_seconds`（默认 60s）后允许单次 `ProbeHalfOpen`；探针成功 → `Closed` 归零；探针失败 → 立即回 `Open` | `SkipDisabled`（`operator_disabled`）、`SkipOpen`（`breaker_open` / `half_open_probe_in_progress`） | 回退到确定性摘要（`LlmCompactionMode::Fallback`），零 provider 调用；不污染 Frontier Store 或 Semantic Fold 熔断器 |
| **Frontier Store Breaker** | `frontier_store_breakers`（主键 `session_id`） | 仅真实存储故障 `Failure(TransactionFailed / CommitFailed / ProjectionReadFailed / RepairFailed)` 累计 `>= failure_threshold`（默认 3）或 `HalfOpen` 探针失败 → `Open` | `Open` 经过 `open_cooldown_seconds`（默认 60s）后允许单次 `HalfOpen` 探针；成功 → `Closed` 归零；失败 → 立即回 `Open` | `Conflict`（CAS 竞争）、`Rejected`（校验拒绝）、`OperatorDisabled` 恒为中性 | 返回 `BreakerOpen` / `StoreReadDegraded` / `StoreCommitDegraded`，回退至独立校验通过的 `Ephemeral` 或 `PreFrontier`；不污染 Context Guard、LLM 或 Semantic Fold 熔断器 |
| **Semantic Fold Breaker** | `semantic_fold_breakers`（6 元组复合主键：`(workspace_id, route_id, provider_id, model_id, data_processing_policy_id, data_processing_policy_revision)`） | 仅可计数语义渲染故障（`Timeout` / `ProviderFailure` / `UnsafeOutput` / `OutputOversize` / `UnexpectedToolCall`）累计 `>= breaker_failure_threshold`（默认 3）或 `HalfOpen` 探针失败 → `Open`；身份漂移 fail-closed 报错拒绝 | `Open` 经过 `breaker_cooldown_seconds`（默认 60s）后允许单次 `HalfOpen` 探针；成功 → `Closed` 归零；失败 → 立即回 `Open` | `PolicyDenied`、`DuplicateCandidate`、`NoMeasurableBenefit`、`StoreFault`、`OperatorDisabled` 恒为中性 | 始终精确回退到已校验的确定性 `FrontierCandidateDraft`；Semantic Store 读写故障返回 `BreakerStoreReadFailed` / `BreakerStoreWriteFailed` 并回退确定性草案，且按 6 元组严格隔离（不同 workspace/route/provider/model/policy 互不影响） |

---

## 2. 上下文公共编排与 Wire 契约收敛变更

### 2.1 Batch A：上下文公共编排与四故障域隔离（`31adce29`）

1. **`crates/zen-agent-app/src/session/context_planning/preparation.rs`**：
   - 抽取共享编排函数 `plan_render_and_trace(...)`：统一执行 `plan_context` → `render_context_plan` → `remeasure_context_plan` → `ContextPlanningShadowTrace::planned(...)` 及耗时度量。
   - 消除 `prepare_provider_attempt` 在模式分派前的无条件 `plan_context` 调用（`Legacy` 模式零冗余规划）以及 `Shadow` 模式通过 `compute_context_planning_shadow` 重复执行第二遍 `provider_seed` / `resolve_provider_request_envelope` / `plan_context` 的冗余路径。
   - 退役无外部消费者的重复入口 `compute_context_planning_shadow` 及 `trace.rs` 中仅被该重复入口调用的 `ContextPlanningShadowTrace::envelope_invalid` / `envelope_error_reason`（`zen-agent-app (lib)` 警告数由 26 降至 25，0 新增）。
   - 保留 `Legacy` / `Shadow` / `Planned` 三种模式的请求选择、错误分类及最终 `evaluate_final_hard_limit` 强制拦截。
2. **`crates/zen-agent-app/src/session/reduction/pipeline.rs` & `stages/transcript_llm_autocompact.rs`**：
   - 公开 `pub(crate) fn event_sequence_range` 并让 `transcript_llm_autocompact.rs` 直接复用，消除重复序列区间计算函数。
   - 抽取 `is_range_covered_by_replay_baseline` 统一 replay guard 与 `DeterministicAutocompact` 的基线覆盖判定，同时保留 `utilization_percent(state.current_estimated_input_units, max_units)` 字面契约、4 阶段顺序与 `remaining` 计数（`3 → 2 → 1 → 0`）。
   - 新增 `t5_context_orchestration_tests`（2 项）与 `t5_fault_isolation_and_pipeline_tests`（2 项，含同 SQLite 实例下四故障域并发/交替故障注入与独立恢复验证）。

### 2.2 Batch B：Wire 回归保护与纯映射精简

1. **`crates/zen-agent-domain/src/context_evidence_wire.rs`**：
   - 将 `try_project_context_evidence` 拆分为 `project_final_guard_wire`、`project_budget_wire`、`project_assembly_wire`、`project_reduction_wire`、`project_semantic_fold_wire`、`project_frontier_wire`、`project_recall_wire`、`project_calibration_wire` 分节纯映射函数，所有输出统一经 `sanitize_and_validate_wire_v2` 校验与脱敏，绝不绕过 Wire 直接序列化领域对象。
   - 在 `sanitize_semantic_fold_wire` 中复用 `SemanticFoldRuntimeMode::parse_canonical`、`SemanticFoldAttemptState::parse_canonical`、`SemanticFoldFallbackReason::parse_canonical`、`SemanticCostState::parse_canonical`、`SemanticPolicyDecision::parse_canonical`，消除手写重复字符串白名单数组与每次调用的 `Vec` 堆分配。
2. **`crates/zen-agent-app/src/session/snapshot.rs`**：
   - 抽取 `normalize_reason_vec` 统一 `reduction` 三组原因列表（`applied_stages` / `skipped_reasons` / `degraded_reasons`）的未知值降级归一化。
   - 新增 `t5_wire_snapshot_tests`（2 项）覆盖含 `semantic_fold` 的持久化 V2 事件、未知原因归一化及损坏 V2 回退 legacy flat 字段对账。
3. **`crates/zen-agent-domain/tests/v0192_m4_context_evidence_wire_smoke.rs`**：
   - 新增 `root_byte_budget_rejects_combined_sections_over_8192_bytes_fail_closed`（单段均 ≤ 2048B、总包 > 8192B 触发 `RootTooLarge`）、`domain_projection_never_bypasses_wire_identifier_and_secret_redaction`（领域对象含敏感/控制字符/超长标识符被拦截且不回显密钥）、`wire_projection_is_modularized_and_uses_canonical_domain_parsers`（3 项，使该目标由 9 项扩充至 12 项）。

---

## 3. TDD RED → GREEN 与验证结果

### 3.1 RED 阶段记录

1. **Batch A RED**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- t5_context_orchestration_tests t5_fault_isolation_and_pipeline_tests --test-threads=1`
   - 在重构前，`preparation_uses_single_shared_plan_render_orchestration_without_duplicate_shadow_recompute` 与 `pipeline_shares_event_sequence_range_and_replay_coverage_helpers_without_duplication` 按预期失败（尚未抽取 `plan_render_and_trace` / `pub(crate) fn event_sequence_range` / `is_range_covered_by_replay_baseline`）。
2. **Batch B RED**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-domain --test v0192_m4_context_evidence_wire_smoke -- --test-threads=1`
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- t5_wire_snapshot_tests --test-threads=1`
   - 在重构前，`wire_projection_is_modularized_and_uses_canonical_domain_parsers` 与 `snapshot_and_context_evidence_share_clean_wire_mapping_helpers` 按预期失败。

### 3.2 GREEN 阶段与核心验证汇总

| 验证命令 / 目标 | 结果 | 说明 |
|---|---|---|
| `cargo test -p zen-agent-app --lib -- t5_context_orchestration_tests t5_fault_isolation_and_pipeline_tests t5_wire_snapshot_tests frontier_store_breaker llm_compaction_breaker semantic_fold::breaker --test-threads=1` | **`15 passed; 0 failed`** | 覆盖全部 M2-T5 新增单测与三套 breaker 状态机单测 |
| `cargo test -p zen-agent-domain --test v0192_m4_context_evidence_wire_smoke --test v0192_m4_context_evidence_contract -- --test-threads=1` | **`12 passed; 0 failed`** + **`7 passed; 0 failed`** | 覆盖脱敏安全语料、单段 2048B / 总包 8192B 字节预算、领域对象防绕过、未知原因隔离、V2/legacy 对账与 schema 契约 |
| `cargo test -p zen-agent-app --test composable_reduction_pipeline_smoke --test compression_recovery_smoke --test provider_attempt_preparation_smoke --test final_context_guard_smoke --test context_planning_promotion_smoke --test global_context_planner_smoke -- --test-threads=1` | **`11/11`**, **`43/43`**, **`7/7`**, **`2/2`**, **`3/3`**, **`13/13`**（共 **`79 passed; 0 failed`**） | 缩减管线、压缩恢复、attempt 准备、最终硬限、全局规划器全部通过 |
| `cargo test -p zen-agent-app --test v0192_m4_context_evidence_characterization_smoke --test v0192_m4_context_evidence_runtime_smoke --test v0192_m4_context_evidence_snapshot_smoke --test v0192_m5_semantic_evidence_smoke --test v0192_m5_semantic_fault_safety_smoke --test v0192_m5_semantic_runtime_smoke --test bounded_frontier_workflow_smoke -- --test-threads=1` | **`4/4`**, **`2/2`**, **`5/5`**, **`2/2`**, **`4/4`**, **`5/5`**, **`6/6`**（共 **`28 passed; 0 failed`**） | 上下文证据双写/快照/降级、语义折叠故障安全与运行时、有界 Frontier 全部通过 |
| `cargo test -p zen-agent-app --test v024_frontier_fact_retention_smoke --test v024_frontier_projection_budget_smoke --test v024_evidence_derivation_smoke --test v024_semantic_scope_smoke -- --test-threads=1` | **`4/4`**, **`3/3`**, **`6/6`**, **`13/13`**（共 **`26 passed; 0 failed`**） | M1 已验证的 Frontier 事实保留、预算与语义分区契约 100% 保持 |
| `cargo test -p zen-agent-app --test runtime_architecture_smoke -- --test-threads=1` | **`236 passed; 0 failed; 1 ignored`** | 架构边界、依赖守卫及 `!retry.contains("compute_context_planning_shadow(")` 全部通过 |
| `cargo test -p zen-agent-client --test v0192_m4_context_evidence_client_smoke -- --test-threads=1` | 沙箱内 **`2 passed; 1 failed`**（`real_client_maps_full_partial_unknown_future_and_legacy_replies` 因沙箱禁止 `127.0.0.1` loopback 连接报 `Unreachable`；纯契约与快照映射 2 项通过） | 既有沙箱网络隔离限制，非代码回归 |
| `cargo test -p zen-agent-adapters --test sqlite_context_evidence_compat_smoke -- --test-threads=1` | **`0 passed; 1 failed`**（`Error: team.migration_required`） | 既有 v0.19.2 历史 SQL fixture 缺少 v0.20 team 迁移表门槛（与 M0 基线建档一致，非 M2-T5 引入） |
| `cargo check --workspace --lib --bins` | **`exit 0`** | `zen-agent-app (lib)` 警告数由 26 降至 **25**（0 新增） |

---

## 4. 出口判定

- 容量守卫、LLM Compaction、Frontier Store 与 Semantic Fold 四个故障域的作用域键（含 `provider`/`model`/`workspace`/`route`/`policy`）、触发阈值、冷却恢复与回退矩阵已完整验证且互不扩散。
- `prepare_provider_attempt` 与 `reduce_with_guard_linked_pipeline` 共享公共编排，保留 `Legacy`/`Shadow`/`Planned` 模式选择、M1 事实保留与最终硬限，仅退役零消费者的 `compute_context_planning_shadow` 重复路径。
- Wire 脱敏、标识符校验、单段 2048B / 总包 8192B 字节预算、未知值降级与旧持久化载荷兼容回归完备，分节纯映射模块化且未直接序列化领域对象绕过边界。
- **M2-T5 父任务出口审查通过（M2 5/7，全版 12/21）**。
