# M3-T3 作业执行与恢复公共机制及旁路解绑验证证据

- 对应任务：`M3-T3`（`M3-T3.1`、`M3-T3.2`、`M3-T3.3`，RD09）
- 分支：`master`
- 目标目录：`target/v024-m1/win10-x64-rust1991/default`
- 平台：Windows 10 x64 (`rustc 1.99.1`)

---

## 1. M3-T3.1：三类作业原生状态与幂等策略映射及公共判据提取

### 1.1 原生状态与幂等策略映射表（保留各作业持久化枚举与错误码，不强行统一）

| 维度 | `background_jobs` | `scheduled_automation_runs`（stewardship） | `maintenance_jobs` |
|---|---|---|---|
| **业务/原生状态列** | `lifecycle_state` (`PENDING`/`RUNNING`/`SUCCEEDED`/`FAILED`/`CANCELED`) + `execution_state` (`READY`/`CLAIMED`/`EXECUTING`/`SUCCEEDED`/`RETRY_SCHEDULED`/`DEAD_LETTERED`/`RECOVERY_REQUIRED`/`CANCELED`) | `state` (stewardship 业务态) + `action_state` (`RESERVED`/`EXECUTING`/...) + `execution_state` (`READY`/`CLAIMED`/`EXECUTING`/`SUCCEEDED`/`RETRY_SCHEDULED`/`DEAD_LETTERED`/`RECOVERY_REQUIRED`/`CANCELED`) | `lifecycle_state` (`PENDING`/`RUNNING`/`SUCCEEDED`/`FAILED`/`RECOVERY_REQUIRED`)；**保留原生单列生命周期，不引入不存在的 `CLAIMED`/`EXECUTING` 两阶段** |
| **租约与 Fencing** | `claimed_by`, `lease_expires_at`, `fencing_token`；CAS 比较返回 `SchedulerMutationOutcome::{Applied, StaleFence, InvalidState, NotFound}` | `claimed_by`, `lease_expires_at`, `fencing_token`；CAS 比较返回 `SchedulerMutationOutcome::{Applied, StaleFence, InvalidState, NotFound}` | `claimed_by`, `lease_expires_at`, `fencing_token`；CAS 比较返回原生 `SchedulerMutationOutcome` 并维持事务内原子边界 |
| **过期恢复输入：幂等能力** | 统一按 `SchedulerEffectIdempotency::UnknownOrNonIdempotent` 处理 | `SCOPED_TOOL_EXECUTION` → `UnknownOrNonIdempotent`；其他自动化动作 → `IdempotentOutcomeUnknown` | `job_type == "memory_fts.backfill"` → 已知幂等 (`is_known_idempotent_job = true`)；其他类型 → 未知副作用 (`is_known_idempotent_job = false`) |
| **过期恢复决策** | `CLAIMED` 且 `attempt_count < max_attempts` → `RETRY_SCHEDULED` (`scheduler.recovery.lease_expired_before_effect`)；`attempt_count >= max_attempts` → `DEAD_LETTERED`；`EXECUTING` → `RECOVERY_REQUIRED` (`scheduler.recovery.non_idempotent_outcome_unknown`)，严禁自动重跑 | `CLAIMED` 按预算转 `RETRY_SCHEDULED` / `DEAD_LETTERED`；`EXECUTING` → `RECOVERY_REQUIRED`（`SCOPED_TOOL_EXECUTION` 记 `non_idempotent_outcome_unknown`，其余记 `idempotent_outcome_unknown`） | 已知幂等回填 + payload 合法 → `RequeuePending` (`PENDING`，保留 `maintenance.backfill.lease_expired_requeued`)；已知幂等回填 + payload 非法 → `FailInvalidPayload` (`FAILED`，`INVALID_INPUT`)；未知类型 → `RecoveryRequired` (`RECOVERY_REQUIRED`，保留 `OUTCOME_UNKNOWN`) |

### 1.2 提取的公共判据与接入点

- `crates/zen-agent-domain/src/scheduler.rs`（通过 `crates/zen-agent-domain/src/lib.rs` 导出）：
  - `SchedulerEffectIdempotency`、`ExpiredLeaseRecoveryInput`、`ExpiredLeaseRecoveryDecision`、`MaintenanceExpiredRecoveryDecision`
  - `validate_scheduler_claim_bounds(...)`：统一校验 `holder_id`、`limit ∈ 1..=100`、`max_attempts > 0`、`lease_ttl > 0`、`execution_timeout > 0`。
  - `classify_scheduler_fence_miss(...)`：统一 `claimed_by` / `fencing_token` 失配判 `StaleFence`，持有人与 token 一致但状态不符判 `InvalidState`。
  - `evaluate_expired_lease_recovery(...)`：显式接收 `execution_state`、`attempt_count`、`max_attempts`、`effect_idempotency`，输出 `RetryScheduled` / `DeadLettered` / `RecoveryRequired` / `NotRecoverable`。
  - `evaluate_expired_maintenance_recovery(is_known_idempotent_job, payload_valid)`：显式编码 `RequeuePending` / `FailInvalidPayload` / `RecoveryRequired`。
