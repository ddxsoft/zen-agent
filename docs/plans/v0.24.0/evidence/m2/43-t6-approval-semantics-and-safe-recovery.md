# M2-T6：审批语义与安全恢复收敛证据

- **日期**：2026-11-21
- **父任务**：`M2-T6`（审批语义与安全恢复，对应设计决策 `RD07`）
- **前置提交**：`764cd58f`（M2-T5 完成基线）；Batch A 提交 `60b7e3a2`
- **环境与构建参数**：Windows 10 x64 / Rust 1.99.1，`--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`，`-- --test-threads=1`

---

## 1. 五维正交审批语义、旧/新语义映射与 Role × Risk × Scope 矩阵

### 1.1 五个正交维度（Batch A：`60b7e3a2`）

在 `crates/zen-agent-domain/src/policy.rs`、`security.rs`、`tool_registry.rs`、`approval_lifecycle.rs` 中将原本隐式耦合的审批模式显式拆分为五个正交维度（由 `ApprovalSemantics` 统一承载）：

| 维度 | 类型 | 职责边界 |
|---|---|---|
| 1. 工具风险 | `BTreeSet<RiskClass>` + `Option<ToolRiskClass>` | 描述工具/动作的内在风险（`Read` / `WorkspaceWrite` / `ProcessExecute` / `Network` / `Install` / `Destructive` / `CredentialAccess` / `HostElevation` 及 R0–R4） |
| 2. 沙箱能力 | `sandbox_profile_name: String` + `Option<BackendKind>` | 描述执行隔离边界与后端能力（`Docker` / `WindowsNative` / `LinuxNative` / `BrokeredInProcess` / `RemoteEgress`） |
| 3. 策略决策 | `PolicyDecisionOutcome`（`Allow` / `RequireApproval` / `Deny`） | `restrictive_join` 严格保证 `Deny > RequireApproval > Allow`；`PolicyDecision::approval_semantics()` 中 `Deny` 无条件覆盖任何附带的 `approval_mode` |
| 4. 授权范围 | `Option<ApprovalScope>`（`Once` / `Session` / `ExactRule`） | 单次消费 vs 会话/精确规则可复用授权上界，高风险强制收敛至 `Once` |
| 5. 审批主体等级 | `ApproverAuthorityLevel`（`None` / `SelfOwner` / `ProjectMaintainer`） | 与 `ApproverRoute::authority_level()` 一一映射；`OrgAdmin` 刻意缺席，绝不替代 Owner 或 Maintainer 审批 |

所有枚举均提供 fail-closed 的 `parse_canonical(&str) -> Result<Self>`（覆盖 `RiskClass`、`ApprovalMode`、`ApprovalScope`、`ExecutionOrigin`、`BackendKind`、`ExecutionMode`、`ProcessOperationKind`、`ElevatedOperationKind`、`ToolRiskClass`、`McpToolRiskClass`、`ToolApprovalMode`、`ApproverAuthorityLevel`），任意未知/大小写漂移/空白值一律返回错误拒绝。

### 1.2 旧/新语义显式映射表

| 旧语义输入 | `PolicyDecisionOutcome` | `max_scope` | `ApproverAuthorityLevel` | 约束与不变量 |
|---|---|---|---|---|
| `ToolApprovalMode::Allow` | `Allow` | `None` | `None` | 仅低风险只读/显式允许；与 `PolicyDecisionOutcome::RequireApproval` 组合时 fail-closed 报错 `policy.semantics.require_approval_with_allow_mode` |
| `ToolApprovalMode::ApproveSession` | `RequireApproval` | `Some(ApprovalScope::Session)` | `SelfOwner` | 仅限允许会话复用的受控路径（如受限进程），不可覆盖 `Network`/`Install`/`Destructive`/`SensitiveShared` |
| `ToolApprovalMode::ApproveOnce` | `RequireApproval` | `Some(ApprovalScope::Once)` | `SelfOwner` | 强制单次原子消费 |
| `ToolApprovalMode::ApproveMaintainer` | `RequireApproval` | `Some(ApprovalScope::Once)` | `ProjectMaintainer` | 仅限目标项目**非请求发起人的启用的 Maintainer**（`DistinctProjectMaintainer`），强制 `Once` |
| `ApprovalMode::Allow` | `Allow` | `None` | `None` | 等价旧安全枚举映射 |
| `ApprovalMode::ApproveOnce` | `RequireApproval` | `Some(ApprovalScope::Once)` | `SelfOwner` | 不可放宽至 `Session` / `ExactRule` |
| `ApprovalMode::ApproveSession` | `RequireApproval` | `Some(ApprovalScope::Session)` | `SelfOwner` | 不可放宽至 `ExactRule` |
| `ApprovalMode::ApproveExactRule` | `RequireApproval` | `Some(ApprovalScope::ExactRule)` | `SelfOwner` | 仅限显式合法规则路径 |
| `ApprovalMode::Deny` / `PolicyDecisionOutcome::Deny` | `Deny` | `None` | `None` | **Deny-overrides-Allow**：无论附带何种 `approval_mode` 或角色，一律拒绝 |

