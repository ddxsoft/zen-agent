# zen-personal workspace_write/session 审批补丁计划

- 状态：**Phase 4 完成 / 补丁待最终审阅**
- 日期：2026-11-30
- 范围：`zen-personal` 普通文件写入的 session 级复用审批
- 目标版本：v0.26.0-rc.1 之后的本地补丁，不改变 `zen-team` 行为

## 1. 背景与当前事实

用户痛点是个人版写文件、跑命令频繁弹审批。复核当前 HEAD 后确认：

- `approval.risk_rules`、`approval.allowed_scopes`、`approval.preset` 目前只在
  `validate_approval_profile` 中参与校验，运行时没有消费者。
- 个人运行时使用 `StaticPersonalPolicyEvaluator`，对写文件/命令硬编码
  `RequireApproval`（[static_personal_policy.rs:24-95](../../crates/zen-agent-adapters/src/policy/static_personal_policy.rs#L24-L95)）。
- 普通 shell 的 `SandboxExecutionPlan` 固定 `ApprovalMode::ApproveOnce` 和
  `[ApprovalScope::Once]`（[opaque_shell_admission.rs:150-160](../../crates/zen-agent-app/src/app/opaque_shell_admission.rs#L150-L160)）。
- `PolicyToolApprovalHandoff` 只有 `session_program_configuration` 存在时才生成
  reusable candidate；普通 `native.fs.write/edit/patch` 没有 candidate，
  `legal_scopes` 只有 `Once`
  （[policy_tool_approval_handoff.rs:162-165](../../crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs#L162-L165)、
  [239-241](../../crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs#L239-L241)）。
- 设计文档允许 `workspace_write` 使用 once/session/exact_rule，但仅限 brokered
  工作区编辑；任意 shell/解释器/未知 build hook 必须逐次审批
  （[设计文档:163](../../docs/architecture/v0.20/v0.20.0/2026-09-10-zen-agent-v0.20.0-enforceable-sandbox-scoped-approval-design.md#L163)、
  [485](../../docs/architecture/v0.20/v0.20.0/2026-09-10-zen-agent-v0.20.0-enforceable-sandbox-scoped-approval-design.md#L485)）。

结论：**这不是配置能解决的问题，而是普通文件写入尚未接入设计中的 reusable
workspace_write grant。** 本补丁只补这一条路径，不拆 fail-closed。

## 2. 目标与非目标

### 目标

1. `zen-personal` 第一次 `native.fs.write` / `native.fs.edit` / `native.fs.patch`
   审批时，合法 scope 从 `[once]` 变为 `[once, session]`。
2. 用户选择 `session` 后，同一 session、同一 workspace、同一 policy revision、
   未过期的后续同类文件写入不再弹审批。
3. 每次复用仍执行敏感路径策略、资源 identity 检查、执行审计。
4. 换 session、换 workspace、改 policy/config、过期、撤销后重新审批。
5. `zen-team` 行为不变；非 session-program 的 team 请求不能获得 session grant。

### 非目标

- 不自动允许 `native.shell.run`、解释器、`sh -c`、`pwsh -Command` 或未知 build hook。
- 不改变 `network/install/destructive` 的 once-only。
- 不改变 `credential_access/host_elevation` 的 deny。
- 不实现 `exact_rule` 文件写入（每次路径/内容不同，先只做 session）。
- 不设置 `approval.enabled=false`，不关闭 execution audit。
- 不引入"永久信任 workspace"或全局 auto-approve。

## 3. 行为契约

| 场景 | 期望 |
| --- | --- |
| 第一次 `native.fs.write` | 弹审批，scope 可选 once/session |
| 选择 session 后，同 session/workspace 再写 | 不弹，直接执行并审计 |
| 新 session 再写 | 弹审批 |
| 换 workspace 再写 | 弹审批 |
| session grant 过期 | 弹审批 |
| policy revision/config 变化 | 旧 grant 失效，弹审批 |
| `native.shell.run` | 仍只给 once |
| `native.fs.read/list/glob/grep` | 继续 allow，不弹 |
| web / install / destructive | 仍 once |
| credential / host elevation | 仍 deny |
| 敏感路径（即使有 session grant） | 仍按敏感路径策略拒绝/升级，不复用 |
| team `team_enforced` | 行为不变；非 session-program 不能拿 session |

## 4. 设计选择

### 4.1 复用现有 grant 类型

`GrantScopeInput` 已支持 brokered workspace grant：
`backend = BackendKind::BrokeredInProcess`、risk ⊆ `{Read, WorkspaceWrite}`、
无 process executable/contract、`approval_ceiling = Approve`
（[approval_authority.rs:502-514](../../crates/zen-agent-domain/src/approval_authority.rs#L502-L514)）。

补丁沿用该类型，不新增表、不新增第二套授权存储。

### 4.2 session 而非 exact-rule

`ScopedApprovalRequestRecord::validate` 要求有 candidate 时
`legal_scopes == {Once, grant.scope}`；文件写入先只做 `Session`，不提供
`ExactRule`（[approval_lifecycle.rs:571-594](../../crates/zen-agent-domain/src/approval_lifecycle.rs#L571-L594)）。

### 4.3 按工具分别授权（Phase 1 简化）

`record.validate` 对非 session-program 要求
`allowed_tool_family == tool_name`。因此第一版：
`native.fs.write`、`native.fs.edit`、`native.fs.patch` 各自需要一次 session 批准。
后续可评估改成 `workspace.fs.mutation` 家族，但不在本补丁首版。

### 4.4 复用审计

优先复用现有 execution intent：
`find_reusable_grant` → `begin_execution_intent(ExecutionAuthority::Reusable)` →
执行 → `advance_execution` 终态。Phase 0 验证该路径对 in-process fs tool 可行；
若不可行，再增加一个窄的 `consume_policy_tool_reusable` store 方法。

## 5. 任务分解

### Phase 0：RED 与可行性探针（已完成，0.5 天）

- [x] 新增失败测试：personal `native.fs.write` 请求当前 `requested_scope=Once`、
      `legal_scopes={Once}`；目标为 `Session` + `{Once, Session}`。
- [x] 用 `GrantScope::new` 构造 BrokeredInProcess + WorkspaceWrite +
      Session candidate；3 个 domain probe 全部通过（覆盖、拒绝扩大、拒绝 allow/credential）。
- [x] 验证 store 现状：`create_policy_tool_request` 明确拒绝 candidate
      （"policy tool request must be Once-only without a candidate grant"）；
      `create_scoped_request` 要求 process/replay binding，不能直接复用。
- [x] 验证 `find_reusable_grant` 查询 API 存在；因创建路径受阻，Phase 0 未做端到端调用。
- [x] 决定：Phase 1 新增一个窄的
      `create_policy_tool_workspace_session_request` store 方法，不削弱现有 once 方法；
      复用审计优先走 `begin_execution_intent(Reusable)`。
- [x] 退出条件：RED 测试可运行；domain 可行性通过；store 创建缺口明确。
      **结论：Conditional GO**（比原估计多 0.5–1 天 store 工作）。

### Phase 1：store 创建路径 + candidate + 请求（已完成）

- [x] 新增 `create_policy_tool_workspace_session_request` 及
      `consume_policy_tool_workspace_session_request`，现有 once 路径保持原语义；
      通用 `create_scoped_request`/`create_scoped_process_request` 显式拒绝新 reason code。
- [x] 在 `PolicyToolApprovalHandoff::admit` 识别 `native.fs.write/edit/patch`。
- [x] 构造 `GrantScope`：Session、WorkspaceWrite、BrokeredInProcess、
      workspace root、Approve ceiling、session TTL。
- [x] 设置 `requested_scope = Session`、`legal_scopes = {Once, Session}`、
      candidate digest/json、reusable summary、新 reason code。
- [x] 通过 `record.validate`；`task/approvals.rs` 允许该 reason 的 Session scope。
- [x] 团队门禁：只有无 actor、无 project 的本地 session 才进入 workspace-session 路径。
- [x] 测试：第一次写请求出现 session scope；无 `--scope` 的默认批准也选 Session；
      session 批准被接受；首次写执行成功。
- [x] 注意：Phase 1 只完成“首次批准 + 首次执行”，第二次写仍会弹审批；
      复用授权在 Phase 2 接。

### Phase 2：复用执行（已完成）

- [x] 新增 `authorize_policy_tool_workspace_session_from_grant`：在同一事务内
      由 request candidate 生成 coverage，按 candidate digest 查询 active grant，
      用 `GrantScope::covers` 验证覆盖；覆盖不足返回 `None` 回落到人工审批。
- [x] 采用方案 A：保留 Pending request 行，原子置为 Approved(Session)、写
      `APPROVED` 审计事件（actor=`reusable_grant`）、grant `use_count+1`，
      再按 Session 消费一次并返回 binding。未新增 event kind，避免下游投影兼容问题。
- [x] 未覆盖：保留 Pending request，走 Phase 1 的人工审批路径。
- [x] 撤销：`grant_state != ACTIVE` 或过期时不覆盖，回落到人工审批。
- [x] 测试：第二次写不弹；新 session 弹；Once 批准后第二次弹；grant 撤销后弹。
- [ ] 过期/config 变化的端到端集成测试留 Phase 4；store 查询已按 expiry/state 过滤。
- [ ] 敏感路径策略与 resource identity 专项复验留 Phase 4。

### Phase 3：CLI/TUI 与文档（已完成）

- [x] TUI 审批浮层对 workspace write 的 `requested_scope=session` 默认选中 Session；
      新增 reducer 测试验证提交的 `RespondApproval` scope 为 Session。
- [x] CLI `--scope session` 已有解析测试；服务端 app 测试确认 Session 可用、
      `--scope exact-rule` 对文件写入被拒绝。
- [x] 更新 [packaging/personal/README.md](../../packaging/personal/README.md)：
      文件写入 Session 复用、默认值、TTL、Once/CLI、shell/network 不变、ACP/team 不启用。

### Phase 4：验证与审查（已完成）

- [x] 单元/集成测试全绿（app 41、adapters 13、TUI 20+1、domain 4）。
- [x] `cargo check -p zen-agent-service -p zen-personal` 通过；rustfmt（changed files）通过。
- [x] 新增 grant 过期、路径逃逸、敏感路径 `.env` 测试。
- [x] 新增 policy revision 变化的 coverage 拒绝测试。
- [x] ACP 反向端到端：`acp_fs_write_approval_remains_once_only` 通过。
- [x] team 反向探针：新增 `team_policy_allows_native_fs_write_without_approval`，
      证明固定 team policy 下 `native.fs.write` 直接 Allow、不产生审批；
      team 不进入 workspace-session。
- [x] 安全审查：coverage 不接受扩大；grant 过期/撤销不覆盖；路径策略仍执行；
      shell/network/install/destructive 不变；ACP/team 不进入 workspace-session。
- [x] 记录测试命令、已知限制与残留风险。

## 6. 测试矩阵

| 用例 | 期望 |
| --- | --- |
| personal first fs.write | request `[once, session]` |
| approve session, second fs.write same session/workspace | no prompt, audited |
| second fs.write different workspace | prompt |
| second fs.write new session | prompt |
| grant expired | prompt |
| policy revision changed | prompt |
| sensitive path write with grant | denied/approval per policy |
| shell run | `[once]` only |
| web/install/destructive | `[once]` only |
| credential/host elevation | deny |
| team mode non-session-program | no session grant |
| revoke/expiry | no reuse |

## 7. 验证命令（草案）

```bash
cargo test -p zen-agent-domain --test approval_lifecycle_contract
cargo test -p zen-agent-adapters --test sqlite_approval_authority_smoke
cargo test -p zen-agent-app --test personal_workspace_session_approval
cargo test -p zen-agent-app --test v0200_m6_scoped_approval_handoff
cargo test -p zen-agent-service --test v0200_m6_product_approval_live
cargo check -p zen-personal
rustfmt --edition 2021 --check <changed files>
```

具体测试名以 Phase 0 落地为准；不声称未实际执行的命令通过。

## 8. 回滚边界

- 代码回滚：revert 本补丁；不新增表/迁移，复用 `approval_grants_v1`。
- 数据：policy revision 提升后旧 grant 失效；无需删除历史行。
- 行为回滚：恢复后所有文件写入回到 once-only。
- 若 Phase 0 选择新增 store 方法，需同时回滚 schema/迁移（尽量避免）。

## 9. 风险

1. **授权扩大**：coverage 构造错误可能让 grant 覆盖非预期写；必须用
   `GrantScope::covers` 结构化比较，禁止只比 digest。
2. **敏感路径**：session grant 不能绕过敏感路径策略；每次执行重新检查。
3. **team 泄漏**：必须按 `team_enforced`/edition 隔离，补 team 反向测试。
4. **审计缺口**：复用执行必须有独立审计记录，不能静默。
5. **policy revision**：配置/策略变化必须让旧 grant 失效。
6. **native 沙箱**：本补丁只放宽文件写入审批，不放宽 shell；native 仍不是强沙箱。
7. **per-tool 体验**：write/edit/patch 分别授权，首版可能仍需多次批准；可接受，
   后续再评估家族授权。

## 10. 开放问题

1. 首版是否包含 `workspace.save_artifact`（同属 workspace write）？
2. session TTL 用默认 1h 还是配置上限 8h？
3. 复用审计走 execution intent 还是新增窄 consume 方法？
4. 是否把 `native.fs.write/edit/patch` 合并为 `workspace.fs.mutation` 家族？
5. policy revision 用新常量还是提升现有 `policy-tool-once-v1`？

### Phase 0 后已定

1. 新增窄 store 方法 `create_policy_tool_workspace_session_request`；不改现有 once 方法。
2. 复用审计优先 `find_reusable_grant` → `begin_execution_intent(Reusable)` → 执行 → 终态。
3. policy revision 使用新常量 `policy-tool-workspace-session-v1`，不与 once 请求共用。
4. 首版只做 `Session`，不做 `ExactRule`；按工具分别授权。

## 11. Phase 2 结果（2026-12-01）

### 已实现

- `ApprovalAuthorityStorePort::authorize_policy_tool_workspace_session_from_grant`：
  读取 Pending request 的 candidate，生成 coverage，按 candidate digest 查询
  `approval_grants_v1`；仅 active、未过期且 `covers == Covered` 的 grant 可用。
- 同一事务内：request 置为 `Approved(Session)`，写 `APPROVED` 审计事件
  （actor=`reusable_grant`，note 说明自动复用），grant `use_count+1`，
  再以 Session scope 消费一次请求并返回 binding。
- 未覆盖、过期、撤销时返回 `None`，保留 Pending request，回落到人工审批。
- `request_policy_tool_approval` 在 workspace-session reason 下先尝试复用；
  成功直接返回 `Authorized`，不再进入 `WAITING_APPROVAL`。
- ACP 保持 once：workspace-session 路径要求
  `ApprovalSource::ExistingClient`；ACP 的 `AcpV0150FailClosed` 不进入复用。

### 测试

```text
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
  38 passed; 0 ignored

cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity   -- --skip consumed_state_survives_restart
  12 passed; 1 filtered

cargo test -p zen-agent-domain --test personal_workspace_grant_probe
  4 passed
```

新增/启用：

- `native_fs_write_session_scope_reuses_without_second_prompt`
- `native_fs_write_session_scope_is_not_reused_in_a_new_session`
- `native_fs_write_once_approval_does_not_create_reusable_grant`
- `workspace_session_grant_authorizes_second_request_without_approval`
- `revoked_workspace_session_grant_requires_new_approval`

`consumed_state_survives_restart` 仍是 HEAD 既有 SQLite FK 787 失败，与本补丁无关。

### 待 Phase 4

- grant 过期后的端到端 app 测试（store 查询已过滤 expiry）。
- config/policy revision 变化的失效测试。
- 敏感路径在复用下仍拒绝/升级的专项测试。
- team 反向测试（actor/project 存在时不得走 workspace-session）。

## 12. Phase 3 结果（2026-12-01）

### TUI

新增 [workspace_session_approval_smoke.rs](../../crates/zen-agent-tui-app/tests/workspace_session_approval_smoke.rs)：

- `workspace_write_approval_defaults_to_session_and_submits_session`
- 新文件 1 passed；现有 `approval_reducer_smoke` 20 passed。

### CLI / 服务端

- `zen-agent-cli/tests/cli_smoke.rs` 已覆盖 `--scope once|session|exact-rule` 解析。
- App 测试新增 `native_fs_write_session_scope_rejects_exact_rule`：
  文件写入请求的 `legal_scopes` 不含 ExactRule，显式批准返回 scope 错误。
- App 测试同时断言 `legal_scopes = {Once, Session}`。

### 文档

- [packaging/personal/README.md](../../packaging/personal/README.md) 增加
  “文件写入的审批复用”一节。

## 13. Phase 4 结果（2026-12-01）

### 验证

```text
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
  42 passed

cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity   -- --skip consumed_state_survives_restart
  13 passed; 1 filtered

cargo test -p zen-agent-tui-app --test approval_reducer_smoke
  20 passed
cargo test -p zen-agent-tui-app --test workspace_session_approval_smoke
  1 passed

cargo test -p zen-agent-domain --test personal_workspace_grant_probe
  4 passed

cargo check -p zen-agent-service -p zen-personal
  passed

rustfmt --check（changed files, skip_children）
  passed
```

新增 Phase 4 测试：

- `expired_workspace_session_grant_requires_new_approval`
- `native_fs_write_session_grant_does_not_bypass_path_escape_policy`
- `native_fs_write_session_grant_does_not_bypass_sensitive_path_policy`
- `acp_fs_write_approval_remains_once_only`
- `team_policy_allows_native_fs_write_without_approval`
- domain coverage 增加 policy revision 变化拒绝。

### 安全审查结论

- grant 复用必须通过 `GrantScope::covers` 结构化比较；扩大 workspace/risk/policy 均不覆盖。
- 过期、撤销、新 session、Once 批准都不会复用。
- 路径逃逸和 `.env` 敏感路径在 session grant 下仍不写文件、不静默完成。
- shell/network/install/destructive 仍 once；credential/host elevation 仍 deny。
- workspace-session 只对 `ApprovalSource::ExistingClient`、无 actor、无 project 的本地 personal session 生效；ACP 与 team 不进入。

### 残留风险与未完成项

1. `approval.risk_rules` / `allowed_scopes` 仍是死配置；本补丁没有把它们接成运行时策略。
   若改 approval policy 代码，必须提升 `policy-tool-workspace-session-v1`，否则旧 grant
   仍可能覆盖。
2. ACP 已有反向端到端测试；team 已有 policy 反向探针（`native.fs.write` 直接 Allow，
   不产生审批），因此无法在 team 上构造“审批 scope”断言。若后续调整 team policy
   （如 `write_workspace = approve_once`），应补 team fs.write 的审批 scope 断言。
3. 首版按工具分别授权：write/edit/patch 各需一次 Session 批准；尚未合并为
   `workspace.fs.mutation` 家族。
4. 每次复用会创建一条 request 行并自动 Approved/Consumed，grant `use_count+1`；
   属于审计设计选择，不是零开销。
5. native 仍不是强沙箱；本补丁只放宽文件写入审批，shell 仍逐次。

### 已知无关失败

`policy_tool_approval_atomicity::consumed_state_survives_restart` 在干净 HEAD 也失败
（SQLite FK 787），与本补丁无关。

## 14. Phase 1 结果（2026-12-01）

### 已实现

- `zen_agent_domain`：新增 `POLICY_TOOL_WORKSPACE_SESSION_REASON_CODE` 与
  `POLICY_TOOL_WORKSPACE_SESSION_POLICY_REVISION`。
- `ApprovalAuthorityStorePort`：新增 workspace-session 创建/消费方法；默认实现
  fail-closed；SQLite 实现新增严格校验。
- `SqliteApprovalAuthorityStore`：通用 scoped request 路径显式拒绝 workspace-session
  reason code，防止无 binding 绕过。
- `PolicyToolApprovalHandoff::admit`：本地 personal session 的
  `native.fs.write/edit/patch` 生成 BrokeredInProcess + WorkspaceWrite + Session
  candidate；有 actor/project 的 team session 不走该路径。
- 首次批准：`task/approvals.rs` 允许 workspace-session reason 选择 Session；
  首次执行走专用 consume，允许 effective scope 为 Session 但仍只消费一次。
- 第二次写仍未复用；Phase 2 待接。

### 测试

```text
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
  35 passed; 1 ignored (Phase 2 reuse RED)

cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity   -- --skip consumed_state_survives_restart --test-threads=1
  10 passed; 1 filtered (已知无关 FK 787)

cargo test -p zen-agent-domain --test personal_workspace_grant_probe
  4 passed

cargo check -p zen-agent-service -p zen-personal
  passed
```

新增/启用：

- `native_fs_write_approval_offers_session_scope`
- `native_fs_write_session_scope_approval_is_accepted`
- `policy_tool_store_accepts_workspace_session_candidate_and_finds_grant`
- `policy_tool_store_once_path_rejects_workspace_session_candidate`

仍 ignore：

- `native_fs_write_session_scope_reuses_without_second_prompt`（Phase 2 目标）。

### Phase 1 发现

`request_policy_tool_approval` 目前只对 session-program reason 做自动 consume；
workspace-session 请求仍会进入 WaitingApproval。Phase 2 必须在 admission 里基于
已有 grant 做“无提示授权”，并保持审批账本/审计，不能只改 UI。

## 15. Phase 0 结果（2026-11-30）

### 环境

- Linux x86_64，当前 `zen-agent` 主工作区，无 worktree、无子代理。
- 未修改生产代码；只新增测试与 `#[ignore]` RED 标记。

### RED 结果

```text
native_fs_write_approval_offers_session_scope
  left: Once
  right: Session
  FAILED

native_fs_write_session_scope_reuses_without_second_prompt
  Error: approval.scope.unavailable
  FAILED
```

两个测试位于
[tool_approval_runtime_smoke.rs](../../crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs)，
当前标为 `#[ignore = "Phase 0 RED: enable when workspace_write/session lands"]`，
避免共享分支默认变红；用 `--ignored` 显式运行可复现上述失败。

### Domain 探针

[personal_workspace_grant_probe.rs](../../crates/zen-agent-domain/tests/personal_workspace_grant_probe.rs)
4/4 通过：

- BrokeredInProcess + WorkspaceWrite + Session grant 能覆盖第二次写；
- 换 workspace、加 Network risk、替换 digest 都不 Covered；
- `ApprovalMode::Allow` ceiling 被拒；credential/host elevation 被拒；
- grant digest 不随创建时间变化（Phase 2 可按同一 digest 查询）。

### Store 探针

[policy_tool_approval_atomicity.rs](../../crates/zen-agent-adapters/tests/policy_tool_approval_atomicity.rs)
新增 characterization test：

- `create_policy_tool_request` 拒绝 candidate：
  `policy tool request must be Once-only without a candidate grant`；
- `create_scoped_request` 要求 replay/process binding：
  `policy tool request requires an atomic replay-input binding`。

结论：**grant/coverage 的 domain 机制可用，但 policy-tool store 当前没有创建
workspace-session request 的入口。** Phase 1 必须先补 store 方法，不能只改
`admit` 或删校验。

### 已知无关失败

`policy_tool_approval_atomicity::consumed_state_survives_restart` 在当前 HEAD
也失败（SQLite FOREIGN KEY 787）；已在干净 HEAD 版本复现，与本补丁无关，
Phase 4 需要单独记录或跳过该环境性失败。

## 16. 建议

Phase 4 已完成，补丁达到“可最终审阅”状态：**文件写入 Session 复用可用，边界测试与
敏感路径/过期/撤销测试通过；shell/network/install/destructive 与凭据/提权边界未变。**
剩余是父任务级审阅与提交决定；不要把它当成正式发布或 team 能力变更。

后续若要继续完善：接 `risk_rules`/`allowed_scopes` 到运行时策略、补 team/ACP 反向
端到端测试、评估 write/edit/patch 家族授权。不要只改 UI 或只跳过审批；必须继续走
`GrantScope::covers`、敏感路径检查和 execution audit。