- 接入适配层与监督层：
  - `crates/zen-agent-adapters/src/sqlite/background_job_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/stewardship_store.rs`
  - `crates/zen-agent-adapters/src/sqlite/maintenance_job_store.rs`
  - `crates/zen-agent-app/src/scheduler/supervisor.rs`（新增 `supervisor_shutdown_preserves_in_flight_leases_on_grace_timeout` 单测覆盖 `Drained` 与 `TimedOutWithLeasesPreserved` 及 `scheduler.shutdown.leases_preserved`）

### 1.3 M3-T3.1 RED → GREEN 验证记录

1. **领域单测 RED → GREEN**（`zen-agent-domain --lib scheduler::tests`）：
   - RED：写入 4 项单测（`claimed_crash_before_begin_execution_schedules_bounded_retry_or_dead_letters`、`executing_crash_with_unknown_side_effect_enters_recovery_required_and_never_auto_reruns`、`stale_worker_heartbeat_complete_and_fail_after_lease_recovery_are_rejected_with_stale_fence`、`maintenance_expired_recovery_separates_idempotent_invalid_and_unknown_effects`）时编译报错未定义符号。
   - GREEN：`cargo test --locked --offline -j1 -p zen-agent-domain --target-dir target/v024-m1/win10-x64-rust1991/default --lib scheduler::tests -- --nocapture --test-threads=1` → **`4 passed; 0 failed`**。
2. **Supervisor 停机单测**：
   - `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib scheduler::supervisor::tests -- --nocapture --test-threads=1` → **`1 passed; 0 failed`**（`supervisor_shutdown_preserves_in_flight_leases_on_grace_timeout` 验证宽限期内 `Drained` 与超时 `TimedOutWithLeasesPreserved`、`last_error_code == Some("scheduler.shutdown.leases_preserved")`、`executed_count == 0`）。
3. **适配器调度/后台/运维/maintenance 回归**：
   - `sqlite_background_job_runtime_smoke` → **`2 passed; 0 failed`**
   - `sqlite_scheduler_operations_smoke` → **`7 passed; 0 failed`**
   - `v024_maintenance_store_smoke` → **`6 passed; 0 failed`**（含 `v024_t51_two_claimers_and_stale_completion_are_fenced`、`v024_t51_running_backfill_recovers_but_unknown_effect_does_not`、`v024_t51_malformed_payload_is_terminal_and_batch_continues`）
   - `sqlite_scheduler_claim_smoke` → **`8 passed; 1 failed`**（既有基线失败：`legacy_running_without_lease_is_migrated_to_recovery_required` 在 raw pre-v0.20 SQLite fixture 上触发 `Error: team.migration_required`，与本次重构无关，如实记录不掩盖）
4. **应用层恢复与 maintenance 运行时回归**：
   - `background_job_recovery_smoke` → **`6 passed; 0 failed`**
   - `v024_maintenance_runtime_smoke` → **`5 passed; 0 failed`**