### 1.3 Role × Risk × Scope 规范授权矩阵（`evaluate_role_risk_scope_matrix`）

| 风险类别 / 路由 | 允许的角色 | 允许的范围 | 被拒绝的角色 / 越权场景 | 拒绝码 |
|---|---|---|---|---|
| `CredentialAccess`（凭据访问） | **无**（运行时全拒绝） | **无** | 全部 11 类角色（含 `LocalSingleUser`、`OwnerMember`、`DistinctProjectMaintainer`、`OrgAdmin`）× 全部范围 | `approval.credential_access_denied` |
| `HostElevation`（宿主提权） | **无**（v0.200 全拒绝） | **无** | 全部 11 类角色 × 全部范围 | `sandbox.host_elevation.unavailable_v0200` |
| `Network` / `Install` / `Destructive` | Owner（SelfApproval）或 `DistinctProjectMaintainer`（若为 `SensitiveShared`） | **仅 `Once`** | 任意 `Session` / `ExactRule` 扩大范围；非 Owner、OrgAdmin、DelegatedActor、DisabledUser | `approval.scope.once_required` / `team.approval.denied` |
| `SensitiveShared` / `ProjectMaintainer` 路由 | **仅 `DistinctProjectMaintainer`** | **仅 `Once`** | 自批（`OwnerMember` / `OwnerDeveloper` / `OwnerProjectMaintainer`）、`OrgAdmin`、`OtherProjectMaintainer`、`NonOwnerMember`/`Developer`、`LocalSingleUser`、`DelegatedActor`、`DisabledUser`；`Session`/`ExactRule` | `team.approval.self_forbidden` / `team.approval.maintainer_required` / `approval.scope.once_required` |
| `ProcessExecute` / `ExecuteProcess`（SelfApproval） | 活跃 Owner（`LocalSingleUser` / `Owner*`） | `Once`、`Session` | `ExactRule` 扩大；非 Owner、`DistinctProjectMaintainer`、`OrgAdmin`、`DelegatedActor`、`DisabledUser` | `approval.scope.exact_rule_forbidden` / `team.approval.denied` |
| `WorkspaceWrite` / `Read`（SelfApproval） | 活跃 Owner（`LocalSingleUser` / `Owner*`） | 策略允许范围 | 非 Owner、`OrgAdmin`、`DelegatedActor`、`DisabledUser`；`PolicyDecisionOutcome::Deny` 或空风险集 | `team.approval.denied` / `policy.denied` / `approval.risk_classes_empty` |

`crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs` 在入队时显式校验 `semantics.approver_authority == approver_route.authority_level()`，并扩展 `risk_classes(tool_name, decision)` 覆盖凭据、宿主提权、安装、破坏性、网络、进程与工作区写，对 `CredentialAccess` 与 `HostElevation` 在落库前 fail-closed 拦截。

---

## 2. 结构化持久化 Continuation、类型化绑定与旧机制退役（Batch B）

### 2.1 结构化 Continuation 与服务端覆盖

1. **`crates/zen-agent-domain/src/policy_tool_approval.rs`**：
   - 新增 `StructuredApprovalContinuation`：显式持久化可信身份（`owner_id`）、租户/项目（`tenant_project_id`）、`workspace_id`、`session_id`、`task_id`、`turn_id`、`tool_call_id`、`origin`、`tool_name`、`canonical_input_digest`（RFC 规范化 JSON SHA-256）、`tool_descriptor_digest`、`execution_plan_digest`、`risk_classes`、`sandbox_profile_name`、`backend`、`requested_scope`、`legal_scopes`、`approver_route`、`target_project_id`、`policy_revision`、`expires_at`、`expected_breaker_epoch` 与 `ContinuationFencingState`（`Pending` / `Approved` / `Consumed` / `Revoked` / `Stale` / `UnknownEffect`）。
   - 新增 `SealedToolBinding`（`SessionProgram` / `WorkspaceArtifact` / `RepositoryPublish`）替代全部魔术 JSON 键包装。
   - 新增 `RESERVED_APPROVAL_INPUT_KEYS` 与 `reject_reserved_approval_input_keys`：任何调用方 `input_json` 夹带 `__zen_session_binding` / `__zen_workspace_binding` / `__zen_repository_binding` 时立即 fail-closed 拒绝。
   - `PolicyToolReplayInput::seal_server_continuation(...)` 由服务端可信事实无条件覆盖任何外部预置的 `continuation` / `sealed_binding`，并在 `PolicyToolReplayInput::validate()`、`SqliteApprovalAuthorityStore::create_policy_tool_request` 与 `consume_policy_tool_request` 三处校验 `continuation.validate_against_request(&request, &binding.input_json)`。