5. **真实子进程崩溃恢复回归（`zen-agent-service`）**：
   - 沙箱内运行因 Windows 沙箱阻止子进程 `127.0.0.1` loopback gRPC 就绪探测超时；按沙箱规则对该单条命令启用 `BypassSandbox: true` 运行：
   - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v024_maintenance_process_smoke -- --nocapture --test-threads=1` → **`4 passed; 0 failed`**（`owned_process::spawn_in_private_console`、`schema_transaction_child`、`v024_t54_current_baseline_upgrade_interruption_and_restore`、`v024_t54_service_startup_executes_and_recovers_maintenance` 全绿）。

---

## 2. M3-T3.2：后台旁路作业伪 `TaskRecord` 生命周期解绑与显式授权上下文

### 2.1 根因与契约实现

- **暴露的真实缺陷（RED）**：
  1. `crates/zen-agent-app/src/app/services/task/background_jobs.rs` 此前仅排除 `memory_evidence.*`，未将 `memory_deposition.threshold_check` 与 `memory_deposition.archivist` 纳入 sidecar 路径；导致每次阈值检查/归档执行都会驱动 `TaskRecord`（`PLANNED -> EXECUTING -> COMPLETED`）并向用户会话 transcript 注入伪 `AssistantTurnCompleted`（空字符串）事件；失败路径（`persist_claim_failure`）若关联了 `WAITING_APPROVAL` 用户任务还会把用户任务误转 `FAILED`。
  2. 新增测试 `archivist_and_threshold_sidecar_jobs_authorize_without_hijacking_session_task_or_transcript` 首次运行即触发 RED：`sidecar memory_deposition jobs must not inject fake items into user transcript (left: 4, right: 2)`。
  3. 既有测试 `tool_approval_runtime_smoke::memory_evidence_background_job_does_not_steal_waiting_approval_task` 在 M1-T5.3 实施真实证据推导后因未写入 `mev:test` chunk 导致 `memory.derivation.no_eligible_chunks`（`failed_job_count == 1`）；同步为该夹具补入合法 `Admitted/Accepted` chunk 后按真实推导路径通过验证。
- **领域与服务实现（GREEN）**：
  - `crates/zen-agent-domain/src/background_job.rs`（经 `lib.rs` 导出）：新增 `BackgroundJobExecutionClass::{UserTask, Sidecar}` 与 `BackgroundJobExecutionIdentity`，提供 `BackgroundJobRecord::execution_class()`、`is_sidecar()`、`is_legacy_sidecar_pseudo_task(task)`、`drives_task_lifecycle(task)`、`can_fail_task(task)`。
  - `crates/zen-agent-app/src/app/services/task/background_jobs.rs`：新增 `authorize_claimed_background_job(&self, job, anchor_task)`，显式绑定 `(background_job_id, job_type, execution_class, session_id, workspace_id, anchor_task_id, drives_task_lifecycle)`，保留 `restore_execution_actor` + `authorize_execution`（越权拒绝 `team.execution.denied`）、`BackgroundJobStarted`/`BackgroundJobCompleted` 审计事件、`task_id` 外键/查询与既有 `"memory archivist ..."` 历史伪任务记录兼容；所有 `memory_evidence.*` 与 `memory_deposition.*` sidecar 作业以及历史伪任务均 `drives_task_lifecycle == false` 且 `can_fail_task == false`。

### 2.2 M3-T3.2 验证记录

- `cargo test --locked --offline -j1 -p zen-agent-domain --target-dir target/v024-m1/win10-x64-rust1991/default --lib background_job::tests -- --nocapture --test-threads=1` → **`1 passed; 0 failed`**
- `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test background_job_runtime_smoke --test background_job_recovery_smoke -- --nocapture --test-threads=1` → **`background_job_recovery_smoke`: `6 passed; 0 failed`**，**`background_job_runtime_smoke`: `18 passed; 0 failed`**（含 `archivist_and_threshold_sidecar_jobs_authorize_without_hijacking_session_task_or_transcript`）
- `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test tool_approval_runtime_smoke memory_evidence_background_job_does_not_steal_waiting_approval_task -- --nocapture --test-threads=1` → **`1 passed; 0 failed`**
- `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test v024_evidence_derivation_smoke -- --nocapture --test-threads=1` → **`6 passed; 0 failed`**
- 编译告警：`zen-agent-app (lib)` 保持基线 26（0 新增告警）。

---

## 3. M3-T3.3：作业表结构（多表保留 vs 单表合并）证据化评估与中断恢复演练

### 3.1 三张权威作业表的 FK 图、索引与业务列对比（实测 `PRAGMA foreign_key_list` + `EXPLAIN QUERY PLAN`）

| 权威表 | 外键目标表（实测 `PRAGMA foreign_key_list`） | 专属业务列与不变量 | 调度索引与 `OPERATIONAL_SELECT` 执行计划 |
|---|---|---|---|
| `background_jobs` | `["sessions", "tasks"]` | `task_id` / `session_id` + Team `owner_id`/`project_id` 不可变触发器；支持用户任务与 sidecar 两类执行身份 | `SEARCH background_jobs USING COVERING INDEX idx_background_jobs_scheduler_lease (execution_state=?)` |
| `scheduled_automation_runs` | `["follow_up_tasks", "stewardship_goals", "watch_triggers"]` | 关联 `origin_schedule_intent_id`、`dedupe_key UNIQUE`、`autonomy_level`、`scheduler_gate_*`、`prompt_guard_verdict`、`approval_request_id`/`delivery_attempt_id`/`tool_call_id`/`draft_task_id`、`action_state` | `SEARCH scheduled_automation_runs USING COVERING INDEX idx_scheduled_automation_expired_lease (execution_state=?)` |
| `maintenance_jobs` | `[]`（独立于会话与 stewardship 外键） | 原生单列 `lifecycle_state` (`PENDING`/`RUNNING`/`SUCCEEDED`/`FAILED`/`RECOVERY_REQUIRED`)；服务启动阶段无会话即可执行与恢复 | `idx_maintenance_jobs_due`、`idx_maintenance_jobs_type_state`；独立通过 `MaintenanceJobStorePort` 原生查询核验（不纳入 `OPERATIONAL_SELECT` 视图，亦不以视图未返回推断其不存在） |

### 3.2 多表保留 vs 单表合并裁定（RD09）

- **裁定结论：保留三张独立权威业务表，共享领域调度判据与 `OPERATIONAL_SELECT` 运维视图，不实施三表强行合一。**
- **依据**：
  1. **外键完整性冲突**：`background_jobs` 依赖 `sessions`/`tasks`，`scheduled_automation_runs` 依赖 `stewardship_goals`/`follow_up_tasks`/`watch_triggers` 与唯一 `dedupe_key`，`maintenance_jobs` 零外键独立于会话；强行合并为单表将迫使绝大多数业务外键降级为可空列，破坏 SQLite 表级外键约束与 `tasks_execution_immutable`/`background_execution_immutable` 触发器保护。
  2. **Fenced Schema 锁定**：M2-T1.3 已通过 `schema_is_separate_fenced_and_uses_exact_tables_and_pragmas` 锁定当前权威表集合与 schema digest，合并表会无收益地破坏现存库的 schema fencing 契约。
  3. **运维查询实测开销极低且全走覆盖索引**：`m3_t33_cross_store_interruption_recovery_and_operational_view_drill` 实测 `scheduler_queue_metrics` 耗时 `297 us`（约 `0.30 ms`），`EXPLAIN QUERY PLAN` 证明 `OPERATIONAL_SELECT` 的两个 `UNION ALL` 分支均直接命中覆盖索引（`idx_background_jobs_scheduler_lease` 与 `idx_scheduled_automation_expired_lease`），无全表扫描瓶颈。
  4. **判据已完全收敛**：`scheduler_operations_store.rs::recovery_policy` 已一并路由至 `zen_agent_domain::evaluate_expired_lease_recovery`，四处调度存储（`background_job_store.rs`、`stewardship_store.rs`、`maintenance_job_store.rs`、`scheduler_operations_store.rs`）全部复用同一组领域恢复/fencing 判据。

### 3.3 中断重启演练与 M3-T3 出口回归验证

- **跨三表中断重开演练**（`sqlite_scheduler_operations_smoke::m3_t33_cross_store_interruption_recovery_and_operational_view_drill`）：
  - 写入 `background_jobs`（过期 `CLAIMED`、过期 `EXECUTING`、既有 `"memory archivist threshold evaluation"` 伪任务 `READY`）、`scheduled_automation_runs`（过期 `EXECUTING`）、`maintenance_jobs`（过期 `RUNNING` `memory_fts.backfill` 与过期 `RUNNING` `fixture.unknown_effect`），关闭连接并重新打开数据库后验证：
    - `OPERATIONAL_SELECT` 准确聚合 4 行（`due_count=1`, `running_count=3`, `expired_lease_count=3`）；
    - `recover_expired_background_jobs`：`CLAIMED -> RETRY_SCHEDULED`，`EXECUTING -> RECOVERY_REQUIRED`，历史伪任务保持 `READY`；
    - `recover_expired_scheduled_automation_runs`：`EXECUTING -> RECOVERY_REQUIRED`；
    - `recover_expired_maintenance_jobs`：幂等 `memory_fts.backfill -> PENDING`，未知 `fixture.unknown_effect -> RECOVERY_REQUIRED`。
- **完整回归命令结果**：
  - `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test sqlite_background_job_runtime_smoke --test sqlite_scheduler_operations_smoke -- --nocapture --test-threads=1` → **`sqlite_background_job_runtime_smoke`: `2 passed; 0 failed`**，**`sqlite_scheduler_operations_smoke`: `8 passed; 0 failed`**
  - `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test sqlite_scheduler_claim_smoke -- --nocapture --test-threads=1` → **`8 passed; 1 failed`**（既有基线失败：`legacy_running_without_lease_is_migrated_to_recovery_required` 报 `Error: team.migration_required`）
  - `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --test background_job_runtime_smoke --test background_job_recovery_smoke --test follow_up_scheduler_smoke -- --nocapture --test-threads=1` → **`background_job_recovery_smoke`: `6 passed; 0 failed`**，**`background_job_runtime_smoke`: `18 passed; 0 failed`**，**`follow_up_scheduler_smoke`: `33 passed; 0 failed`**
  - `v024_maintenance_store_smoke`（`6/6`）、`v024_maintenance_runtime_smoke`（`5/5`）、`v024_maintenance_process_smoke`（`4/4`）已在 `M3-T3.1` 实测通过且 maintenance 代码未再变更。