2. **受控进程 Continuation 持久化与临时资源安全重建**：
   - `crates/zen-agent-domain/src/sandbox_plan.rs` / `sandbox_runtime.rs` / `approval_authority.rs` 为 `SandboxExecutionPlan`、`SandboxExecRequest`、`GrantCoverageRequest` 新增严格持久化往返（反序列化时重算并校验 `SandboxRequestIdentity` 与 `execution_plan_digest`）。
   - `crates/zen-agent-domain/src/policy_tool_approval.rs` 新增 `EphemeralStagingSpec` 与 `PersistedScopedContinuation`。
   - `crates/zen-agent-adapters/src/sqlite/schema.rs` & `approval_authority_store.rs` 新增 `scoped_process_continuations_v1` 表及 `create_scoped_process_request` / `get_scoped_process_continuation` / `retire_scoped_process_continuation` / `retire_scoped_process_continuations_for_turn`（对应 `ApprovalAuthorityStorePort` 的 4 个 fail-closed 默认方法）。
   - `crates/zen-agent-app/src/app/opaque_shell_admission.rs` 新增 `EphemeralStagingGuard`（RAII 清理）与 `rebuild_opaque_shell_staging(spec)`：崩溃重启后临时 staging 目录丢失时从 `authorization_root` 重建并密码学核对 `expected_tree_digest` 与 `expected_executable_digest`；若工作区文件漂移、出现符号链接或目录缺失，则清理临时目录并 fail-closed 返回 `approval.recovery.rebuild_failed_rerequest_required`。
   - `crates/zen-agent-app/src/app/scoped_approval_handoff.rs` 全面退役内存 `pending: Arc<Mutex<BTreeMap<String, ScopedApprovalHandoffInput>>>`：`admit_inner` 原子写入 `scoped_approval_requests_v1` + `scoped_process_continuations_v1`；`resume_registered` 从 SQLite 持久化恢复，依次执行：
     1. **执行 fencing / 未知效果守卫**：若 `execution_intents_v1` 中对应 `requested_execution_id` 处于 `Starting` / `Running` / `StartAmbiguous`，拒绝盲目重放并返回 `approval.recovery.execution_effect_unknown`；若处于终态则拒绝并返回 `approval.request.authority_unavailable`。
     2. 生命周期、过期时间、结构化 continuation 摘要/身份/版本重校验及可复用 grant 撤销校验；漂移时标记 `Stale` 并清理持久化 continuation。
     3. 必要时调用 `rebuild_opaque_shell_staging` 重建并验签临时资源，失败时标记 `Stale` 并要求重新请求。

### 2.2 失败/恢复闭环矩阵

| 失败 / 恢复场景 | 预期行为 | 覆盖测试 |
|---|---|---|
| 服务端覆盖不可信绑定 + 夹带魔术 JSON 键 | 伪造的 `continuation` 被服务端可信事实覆盖；夹带 `__zen_*_binding` 键立即 fail-closed 拒绝 | `v024_m2_t6_approval_continuation_recovery::server_overwrites_untrusted_bindings_and_rejects_smuggled_magic_keys` |
| 批准前/后撤权（移除/降级 Maintainer 或成员） | 触发治理失效，撤权后 `consume_policy_tool_request` fail-closed 拒绝，关联会话进入 `governance_stop_required=1` 隔离 | `v024_m2_t6_approval_continuation_recovery::policy_tool_revocation_rebinding_input_mutation_duplicate_and_ambiguous_crash_fail_closed`、`team_approval_authorization` |
| 重复批准 / 重复消费 | 二次 `decide_scoped_request` 返回 `AlreadyResolved`；二次 `consume_policy_tool_request` 返回 `AlreadyConsumed` | `v024_m2_t6_approval_continuation_recovery`、`policy_tool_approval_atomicity` |
| 批准后输入篡改 / 换绑 | 持久化 `input_json` 篡改触发 `canonical_input_digest` 校验失败，consume fail-closed 拒绝 | `v024_m2_t6_approval_continuation_recovery` |
| 审批后执行前崩溃（无内存状态，确定性计划） | 全新 `ScopedApprovalHandoff` 实例直接从 `scoped_process_continuations_v1` 恢复并通过摘要/有效期重校验，仅允许单次移交 | `scoped_approval_handoff::tests::t6_crash_after_approval_before_execution_recovers_durably_without_in_memory_state` |
| 审批后执行前崩溃（临时 staging 丢失 vs 工作区漂移） | 工作区未变更时重建 staging 并验证树/可执行摘要一致后恢复；工作区文件修改时 fail-closed 返回 `approval.recovery.rebuild_failed_rerequest_required` 且请求转 `Stale` | `scoped_approval_handoff::tests::t6_crash_before_execution_rebuilds_ephemeral_staging_or_cancels_on_drift` |
| 执行中崩溃（效果未知） | (1) 受控进程 `Starting`/`Running`/`StartAmbiguous` 触发 `approval.recovery.execution_effect_unknown` 拒绝重放；(2) Policy Tool 已 `Consumed` + `ToolCall::Running` 经 `AlreadyConsumed` 禁止重放并保持未知效果边界 | `scoped_approval_handoff::tests::t6_crash_during_execution_with_unknown_effect_refuses_blind_replay`、`v024_m2_t6_approval_continuation_recovery` |

### 2.3 退役核验与活跃职责保留

- **魔术 JSON 键清零**：全仓 `crates/*/src` 与 `bins/*/src` 检索 `__zen_session_binding` / `__zen_workspace_binding` / `__zen_repository_binding` 仅命中 `crates/zen-agent-domain/src/policy_tool_approval.rs` 中的 `RESERVED_APPROVAL_INPUT_KEYS` fail-closed 拒绝列表；`workspace_tools.rs`、`repository_tools.rs`、`session_tools.rs`、`admission_gate.rs`、`policy_tool_approval_handoff.rs`、`repository_publish.rs` 已全部改用类型化 `SealedToolBinding`。
- **内存 continuation 清零**：`crates/zen-agent-app/src/app/scoped_approval_handoff.rs` 中 `pending: Arc<Mutex<BTreeMap<String, ScopedApprovalHandoffInput>>>` 彻底移除。
- **`approval_migration.rs` 活跃职责保留**：`crates/zen-agent-adapters/src/sqlite/approval_migration.rs`（41,423 字节）完整保留，且由 `magic_fields_and_in_memory_continuation_are_retired_while_approval_migration_stays_active` 显式守护。

---

## 3. TDD RED → GREEN 与验证结果

### 3.1 RED 阶段记录

1. **Batch A RED**：新增 `crates/zen-agent-domain/tests/v024_m2_t6_approval_semantics_matrix.rs`（3 项测试），运行确认 16 项未解析符号编译失败后实施生产代码并转绿。
2. **Batch B RED**：新增 `crates/zen-agent-app/tests/v024_m2_t6_approval_continuation_recovery.rs`（3 项测试），运行确认 13 项未解析符号编译失败后实施结构化 continuation、SQLite 持久化、临时资源重建、未知效果守卫与旧机制退役，并同步补充 3 项 `scoped_approval_handoff::tests::t6_*` 单测。

### 3.2 GREEN 阶段与核心验证汇总

| 验证命令 / 目标 | 结果 | 说明 |
|---|---|---|
| `cargo test -p zen-agent-domain --test v024_m2_t6_approval_semantics_matrix --test v0200_m1_security_contract --test v0200_m1_approval_authority_contract --test v0200_m1_sandbox_plan_contract -- --test-threads=1` | **`3/3` + `8/8` + `11/11` + `9/9`（共 `31 passed; 0 failed`）** | 五维正交语义、旧/新映射、Role × Risk × Scope 矩阵、未知值拒绝与沙箱计划契约全部通过 |
| `cargo test -p zen-agent-ports --test v0200_m3_approval_authority_store_contract -- --test-threads=1` | **`3 passed; 0 failed`** | `ApprovalAuthorityStorePort` object-safe 且新增默认方法全部 fail-closed |
| `cargo test -p zen-agent-app --test v024_m2_t6_approval_continuation_recovery -- --test-threads=1` | **`3 passed; 0 failed`** | 服务端覆盖、魔术键拒收、撤权/换绑/输入篡改/重复批准/未知效果及退役与迁移保留检查全部通过 |
| `cargo test -p zen-agent-app --lib -- scoped_approval_handoff::tests opaque_shell_admission::tests --test-threads=1` | **`19 passed; 0 failed`** | 含 3 项新增 `t6_*` 崩溃恢复/临时 staging 重建与漂移取消/执行中未知效果拒重放单测，全部通过 |
| `cargo test -p zen-agent-app --test approval_expiry_fail_closed_smoke --test team_approval_authorization --test v0200_m6_scoped_approval_handoff --test single_track_approval_convergence --test team_repository -- --test-threads=1` | **`2/2` + `1/1` + `4/4` + `3/3` + `3/3`（共 `13 passed; 0 failed`）** | 过期 fail-closed、团队 Owner/Maintainer 鉴权、scoped handoff 契约、单轨审批与仓库发布 `SealedToolBinding` 端到端全部通过 |
| `cargo test -p zen-agent-app --test runtime_architecture_smoke -- --test-threads=1` | **`236 passed; 0 failed; 1 ignored`** | 架构与依赖方向守卫全绿 |
| `cargo test -p zen-agent-adapters --test static_personal_policy_smoke --test team_risk_policy -- --test-threads=1` | **`4/4` + `2/2`（共 `6 passed; 0 failed`）** | 个人/团队策略表驱动测试全部通过 |
| `cargo test -p zen-agent-service --test v0200_m6_approval_protocol_smoke -- --test-threads=1` | **`3 passed; 0 failed`** | 审批协议 Wire 与投影契约全部通过 |
| `cargo test -p zen-agent-app --test tool_approval_runtime_smoke -- --test-threads=1` | **`32 passed; 1 pre-existing failed`** | 唯一失败 `memory_evidence_background_job_does_not_steal_waiting_approval_task` 与改前基线一致（无关后台作业 `memory_evidence.summary`），0 回归 |
| `cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity --test v0200_m3_approval_migration --no-fail-fast -- --test-threads=1` | **`8/9` + `3/6`（与改前基线一致，0 回归）** | `consumed_state_survives_restart`（测试原始 SQL 缺 v0.20 列触发 FK）与 `v0200_m3_approval_migration` 3 项旧 fixture 触发 `team.migration_required` 均与改前基线一致 |
| `cargo test -p zen-agent-app --test legacy_approval_inactive -- --test-threads=1` | **`2 passed; 1 pre-existing failed`** | `legacy_pending_task_is_terminated_and_explicit_retry_creates_new_once_request` 同样命中旧 SQL fixture `team.migration_required` |
| `cargo test -p zen-agent-service --test approval_continuation_deadline --test team_sessions --no-fail-fast -- --test-threads=1` | 编译通过；沙箱网络隔离下 `0/4`（`127.0.0.1` 不可达）与 `1/3`（2 项 TCP 绑定 `os error 5`） | 既有沙箱回环网络限制，与改前基线一致；不依赖 TCP 监听的 `team_sessions_maximum_page_keeps_cursor_until_the_last_session` 通过 |
| `cargo test -p zen-agent-app --test v0200_m6_process_product_handoff -- --test-threads=1` | `1 passed; 3 pre-existing failed` | 该源码文本测试自 M2-T3 拆分 `tool.rs` 后仍读取旧单文件（非 M2-T6 引入），留待 M2-T7 `tool.rs` 源码契约收口统一更新 |
| `cargo check --workspace --lib --bins` | **`exit 0`** | 全工作区 20 成员包编译通过；`zen-agent-app (lib)` 维持 25 项既有代码警告（含 1 项 Windows 增量硬链接提示共报 26 项），**0 新增警告** |

---

## 4. 出口判定

- 风险、沙箱能力、策略决策、授权范围、审批主体等级（含 `ProjectMaintainer`）五个正交维度已独立表达；旧/新语义映射与 Role × Risk × Scope 矩阵覆盖凭据、安装、破坏性操作、宿主提权、网络及越权批准，deny-overrides-allow 与未知值 fail-closed 保持。
- `StructuredApprovalContinuation`、`SealedToolBinding` 与 `scoped_process_continuations_v1` 已记录可信身份/租户/工作区/会话/任务/轮次/调用、规范输入摘要、范围、策略版本、到期/撤销与执行 fencing 状态，服务端无条件覆盖不可信绑定。
- 撤权、换绑、输入篡改、重复批准/消费、审批后执行前崩溃（含临时 staging 密码学重建与漂移取消/重请）及执行中未知效果（拒绝盲目重放）闭环全部验证通过；魔术 JSON 字段与内存 `pending` map 仅在闭环通过后退役，`approval_migration.rs` 活跃职责完整保留。
- **M2-T6 父任务出口审查通过（M2 6/7，全版 13/21）**。
