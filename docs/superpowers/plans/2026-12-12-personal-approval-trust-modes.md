# 个人版审批信任模式 v0.28.0 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** 在 `zen-personal` 中交付默认监督、工作区写入信任和经过操作员确认的受限结构化进程信任，减少改稿审批而不绕开原有权限、执行意图与审计。

**Architecture:** 信任只改变 `RequireApproval` 请求的解决方式；文件复用现有 workspace-session grant，进程仅走现有 `ScopedApprovalHandoff` 的 Once 续跑。信任、自动审批来源、撤销和执行领取由同一个 SQLite 审批权威存储处理；服务端持有来源、策略 revision 和每次启动的 epoch；CLI/TUI 只负责发起真实本地操作员确认和显示状态。

**Tech Stack:** Rust / Cargo、Tokio、SQLx / SQLite、Tonic / Protobuf、Clap、Ratatui、现有 native / Docker sandbox、离线脚本模型及可计数后端测试夹具。

**设计依据:** [2026-12-11-personal-approval-trust-modes-design.md](../specs/2026-12-11-personal-approval-trust-modes-design.md) §1–§13。

**基线:** 2026-12-12 编制时 `master` HEAD `98f9b6bf`，工作区含正在开发的 v0.27.3 变更；`91fe1a07` 已是 HEAD 的祖先。实施前先衔接 v0.27.3 的稳定基线，不回退、覆盖、混入现有未提交修改。本计划不修改版本号；`v0.28.0` 为设计建议的目标版本，由发行流程最终确定。

## Global Constraints

- 默认 `supervised`；`trusted_workspace` 是配置 preset；`trusted_session` 仅是运行时状态，不是可配置 preset。
- `session_shell_trust` 默认 `forbidden`；只有 `trusted_workspace`、`auth.mode = local_dev_single_user`、`acknowledge_risk = true` 且通过实证门槛时才可能开启结构化进程信任。
- `trust_ttl_seconds` 默认 3600，范围 60–28800；请求 TTL 不高于服务上限；一次性确认窗口 120 秒。
- `approval.enabled = false` 仍为 `DenyEffectfulExecution`；`require_execution_audit = false` 仍拒绝；不得把 write/process 的 risk rule 改为 `allow`；维持 `risk_rules` 现有校验，不借本项目重写风险策略引擎。
- 只允许实际本地个人交互调用；Team、后台、调度、频道、ACP、远程、受托子代理不继承信任。`LocalInteractive` / `ExistingClient` 是来源分类，不是受保护的操作员确认证明。
- 文件自动审批只覆盖 `native.fs.write`、`native.fs.edit`、`native.fs.patch` 的合格 workspace-session 请求；保留 Session scope、原有路径/身份/敏感资源检查、grant TTL、撤销及原子 consumption。
- 进程计划固定 `ApproveOnce` + `[Once]`；通用 `native.shell.run`（包括 Pandoc、Python、解释器、脚本）、skill/plugin/MCP stdio、网络、安装、破坏性操作不自动审批；凭据访问和主机提权保持拒绝。受限工具必须有独立、固定、可验证的服务端契约及强制沙箱证据，不接受仅有风险标签、`network=None` 或后端名称。
- 自动批准和领取都验证同一个 `trust_id`、会话/工作区、TTL、当前 `trust_policy_revision`、`runtime_epoch`、执行 ID 和计划摘要；撤销与领取以同一 SQLite 写事务提交顺序为准。审计失败回滚，不产生执行 binding 或新派发。
- 信任字段、操作员确认结果、自动批准方法不出现在模型工具 schema、扩展、通用审批 RPC 或用户可伪造的元数据中。信任审计只记录脱敏授权绑定，绝不记录原始命令、参数、确认凭据。
- 不实现通用自动执行、第三种配置 preset、长期信任、跨会话信任、远程 HTTP 信任、团队审批重构、注释、导出工具或子代理功能。
- 每任务必须 RED → GREEN → 回归 → 审查，单独提交本任务相关路径（`git add -- <paths>`；禁止 `git add -A`）。验收前先核对 `git diff --stat`；不清理用户工作区。只在执行阶段按 `using-git-worktrees` 决定隔离工作区，不在本计划编制时建分支。

---

## 1. 实施顺序与放行门槛

| 任务 | 阶段 | 依赖 | 独立交付 / 验收 |
| --- | --- | --- | --- |
| 1 | P0-1 进程范围探针 | 稳定基线 | 结构化测试进程与通用 Shell 的审批行为可区分 |
| 2 | P0-2 操作员确认探针 | 稳定基线 | 实际目标平台的受保护确认及防重放证据 |
| 3 | P0-3 文件 grant 探针 | 稳定基线 | 自动签发、复用、降级、审计失败证明 |
| 4 | P0-4 撤销/领取探针 | 1, 2 | SQLite 确定性并发与真实派发计数 |
| 5 | P0-5 进程续跑探针 | 1, 4 | Once → 执行意图 → 派发 → 终态及恢复证明 |
| 6 | P0-6 重授探针与放行评审 | 2, 4 | 信任历史与唯一有效记录；文件/进程独立结论 |
| 7 | P1 配置和服务事实 | 3, 6 | 旧配置兼容、个人限定、默认关闭、每次启动 epoch |
| 8 | P1 SQLite 来源、迁移与审计 | 7 | 手工 grant 兼容，自动绑定不可伪造，原子审计 |
| 9 | P1 workspace 自动签发与复用 | 8 | 三个文件工具真实通路，旧自动 grant 不复活 |
| 10 | P1 工作区交付门槛 | 9 | 实机改稿、重启/降级和团队回归；可独立交付 |
| 11 | P2 会话信任生命周期 | 6, 8 | grant/revoke/inspect、TTL、重授、并发历史 |
| 12 | P2 受保护操作员确认与控制面 | 2, 11 | 一次性挑战及有身份的授权/撤销，不暴露确认 RPC |
| 13 | P2 结构化进程契约与 Once 自动批准 | 1, 5, 12 | 可证实的契约准入；生产工具集合为空时关闭 |
| 14 | P2 原子执行领取与恢复 | 4, 5, 13 | 撤销顺序、过期/epoch、重复派发为零 |
| 15 | P2 CLI/TUI 与审计投影 | 10；进程部分 12–14 | 两端同一确认，显示有效状态和审批/领取/终态 |
| 16 | P3 全链验收与发布决策 | 10, 15（P1 投影必需） | 独立放行矩阵、实机证据、回退、操作文档 |

**实施方式:** 按编号顺序推进；若进程不具备门槛，完成任务 7–10、任务 15 的文件投影和任务 16 的 P1 验收后即可仅交付 P1。六个探针都执行或记录明确的 BLOCKED/FAIL 证据，不允许以跳过/忽略/模拟成功代替通过。P0 的测试专用 seam 不得接入默认生产构建；先证实再产品化，最终可保留为回归测试。

**G0（任务 6）：** 文件门槛 = P0-3 PASS + 来源限制实证；进程门槛 = P0-1/2/4/5/6 PASS。若任一进程探针失败或目标平台不支持，P2 的启用部分不得执行，P1 与只读诊断可继续；没有通过端到端验收的生产契约，即便 P2 基础实现通过，仍不对用户启用 shell trust。文件门槛失败则继续人工 Session 方案，不启用 `trusted_workspace` 自动审批。

**G1（任务 10 + 任务 15 的文件只读投影 + 任务 16 的 P1 验收）：** 文件真实服务、CLI/TUI 原有审批体验、原 ID 恢复、自动来源/审计展示与安全回归全部通过后，才允许用户配置 `trusted_workspace`。任务 10 是核心能力验收，不单独作为发行许可。

**G2（任务 16）：** 每个平台独立记录真实确认与沙箱能力；仅满足 G0 + G1 + 生产契约实机通过的平台允许开启结构化进程信任，未通过时 `session_shell_trust` 实际不可用并说明原因。通用 Shell 永远保持人工 Once。

## 2. 文件责任与关键接口

下列 `新建` 是计划路径，其余均在当前仓库中已定位。避免引入新的独立审批系统、通用命令解析器或插件扩展点。

| 层 | 文件 | 职责 |
| --- | --- | --- |
| 配置 | `crates/zen-agent-core/src/local_profile.rs`；`bins/zen-agent-service/src/config.rs`；`bins/zen-team/src/lib.rs` | 配置默认与校验、edition 启动隔离 |
| 领域 | 新建 `crates/zen-agent-domain/src/personal_approval_trust.rs`；修改 `crates/zen-agent-domain/src/lib.rs` | 信任 ID、来源、revision/epoch、状态及绑定，不含凭据 |
| 端口 | 新建 `crates/zen-agent-ports/src/session_shell_trust_store.rs`；修改 `crates/zen-agent-ports/src/{lib.rs,approval_authority_store.rs}` | 统一权威存储的窄事务命令；现有测试实现默认 fail-closed |
| 存储 | 新建 `crates/zen-agent-adapters/src/sqlite/personal_approval_trust.rs`；修改 `crates/zen-agent-adapters/src/sqlite/{mod.rs,schema.rs,approval_authority_store.rs,policy_tool_approval_store.rs,session_store.rs}` | 同 DB/连接/事务的来源、信任、挑战、审批审计、原子领取 |
| App | 新建 `crates/zen-agent-app/src/app/session_trust_service.rs`；修改 `crates/zen-agent-app/src/app/{mod.rs,composition.rs,runtime_builder.rs,policy_tool_approval_handoff.rs,scoped_approval_handoff.rs}`、`app/composition/services_build.rs`、`app/services/task/approvals.rs`、`app/services/tool/admission_gate.rs`、`app/services/tool/container_dispatcher/process.rs`、`app/services/session.rs`、`session/api.rs`、`sandbox_execution/coordinator.rs` | 服务端来源与配置、文件/进程真实准入、保持已有续跑、生命周期失效 |
| 确认与协议 | 新建 `bins/zen-agent-service/src/grpc/session_trust_control.rs`、`bins/zen-agent-service/src/local_operator_confirmation.rs`；修改 `bins/zen-agent-service/src/grpc.rs`、`grpc/session_control.rs`、`crates/zen-agent-proto/proto/zen_agent/control_plane.proto`、`crates/zen-agent-client/src/{session.rs,snapshots.rs}` | 本地受保护确认验证，由实际平台探针确定实现；普通 gRPC 只发起挑战/查询 |
| 展示 | `bins/zen-agent-cli/src/{args/root.rs,dispatch/session.rs,commands/mod.rs,args/ops.rs,dispatch/approval.rs}`、`crates/zen-agent-tui-app/src/{app/action.rs,app/state.rs,app/reducer.rs,effect/executor.rs,widgets/status_bar.rs}`、`crates/zen-agent-runtime-query/src/session.rs` | 事务后的只读状态与审计，CLI/TUI 管理入口 |
| 验证 | 新建 `docs/plans/v0.28.0/{probe.md,validation.md}`、`docs/operations/2026-12-12-personal-approval-trust-guide.md` | PASS/FAIL/BLOCKED、环境、命令、实际结果、放行/回退 |

### 内部契约（任务 7–14 的统一命名）

下列是新增的内部数据形状和端口合同，不是外部可构造的授权 DTO；实际权限凭据必须由 app/service 私有构造，且存储重复验证。沿用 `SessionId`、`ScopedApprovalRequestId`、`ExecutionIdentity`、`SecurityDigest`、`OffsetDateTime` 等仓库现有类型。

```rust
pub enum ApprovalGrantSource { Manual, TrustedWorkspace }
pub enum SessionShellTrustState { Active, Revoked, Expired }
pub struct TrustPolicyBinding {
    pub trust_policy_revision: String,
    pub runtime_epoch: String,
}
pub struct SessionShellTrustRecord {
    pub trust_id: uuid::Uuid,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub state: SessionShellTrustState,
    pub granted_by: String,
    pub granted_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
    pub policy: TrustPolicyBinding,
    pub ended_at: Option<OffsetDateTime>,
    pub end_reason: Option<String>,
}
pub struct AutoProcessApprovalBinding {
    pub trust_id: uuid::Uuid,
    pub session_id: SessionId,
    pub workspace_id: String,
    pub policy: TrustPolicyBinding,
    pub expires_at: OffsetDateTime,
    pub execution_id: ExecutionIdentity,
    pub execution_plan_digest: SecurityDigest,
}
```

`SessionShellTrustStorePort` 新增 `get_session_shell_trust(session_id)`（返回有效状态及历史）、`create_shell_trust_challenge(command)`、`grant_session_shell_trust(command)`、`revoke_session_shell_trust(command)`、`invalidate_session_trust(command)`。命令绑定会话、工作区、操作员、action、TTL、当前策略和 epoch，授权/撤销命令还须持有服务端验证的一次性确认结果（不能从外部反序列化）。在 `ApprovalAuthorityStorePort` 增加两条自动解决窄方法：`authorize_trusted_workspace_request(request_id, server_context) -> Result<Option<PolicyToolReplayInput>>`、`auto_approve_trusted_process(request_id, server_context, contract_evidence) -> Result<bool>`。前者在同一个事务内先找人工、再找有效自动 grant、再尝试签发，返回已消费 binding；后者只将合格的 Pending 解决为 Once，持久化自动绑定，不领取、不派发。普通批准和消费 API 不接受自动来源参数。未实现窄方法的非生产 store 默认 `None/false` 或明确 unavailable，不能默认成功。

`server_context` 是由当前真实 ingress、会话记录、已启用审批、已校验 preset、当前策略及服务运行实例构造的 crate-private 资格（端口只见必要事实），不能只从历史 session restriction 重建。SQLite 权威 store 保存服务端当前策略和 epoch，在 `BEGIN IMMEDIATE` 后重新读取当前值、时钟和会话生命周期，不信任调用前快照。`approval_authority_metadata_v1.runtime_epoch` 的既有常量用于迁移/兼容 fencing，**不得**直接改为每次启动值；新增独立的信任运行实例字段或上下文。

## 3. Phase 0：先证明设计，再兑现功能

### 任务 1 · P0-1 结构化进程范围

**文件：** 扩充 `crates/zen-agent-app/src/app/constrained_process_descriptor.rs` 的测试模块、`crates/zen-agent-app/tests/v0200_m6_fixture_registration.rs`；新建 `crates/zen-agent-app/tests/v0280_trust_process_probe.rs`。复用 `bins/zen-agent-service/tests/v0200_m6_product_approval_live.rs` 的真实入口和 `constrained.snapshot.test` 测试契约。测试接缝限定 `cfg(test)`/`test-support`。

- [ ] 先跑基线：`cargo test -p zen-agent-app --test v0200_m6_process_product_handoff`、`cargo test -p zen-agent-app --test v0200_m6_fixture_registration`；记录输出。断言默认目录没有 `constrained.snapshot.test`。
- [ ] 写 `probe_process_qualification_is_not_risk_label`：对同一已授权测试 session、后端及风险标签提交结构化夹具和 `native.shell.run`；比较 scoped 请求：合格夹具仅 Once 自动解决、Shell 仍 Pending。表驱动负例覆盖未登记契约、可执行文件摘要变化、解释器/脚本、越界或 symlink/reparse 路径、网络/安装/破坏性风险、缺失强制隔离证据、后台/频道/调度/ACP/Team/远程/子会话；每例断言自动批准次数=0 且无自动派发。运行 `cargo test -p zen-agent-app --features test-support --test v0280_trust_process_probe`，预期新正例 RED。
- [ ] 只在测试 seam 中从已登记 descriptor.build 的封存计划生成候选，并要求后端实际能力证明；不解析 Shell 字符串。正例计划 `approval_mode == ApproveOnce`、允许 scope 集合仅 `{Once}`，不传 reusable_candidate/coverage。负例仍走现有手动或拒绝。复用真实 admission；不能直接写 Approved 行模拟正例。
- [ ] 重跑新测试与 `cargo test -p zen-agent-app --test v0200_m5_shell_routing`；目标平台上运行现有 live fixture，记录实际沙箱后端、是否真正禁网、文件约束和子进程约束。测试 fixture PASS 不等于生产工具可用；若约束无法证明记 FAIL/BLOCKED。
- [ ] 把命令、后端、每个正负例和派发计数写入 `docs/plans/v0.28.0/probe.md` 的 P0-1 节；审查并提交仅探针文件，建议 `test: probe structured process trust boundaries`。

### 任务 2 · P0-2 受保护的本地操作员确认

**文件：** 新建 `bins/zen-agent-service/tests/v0280_operator_confirmation_probe.rs`；仅在测试入口引入平台验证适配器；参考 `bins/zen-agent-service/src/config.rs` 与 `grpc/mappers/ingress.rs`、`crates/zen-agent-app/src/session/api.rs`。实际 Windows 作为首个验证平台；其他平台各自通过才可启用。

- [ ] 写挑战绑定测试 `probe_confirmation_binding_and_replay`：随机挑战、已认证操作员、`grant_shell_trust`、session、workspace、TTL、revision、epoch、120 秒截止；同 proof 用两次只允许一次，取消/过期/错误字段逐项为零信任。增加同机普通 gRPC、非交互、远程、后台、模型、伪造 `LocalInteractive`/`ExistingClient`/环境变量/`--yes` 的负例。
- [ ] 运行 `cargo test -p zen-agent-service --features test-support --test v0280_operator_confirmation_probe`，正例预期 RED。探索平台提供的受保护用户在场确认/独立受信任验证方；CLI/TUI 发起同一挑战，显示风险范围和 TTL，服务端验出本次绑定结果，验证身份和不可伪造性。普通 loopback、普通终端 `y/N`、同用户可读 token、只证明本机/UID/SID 的 IPC 均不算证明。
- [ ] 在实际平台分别从 CLI/TUI 入口演示真实确认、取消与重放；证明确认凭据没有进入普通 gRPC、日志、模型或 audit。用进程隔离的普通客户端主动尝试伪造证明，断言不能创建 trust。仅把 `MockVerifier` 测试标记为自动化子项，不计实机通过。
- [ ] 重跑测试，写 P0-2 的平台、身份边界、验证方来源、挑战绑定和实机记录；如没有可靠通道或服务无法验证交互，标记进程 BLOCKED 并保持关闭，不以 CLI 自报交互降级。提交 `test: probe local operator confirmation`。

### 任务 3 · P0-3 文件 grant 签发、复用与降级

**文件：** `crates/zen-agent-adapters/tests/policy_tool_approval_atomicity.rs`（复用 `TestStore`、`workspace_session_fixture*`）；新建 `crates/zen-agent-app/tests/v0280_workspace_trust_probe.rs`。测试专用实现走 `PolicyToolApprovalHandoff` 与真实 SQLite，不在生产加配置。

- [ ] 基线：`cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity workspace_session`；`cargo test -p zen-agent-app --test tool_approval_runtime_smoke`。记录现有 grant 行为。
- [ ] 写 `probe_workspace_grant_downgrade`，在同一数据库执行：首次合格 write 自动 Session，edit/patch 同会话复用；签发和复用各有审计，与 grant/request 关联；重启切 `supervised` 且恢复原 session ID；旧自动 grant 不可用，而同范围人工 grant 可复用；再重启原配置只签发新 ID。写 `probe_workspace_audit_failure_never_returns_binding`，分别注入签发及复用审计 INSERT 失败并断言状态/计数回滚、binding None/Err、文件未变。
- [ ] 运行 `cargo test -p zen-agent-app --features test-support --test v0280_workspace_trust_probe`（新增能力预期 RED）。在具备测试专用来源/epoch 的真正 `BEGIN IMMEDIATE` 路径中给 grant 记录 manual/auto 区分，旧行迁移为人工；复用检查当前调用来源而非历史会话来源。用相同历史 session 的受限 ingress 做负例。禁止在模型目录或普通 respond approval RPC 增加 auto 入口。
- [ ] 重跑以上测试；额外覆盖空/损坏绑定、TTL、撤销、跨 workspace/session、敏感路径及符号链接。记录 P0-3 的实际 grant ID、审计/文件状态和是否能可靠取得当前服务端来源；来源不能区分则文件门槛失败。
- [ ] 提交 `test: probe workspace trust persistence and downgrade`。

### 任务 4 · P0-4 撤销、自动批准和执行领取

**文件：** 新建 `crates/zen-agent-adapters/tests/v0280_trust_claim_probe.rs`，复用 `policy_tool_approval_atomicity.rs` 的临时真实数据库模式；扩充 `crates/zen-agent-app/src/sandbox_execution/tests/one_shot.rs`；参考 `approval_authority_store.rs::begin_execution_intent` 与 `sandbox_execution/coordinator.rs`。

- [ ] 写三个确定性并发场景 `revoke_before_approve`、`revoke_after_approve_before_claim`、`revoke_after_claim`，用 Tokio barrier/oneshot 控制 SQLite 写事务的提交顺序，避免 sleep 测概率；断言实际后端派发计数分别为 0、0、1。加入写锁等待期间 TTL 到期、旧 revision、重授新 ID、旧 epoch 同 session、错误 plan digest/执行 ID 等负例。
- [ ] 运行 `cargo test -p zen-agent-adapters --test v0280_trust_claim_probe` 与 `cargo test -p zen-agent-app --lib sandbox_execution::tests::one_shot`；当前缺少绑定时 RED。测试 seam 复用真实 `begin_execution_intent`、与撤销/自动批准同一连接事务，在取得写锁后读取服务端时间及当前策略再检查。已成功领取的 duplicate 不得再次派发；历史保留。
- [ ] 重跑测试并重复并发组至少 20 次（PowerShell: `1..20 | ForEach-Object { cargo test -p zen-agent-adapters --test v0280_trust_claim_probe; if ($LASTEXITCODE -ne 0) { throw 'claim probe failed' } }`）；除首次已提交领取外，派发均为零。记录 SQL 事务顺序、执行意图和计数，不以检查函数返回值替代实际派发证据。
- [ ] 写 P0-4 记录并提交 `test: prove trust revocation and execution claim ordering`。

### 任务 5 · P0-5 真实进程自动审批续跑

**文件：** 新建 `bins/zen-agent-service/tests/v0280_process_resume_probe.rs`；参考 `crates/zen-agent-app/src/app/services/task/approvals.rs::request_scoped_process_approval`、`app/scoped_approval_handoff.rs::admit`、`app/services/tool/container_dispatcher/process.rs::execute_scoped_process_continuation`、`sandbox_execution/coordinator.rs`；复用 `v0200_m6_product_approval_live.rs` 的测试服务。

- [ ] 写 `probe_auto_once_resume_dispatches_once`：提交测试结构化调用，等待真实 Pending→Approved(Once)→执行意图→终态；对应 request_id、execution_id、plan digest 必须相同，grant_id 为空、后端实际 dispatch=1。故障注入覆盖批准审计、领取前审计、开始/恢复和重复提交；未领取旧 epoch 不重派。并列测试人工 Shell 正常执行一次。
- [ ] `cargo test -p zen-agent-service --features test-support --test v0280_process_resume_probe`，预期 RED。测试 seam 仅在合格 admission/续跑调用自动解决。使用现有 continuation 与 coordinator，不以普通工具执行器、直接 `Command::spawn` 或人工批准替代真实 Once 链路。
- [ ] 重跑并执行 `cargo test -p zen-agent-app --test v0200_m6_scoped_approval_handoff`、`cargo test -p zen-agent-service --test approval_continuation_deadline`。审计故障未派发，恢复与重复提交不增加 dispatch；账目处于现有终态或 `START_AMBIGUOUS` 恢复语义。
- [ ] 写 P0-5 的请求、计划、执行意图和终态对应证据；提交 `test: probe scoped once approval continuation`。

### 任务 6 · P0-6 同会话重授和 G0 评审

**文件：** 新建 `crates/zen-agent-adapters/tests/v0280_trust_lifecycle_probe.rs`；在临时真实 SQLite 中使用设计 §4.2 的信任表；`docs/plans/v0.28.0/probe.md`。

- [ ] 写 `probe_regrant_is_idempotent_and_preserves_history`：有效旧记录返回相同 ID 与原 expiry，重复/并发授权只一条 active；过期/旧 revision/旧 epoch 的 active 先结束为 expired 并写原因，再插新 UUID。已撤销记录保持 revoked；撤销后再确认才延长 TTL；旧 proof 重放不得延长或替换记录。运行 `cargo test -p zen-agent-adapters --test v0280_trust_lifecycle_probe`，缺少逻辑预期 RED。
- [ ] 用设计的 `UNIQUE INDEX ... ON ... (session_id) WHERE state = 'active'`，在同一 `BEGIN IMMEDIATE` 中复核现有 active、结束旧记录、插入新记录并审计；测试对两个独立连接启动并发请求，与 P0-4 共享相同存储边界。断言历史查询返回两条独立 ID（失效旧 + 新）而非覆盖。
- [ ] 重跑 P0-6；逐项核对 P0-1–6 的真实命令、平台、版本、后端、正负例、派发计数、日志摘要和失败原因。`probe.md` 必须独立列出 `workspace_write: PASS|FAIL|BLOCKED`、`structured_process: PASS|FAIL|BLOCKED`、支持平台和生产契约集合；不要把“自动测试通过”混同实机通过。
- [ ] 完成 G0 评审并提交 `test: prove trust regrant and record phase zero gates`。按前置门槛只继续具备证据的能力域。若文件/进程任一失败，产品文档和配置显式反映禁用原因。

## 4. Phase 1：先交付 trusted_workspace

### 任务 7 · 配置校验、服务事实与信任 epoch

**文件：** `crates/zen-agent-core/src/local_profile.rs`、`crates/zen-agent-core/tests/v0200_m1_security_profile_config.rs`、`crates/zen-agent-core/tests/local_profile_smoke.rs`、`bins/zen-agent-service/src/{config.rs,grpc.rs}`、`bins/zen-team/src/lib.rs`、`bins/zen-team/tests/team_edition_contract.rs`；新建 `crates/zen-agent-domain/src/personal_approval_trust.rs` 并导出；`crates/zen-agent-app/src/app/{runtime_builder.rs,composition.rs}`。

- [ ] 新增 `trusted_approval_profile_defaults_and_validation`：旧 JSON 缺新字段仍为 supervised/forbidden/false/3600；仅 trusted_workspace + risk ack + local_dev_single_user 成功；拒绝错误 auth、无 ack、supervised+allowed、59/28801、`trusted_session` preset、`risk_rules.workspace_write=allow`、关闭 audit；`enabled=false` 仍拒绝有效果执行。写服务重启 epoch 不相等、策略 revision 覆盖所有安全字段及 A→B→A 不复活测试。
- [ ] RED：`cargo test -p zen-agent-core --test v0200_m1_security_profile_config`；`cargo test -p zen-team --test team_edition_contract`。
- [ ] 扩展 enum 和 serde 默认字段：

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SessionShellTrustProfile {
    #[default] Forbidden,
    Allowed,
}
fn default_trust_ttl_seconds() -> u64 { 3600 }
// ApprovalPresetProfile 增加 TrustedWorkspace；ApprovalProfileConfig 中增加：
// #[serde(default)] pub session_shell_trust: SessionShellTrustProfile,
// #[serde(default)] pub acknowledge_risk: bool,
// #[serde(default = "default_trust_ttl_seconds")] pub trust_ttl_seconds: u64,
```

  `validate_approval_profile` 保留原规则，`LocalServiceProfile` 的校验处加 auth 交叉验证；在 Team edition 启动入口再拒绝非 supervised。默认构造函数与所有 struct literal 补齐字段，旧 JSON 不需要迁移。运行时配置与实际启用能力分离：G0 不满足的配置不得偷偷生效。每次服务启动创建随机 UUID `runtime_epoch`，revision 对已校验安全配置、允许的 scopes、TTL、风险规则、契约与后端策略做规范化摘要并带生效 generation；配置只在重启生效，若已有动态策略更新则 generation 单调变化。保留现有 approval authority schema epoch、领域 policy revision 与 audit breaker epoch 三者。
- [ ] GREEN：重跑两个 RED 命令，另运行 `cargo test -p zen-agent-core --test local_profile_smoke`、`cargo check -p zen-agent-service -p zen-agent-app -p zen-team -p zen-personal`；服务端真实进程启动两次记录不同 epoch，旧配置和 Team 行为无变化。
- [ ] 审查 `git diff --check`，提交仅本任务文件 `feat: add personal trust configuration and runtime binding`。

### 任务 8 · SQLite grant 来源、持久化迁移和事务审计

**文件：** 新建 `crates/zen-agent-ports/src/session_shell_trust_store.rs`、`crates/zen-agent-adapters/src/sqlite/personal_approval_trust.rs`；修改两 crate 的 `lib.rs`/SQLite `mod.rs`、`crates/zen-agent-ports/src/approval_authority_store.rs`、`crates/zen-agent-domain/src/personal_approval_trust.rs`、`crates/zen-agent-adapters/src/sqlite/{schema.rs,approval_authority_store.rs,policy_tool_approval_store.rs}`；扩充 `crates/zen-agent-adapters/tests/v0200_m3_approval_migration.rs`，新建 `crates/zen-agent-adapters/tests/v0280_trust_persistence.rs`。

- [ ] 写 `migrated_grants_are_manual`（预存人工 grant、请求、execution intent、审计，迁移两次并重开后完整可用）、`invalid_auto_grant_binding_is_not_manual`（缺/错绑定不得默认为人工）、`trust_audit_failure_rolls_back`（审计 INSERT 触发失败，检查无授权或消费变化）、`trust_store_uses_same_sqlite_authority`（多连接共享锁与事务）。RED：`cargo test -p zen-agent-adapters --test v0280_trust_persistence`。
- [ ] 在 `apply_v0200_authority_schema` 完成幂等增量迁移：对 `approval_grants_v1` 使用 PRAGMA table_info 后增加 `grant_source TEXT NOT NULL DEFAULT 'manual'` 与可空 `trust_policy_revision`、`runtime_epoch`；值严格枚举 manual/trusted_workspace，auto 必须有完整非空绑定，manual 不携带自动绑定，数据库映射/读取出错拒绝。迁移旧行保持 manual；所有新写路径明确赋源，不能把自动 grant 存成旧值。额外绑定原有 grant scope 内 session/workspace 与有效期。
- [ ] 建 `personal_session_shell_trust` 及 partial unique index（任务 11 的状态机使用）；为 `personal_auto_process_approvals` 新建 request_id 主键/外键、trust_id 外键、session/workspace、revision/epoch、expires_at、execution_id、plan_digest；一条自动批准仅关联一个执行。在 `scoped_approval_requests_v1` 增量加入显式 `decision_source`（旧行默认 manual；自动文件为 trusted_workspace、自动进程为 trusted_session），与绑定及审计同事务写入；标为 trusted_session 但关联绑定缺失/损坏时拒绝领取，不得把缺绑定解释为 manual。已有人工 grant 复用保留旧语义。SQLite 现有 `approval_audit_events_v1` 有 event_kind CHECK 且 request_id 非空，不能直接插三种新事件；用同库 `personal_approval_trust_audit` 表承载三种 trust 事件（event_id、event_kind、trust_id/grant_id/request_id、session/workspace、execution_id、redacted_payload_json、recorded_at），与旧审计通过 ID 关联，被任务 15 统一投影而非独立审计通道。三种事件名称固定为 `approval.trust.granted`（trust_id、session、workspace、granted_by、expires_at、revision、epoch）、`approval.trust.auto_approved`（source、request_id、trust_id 或 grant_id、tool、risk_classes、execution_id、进程计划摘要、revision、epoch，文件复用额外关联原始签发记录）、`approval.trust.revoked`（trust_id、reason、actor）。
- [ ] 用窄事务端口接入同一个 `SqliteApprovalAuthorityStore` 实例（不新建数据库/连接池）；共享 `BEGIN IMMEDIATE` 与事务 finish/rollback，系统授权由服务端提供，不从 RPC 构造。写审计事件时 payload 使用明确字段白名单，不记录输入 JSON、命令、参数、秘密或原始确认凭据。确认 schema 迁移失败即拒绝自动路径，原有人工行为不被弱化。
- [ ] GREEN：`cargo test -p zen-agent-adapters --test v0280_trust_persistence`；`cargo test -p zen-agent-adapters --test v0200_m3_approval_migration`；`cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity`；`cargo test -p zen-agent-ports --test v0200_m3_approval_authority_store_contract`；检查旧历史仍可查询、迁移不重写已有 manual grant。
- [ ] 提交 `feat: persist trust provenance and transactional audit`。

### 任务 9 · 工作区写入按 Session 自动签发和复用

**文件：** `crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs`（`admit`/`reuse_workspace_session`）、`app/services/task/approvals.rs::request_policy_tool_approval`、`app/services/prompt_execution.rs`、`session/api.rs`、`app/services/session.rs`、`app/composition/services_build.rs`、`crates/zen-agent-adapters/src/sqlite/{policy_tool_approval_store.rs,approval_authority_store.rs,session_store.rs}`；新建 `crates/zen-agent-app/tests/v0280_workspace_trust.rs`。

- [ ] 写 `auto_session_write_then_reuse`：在 trusted_workspace 本地会话中 write/edit/patch 首次签一个 Session grant，第二次同范围复用；每次有 scoped 请求和 auto audit，审计 source/ID 正确，无等待 UI，binding 只能消费一次。写 `auto_grant_does_not_revive`：同 DB 重启、supervised、再切回 trusted_workspace、session/workspace 或 revision/epoch 不符；失效自动候选之后继续找覆盖的人工 grant；人工授权语义不变。覆盖无 Session legal scope、effect-disabled、非本地来源、风险规则显式 deny、敏感/越界路径、读存储失败、审计失败、手工撤销及 TTL。
- [ ] RED：`cargo test -p zen-agent-app --test v0280_workspace_trust`。
- [ ] 保留 `StaticPersonalPolicy` 的 RequireApproval。根据现有 `workspace_session_allowed`、`workspace_write_session_grant` 建原 candidate；增加独立的本次 ingress 服务端资格（使用可信提交路径传递，不能把 session 恢复后的 origin 当成本次调用的凭证）。不改 session-program、brokered output 或外部扩展审批分支。
- [ ] 在 `authorize_trusted_workspace_request` 内 `BEGIN IMMEDIATE`，读取 Pending、候选与当前 session/workspace/策略/epoch、当前时间、审计 breaker、原路径保护。优先人工覆盖；未覆盖则扫描有效自动 grant（须检查当前来源与 preset/allowed scope、effect enabled、自动来源的 revision/epoch/绑定）。无覆盖且合格时沿现有 Session 决策/签发函数的事务内实现签 grant，写 grant source + request decision_source + binding + approval event + `approval.trust.auto_approved`，然后 `consume_scoped_once_for_scope(..., ApprovalScope::Session)`。不要嵌套各自提交的两个事务，提取接受同一 connection 的私有 helper。复用自动 grant 原子更新 use_count、request decision_source、批准、`approval.trust.auto_approved`、消费，取已封存 replay binding；只在提交成功后返回，审计写失败不能退为无审计执行。
- [ ] 失效自动 grant 一律跳过，不因候选排序/`LIMIT 32` 意外遮蔽有效人工 grant；当前状态/范围不符合时按原人工或拒绝路径。原 manual grant 复用路径不得绕过新 auto source 检查。中止/结束会话后撤销或失效对应自动 grant，恢复不复活；当前 `SessionLifecycleState` 只有 Idle/Interrupted，计划采用保守策略：显式 interrupt 使自动信任终止，普通 turn 完成不算 session 结束；resume 可新签文件 grant，但不能恢复旧绑定。由任务 10 验收该语义。
- [ ] GREEN：新测试、`cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity`、`cargo test -p zen-agent-app --test tool_approval_runtime_smoke`、`cargo test -p zen-agent-app --test session_workspace_binding_smoke`、`cargo test -p zen-agent-app --test team_approval_authorization`。审计故障用真实 DB trigger/失败注入验证无文件改变。提交 `feat: auto-resolve qualified personal workspace writes`。

### 任务 10 · G1 工作区写入产品验收（可独立发布）

**文件：** 新建 `bins/zen-agent-service/tests/v0280_workspace_trust_product.rs`；`docs/plans/v0.28.0/validation.md`（P1 节）；使用现有 `crates/zen-agent-tui-app/tests/workspace_session_approval_smoke.rs`、`bins/zen-agent-service/tests/v0200_m6_ingress_transport_contract.rs`。

- [ ] 写真实服务/SQLite/离线脚本模型测试：`trusted_workspace` 下连续写一章、edit、patch 各次生成审批记录但用户无需点确认；`supervised` 下初次人工审批、选择 Session 后复用；`native.shell.run` 仍逐次人工；读与搜索正常。在同一数据目录重启并恢复原 session ID，supervised 不复用自动 grant，旧人工 grant 不受影响；切回信任只签新 grant ID。加入 team/nonlocal/后台/ACP/子会话、敏感路径、掉库和审计失败负例。
- [ ] RED：`cargo test -p zen-agent-service --test v0280_workspace_trust_product`。若失败定位在当前来源透传、生命周期、批准投影或存储事务，修最窄问题；不要靠测试注入批准或 model prompt 显式信任来让测试通过。
- [ ] GREEN：新产品测试、`cargo test -p zen-agent-service --test v0200_m6_ingress_transport_contract`、`cargo test -p zen-agent-tui-app --test workspace_session_approval_smoke`、`cargo test -p zen-team --test team_edition_contract`。用临时工作区实机 CLI/TUI 改写文件，核对请求数、人工提示数、grant id、审计数及文件 diff。人工提示数应为 0（合格 auto writes），自动签发/复用请求与审计数量逐次对应。
- [ ] `validation.md` 记录 G1 PASS/FAIL、服务配置、实际命令和回退步骤。Phase 0 文件门槛及本任务通过后才标记核心能力 PASS；必须再完成任务 15 文件投影与任务 16 的 P1 验收方可发行。进程未通过时不影响已验证的 P1。提交 `test: validate personal workspace trust product`。

## 5. Phase 2：有条件实现 trusted_session

### 任务 11 · SessionTrustService 与持久化生命周期

**文件：** 新建 `crates/zen-agent-app/src/app/session_trust_service.rs`；修改 `app/{mod.rs,composition.rs,runtime_builder.rs}`、`app/composition/services_build.rs`、`app/services/session.rs`、`crates/zen-agent-ports/src/session_shell_trust_store.rs`、`crates/zen-agent-adapters/src/sqlite/personal_approval_trust.rs`；新建 `crates/zen-agent-adapters/tests/v0280_session_trust_lifecycle.rs`。

- [ ] 写实际 SQL 存储用例 `grant_idempotent`、`regrant_after_expiry_revision_epoch`、`revoke_keeps_history`、`session_interrupt_invalidates`、`one_active_under_concurrency`、`grant_audit_failure_rolls_back`；使用任务 6 的测试时钟和屏障。TTL 60/28800 正例、59/28801/高于服务上限失败；过期边界 `now == expires_at` 无效。RED：`cargo test -p zen-agent-adapters --test v0280_session_trust_lifecycle`。
- [ ] 实现 `SessionTrustService`，从服务端真实会话取 workspace、生命周期与来源，检查 personal、effect enabled、trusted_workspace、allowed、风险 ack、G0 平台可用及生产契约集合非空。只接受任务 12 验证方的专用能力；未接入该能力时连内部生产调用也拒绝。
- [ ] 统一有效性：

```rust
let active = row.state == SessionShellTrustState::Active
    && row.session_id == current_session_id
    && row.workspace_id == current_workspace_id
    && row.policy.trust_policy_revision == current_revision
    && row.policy.runtime_epoch == current_epoch
    && now < row.expires_at
    && current_session_is_eligible;
```

  在 grant 写事务里复核 active，仍有效就返回原 ID/expiry，不延长；已失效的 active 更新为 expired 加结束时间和原因，插新 UUID 并记录 `approval.trust.granted`；撤销在同一事务更新 active → revoked、撤销目标会话未消费挑战、写 `approval.trust.revoked`，不将 Pending 请求擅自改批准。显式 interrupt/end 失效，resume 不复活；查询按当前时间/绑定计算有效状态，允许延迟标记但不延迟拒绝。历史行不删除。
- [ ] GREEN：新测试、`cargo test -p zen-agent-adapters --test v0280_trust_persistence`、`cargo test -p zen-agent-app --test session_cancel_contract_smoke`、`cargo test -p zen-agent-app --test session_runtime_smoke`。提交 `feat: implement personal session trust lifecycle`。

### 任务 12 · 本地确认挑战与控制面

**文件：** 新建 `bins/zen-agent-service/src/local_operator_confirmation.rs`、`bins/zen-agent-service/src/grpc/session_trust_control.rs`；修改 `bins/zen-agent-service/src/{lib.rs,grpc.rs}`、`grpc/session_control.rs`、`crates/zen-agent-proto/proto/zen_agent/control_plane.proto`、`crates/zen-agent-client/src/session.rs`、`crates/zen-agent-adapters/src/sqlite/personal_approval_trust.rs`；新建 `bins/zen-agent-service/tests/v0280_trust_operator_control.rs`。

- [ ] 写 `challenge_consumed_exactly_once`：挑战随机且每个绑定字段不可改，过期、取消、重复、错误 actor/session/workspace/action/TTL/revision/epoch、不在本地的确认均拒绝；普通 gRPC 即使知道 challenge ID 不能提交受保护确认；撤销也验证真实操作员且绑定目标 session。并发确认与撤销挑战只能按事务先后成功。RED：`cargo test -p zen-agent-service --test v0280_trust_operator_control`。
- [ ] 按 P0-2 实际通过的平台机制实现内部验证方。服务发起 120 秒的一次性 challenge，记录随机值的安全摘要、action (`grant_shell_trust`/`revoke_shell_trust`)、操作员、session、workspace、TTL、revision、epoch、状态、过期；普通 RPC 只返回挑战 ID、脱敏展示信息、过期时间或只读状态，不提供 `ConfirmTrust(proof)`、`AutoApprove` 等普通端点。服务端只从受保护的验证方接收不可由普通客户端反序列化的结果。验证方证明与操作员所见内容绑定，不能伪造 `--yes` 或 TUI 本地提示。
- [ ] 挑战消费、信任创建和 granted 审计同一个 SQLite 写事务；撤销证明消费、撤销信任与未使用挑战、revoked 审计同一事务。确认过期/失败/重复处理不创建或延长信任；受保护通道不可用/生产契约未就绪时返回稳定 reason code，不降级为普通 gRPC 批准。普通 gRPC 只能发起符合前置资格的 challenge，并查询其状态；非交互/远程/后台/Team/ACP 拒绝。
- [ ] GREEN：新测试、`cargo test -p zen-agent-proto --test proto_smoke`、`cargo test -p zen-agent-service --test v0200_m6_ingress_transport_contract`；实机 CLI/TUI 同一确认通道正/负例重复 P0-2，检查旧客户端仍能读取现有接口。无实证的 OS 保持不可用。提交 `feat: protect session trust operator confirmation`。

### 任务 13 · 明确结构化进程契约和 Once 自动解决

**文件：** `crates/zen-agent-app/src/app/{constrained_process_descriptor.rs,scoped_approval_handoff.rs,runtime_builder.rs}`、`app/services/tool/admission_gate.rs`、`app/services/task/approvals.rs`、`crates/zen-agent-adapters/src/sqlite/personal_approval_trust.rs`、`crates/zen-agent-domain/src/sandbox_plan.rs`；新建 `crates/zen-agent-app/tests/v0280_structured_process_trust.rs`。

- [ ] 写 `trusted_structured_process_is_once`：只有内置登记、固定 executable identity、类型化参数、封存路径、固定可写范围、限制脚本/子进程且后端强制禁网与文件约束可证明的计划自动批准，仍创建 Pending 和真实 `ApproveOnce/[Once]` 请求。伪造 tool 名、实际可执行文件变化、参数或路径被替换、空/失效后端证明、同风险标签普通 Shell、网络/安装/破坏性/credential/elevation、skill/plugin/MCP 和非本地调用一律不自动。断言 model catalog 无 trust 管理/自批工具且 production catalog 无测试工具。
- [ ] RED：`cargo test -p zen-agent-app --test v0280_structured_process_trust`。在现有 descriptor/typed bridge 建立一条 server-owned `contract_evidence` 通路；不构建开放注册器，不让模型、插件、配置任意登记命令。测试 fixture `constrained.snapshot.test` 仅用于测试，不视为生产工具。
- [ ] 生产能力门槛：当前源码已知结构化描述符明确只供 M6 测试（`with_constrained_process_descriptor_for_test`）。不擅自把 Pandoc/Python、通用 Shell、导出或注释工具纳入生产；若实施时仍无已批准且逐项实证的内置契约，生产集合保持空，`SessionTrustService` 拒绝开启信任，记录 P2 为“基础能力/测试已验证、产品关闭”。若稳定基线已有合适内置契约，逐个按上述测试与实机后端认证才登记，禁止仅因后端名称或风险标签登记。新增具体生产工具属后续对应子项目的单独设计，不是本次范围。
- [ ] 针对判定合格的结构化请求，在 `ScopedApprovalHandoff` 创建 Pending 后、进入人工等待投影前调用内部 `auto_approve_trusted_process`。同一 SQLite 事务重新核对请求状态、真实 current ingress、服务配置、当前 session/workspace、同一有效 trust、契约/后端证明、计划 `ApproveOnce`、legal scopes 恰为 Once、无 reusable grant，写显式 `decision_source=trusted_session`、`personal_auto_process_approvals` 与脱敏 trust audit、按 Once 决定。绑定 expires_at 为 request/trust 等限制的最早到期时间；不要返回未经领取的直接执行 capability。通用 `admit_opaque_shell` 不调用此窄方法。
- [ ] GREEN：新测试；`cargo test -p zen-agent-app --test v0200_m6_fixture_registration`、`cargo test -p zen-agent-app --test v0200_m6_scoped_approval_handoff`、`cargo test -p zen-agent-app --test v0200_m6_process_product_handoff`、`cargo test -p zen-agent-app --test v0200_m5_shell_routing`、`cargo test -p zen-agent-app --test v0200_m5_extension_routing`。审查默认生产构建没有测试 feature 旁路。提交 `feat: resolve qualified structured process requests as once`。

### 任务 14 · 原子领取、撤销竞争和进程恢复

**文件：** `crates/zen-agent-adapters/src/sqlite/{approval_authority_store.rs,personal_approval_trust.rs}`、`crates/zen-agent-app/src/sandbox_execution/coordinator.rs`、`app/services/tool/container_dispatcher/process.rs`、`app/scoped_approval_handoff.rs`、`app/services/task/approvals.rs`；新建 `crates/zen-agent-adapters/tests/v0280_trust_execution_claim.rs`、`bins/zen-agent-service/tests/v0280_process_trust_product.rs`。

- [ ] 将 P0-4/5 真实事务与计数测试改为调用生产实现；写 `claim_does_not_use_stale_time_after_sqlite_lock`、`approved_before_revocation_not_claimable`、`old_approval_never_revived_by_regrant`、`restart_recovery_no_redispatch`、`claim_commit_before_revoke_dispatches_at_most_once`、`audit_failure_before_dispatch`。RED：`cargo test -p zen-agent-adapters --test v0280_trust_execution_claim`、`cargo test -p zen-agent-service --features test-support --test v0280_process_trust_product`。
- [ ] 在 `begin_execution_intent` 已有 `BEGIN IMMEDIATE` 内获取当前时间（不能沿用锁前 command.now）、当前 revision/epoch、真实 session 资格，读取 request 的 decision_source；trusted_session 必须查询对应自动绑定并校验原同一 trust_id（不可用会话的新 active 记录替换）及计划/执行 ID/TTL；自动来源缺失绑定或错位一律拒绝。通过后沿现有 Once consume、写唯一 execution intent 和审计的路径，在 COMMIT 后才允许派发。普通人工请求 decision_source 为 manual 且无 auto binding，保留既有人工授权/覆盖/审计 breaker 检查；来源与绑定冲突一律拒绝。P2 自动分支须在任务 14 及最终 G2 全部通过前保持生产关闭。
- [ ] 以 `begin_execution_intent` COMMIT 为授权界线：撤销先提交即便 Approved 也不能领取；原记录与审计保留，续跑终止或新建不同的人工请求，不重试旧 auto 批准；领取先提交，本次依旧最多一次派发，现有取消路径可处理已启动操作。duplicate、Conflict、DigestMismatch、旧 epoch 恢复均不得重新派发；按既有 activation fencing/恢复对账标记终态，不把未知状态当成功。确保自动批准触发真实 scoped continuation，而非手工调用批准 RPC 或直接 subprocess。
- [ ] GREEN：新测试、`cargo test -p zen-agent-adapters --test v0200_m4_sqlite_activation_fence`、`cargo test -p zen-agent-app --lib sandbox_execution`、`cargo test -p zen-agent-service --test approval_continuation_deadline`、`cargo test -p zen-agent-app --test v024_m2_t6_approval_continuation_recovery`；执行 20 轮确定性并发重跑，审计注入错误均不派发。记录 request、trust、execution intent、后端计数与终态。提交 `fix: fence trusted process claim and recovery`。

### 任务 15 · CLI/TUI、inspect 和 ops approval 投影

**文件：** `bins/zen-agent-cli/src/args/root.rs`、`dispatch/session.rs`、`commands/mod.rs`、`args/ops.rs`、`dispatch/approval.rs`；`crates/zen-agent-tui-app/src/app/{action.rs,state.rs,reducer.rs}`、`effect/executor.rs`、`widgets/status_bar.rs`；`crates/zen-agent-proto/proto/zen_agent/control_plane.proto`、`crates/zen-agent-client/src/{session.rs,snapshots.rs}`、`crates/zen-agent-runtime-query/src/session.rs`、`bins/zen-agent-service/src/grpc/session_trust_control.rs`；新建 `bins/zen-agent-cli/tests/v0280_trust_cli.rs`、`crates/zen-agent-tui-app/tests/v0280_trust_tui.rs`。

- [ ] 写 CLI 参数/集成及 TUI reducer/effect 测试：`zen session trust <session-id> --shell [--ttl-seconds 3600]`、`zen session untrust <session-id> [--shell]`、`/trust shell`、`/untrust shell`；正确/非法 TTL、取消、重放、非交互、通道/生产契约不可用、远程连接失败均不创建信任；解析后走任务 12 同一受保护控制契约，无回退到普通批准 RPC。只读 `zen session inspect <session-id> --json` 和 `zen ops approval inspect <request-id>` 展示 grant 来源、有无有效进程信任、expiry、工具范围、最近 auto approval 与批准/已领取/终态区别。
- [ ] RED：`cargo test -p zen-agent-cli --test v0280_trust_cli`、`cargo test -p zen-agent-tui-app --test v0280_trust_tui`。
- [ ] Clap 增加 Trust/Untrust subcommand；TTL 不显式传入时用服务配置，默认 3600，客户端可先校验但服务端为准；`--shell` 必须显式存在才 grant。TUI slash 不进入模型输入，触发 effect 发起挑战与受保护确认，显示适用工具范围、到期时间、通用 Shell 仍逐次审批；成功后只通过服务端 fresh 查询更新 `trusted: structured process`，过期/撤销、换 session、重启、重新连接时刷新/清除，禁止推测 trust 已生效。P2 不具备发布资格时命令明确返回不可用及原因，状态栏不展示 trusted。
- [ ] 从现有 approval request、`approval_grants_v1`、trust 记录、trust audit 和 execution intent 派生只读 `trust_status`、`approval_source`、`claim_state`：批准≠领取≠终态。用可选新增字段/RPC，保留旧 client；只输出脱敏信息。P1 独立路径即便 P2 未启用也须能查看文件自动来源、grant ID 和历史。
- [ ] GREEN：重跑新测试、`cargo test -p zen-agent-cli --test cli_args_smoke`、`cargo test -p zen-agent-cli --test cli_typed_dispatch_smoke`、`cargo test -p zen-agent-tui-app --test workspace_session_approval_smoke`、`cargo test -p zen-agent-tui-app --test approval_reducer_smoke`、`cargo test -p zen-agent-proto --test proto_smoke`。人工在目标平台检查 CLI/TUI 确认/撤销/显示，抓取脱敏 JSON 与实际派发记录对比。提交 `feat: expose personal trust controls and audit status`。

## 6. Phase 3：产品验收、回退和发行决定

### 任务 16 · 全链回归、dogfooding、发布门槛

**文件：** `docs/plans/v0.28.0/probe.md`、`docs/plans/v0.28.0/validation.md`；新建 `docs/operations/2026-12-12-personal-approval-trust-guide.md`，更新 `README.md` 的个人版审批说明；产品测试复用任务 10/14/15。

- [ ] 进行任务间审查与覆盖矩阵验收；不修改工作区无关功能。运行下列命令并保存退出码、测试数量、失败用例及复现命令。没有依赖、环境或 live backend 时记 BLOCKED，不能称全绿。

```powershell
cargo fmt --all -- --check
cargo test -p zen-agent-core --test v0200_m1_security_profile_config
cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity
cargo test -p zen-agent-adapters --test v0280_trust_persistence
cargo test -p zen-agent-app --test v0280_workspace_trust
cargo test -p zen-agent-service --test v0280_workspace_trust_product
cargo test -p zen-team --test team_edition_contract
cargo test -p zen-agent-cli --test v0280_trust_cli
cargo test -p zen-agent-tui-app --test v0280_trust_tui
cargo test -p zen-agent-service --test v0200_m6_ingress_transport_contract
cargo test -p zen-agent-app --test v0200_m6_process_product_handoff
# 若 P2 有资格且已实现，再执行：
cargo test -p zen-agent-adapters --test v0280_session_trust_lifecycle
cargo test -p zen-agent-service --test v0280_trust_operator_control
cargo test -p zen-agent-app --test v0280_structured_process_trust
cargo test -p zen-agent-adapters --test v0280_trust_execution_claim
cargo test -p zen-agent-service --features test-support --test v0280_process_trust_product
cargo test -p zen-agent-app --lib sandbox_execution
cargo test -p zen-agent-service --test approval_continuation_deadline
# 最终默认发行构建（不得携带 test-support）：
cargo check -p zen-personal -p zen-team -p zen-agent-cli -p zen-agent-tui-app
cargo clippy -p zen-agent-core -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-service -p zen-agent-client -p zen-agent-cli -p zen-agent-tui-app --all-targets -- -D warnings
git diff --check
```

- [ ] 实机以临时书稿目录和独立 SQLite DB 写第一章：启用工作区 trust，用 write/edit/patch 连续改稿；核对无人工提示且每次有审批审计。普通 Shell 运行 Pandoc/Python 仍人工 Once；若 P2 已获生产契约，真实本地操作员确认并验证该契约逐次自动批准。inspect/ops 核对来源、grant/信任、领取和终态。撤销前后观察未领取请求零派发，切回 supervised 重启恢复原 ID，旧自动 grant/信任失效且历史保留。
- [ ] 验证安全回退：只需要关闭进程，在受保护入口 revoke / 将 `session_shell_trust` 改 `forbidden` 重启；回到完全监督模式改 `preset=supervised`、`session_shell_trust=forbidden` 重启。不要用 `enabled=false` 作为免审设置。回退不删除 DB，不回滚迁移割裂历史；需回退二进制时使用升级前离线备份与独立数据目录，禁止旧二进制读取未验证新 schema 的 DB。配置文件示例保留现有必填项（allowed_scopes、timeout 及 grant TTL 等），不是用设计中的节选 JSON 替换完整服务配置。
- [ ] 完成操作指南：三个状态、`acknowledge_risk`、TTL/作用域、哪些操作仍需人工、实际支持的平台与生产工具（若无则明确关闭）、审计查看、降级/恢复和问题诊断。`validation.md` 记录独立的 G1/G2 放行决定：A 双能力通过；B 仅文件信任（进程显示不可用）；C 文件未通过（继续 supervised），不得以版本号代表能力门槛。
- [ ] 按 `requesting-code-review`、`verification-before-completion` 技能检查实际 diff、实机证据、未通过项和发布产物；提交 `docs: record personal approval trust validation and rollback`。仅发行流程达成全部所选能力的门槛后才更新版本/Cargo.lock、打 tag 或 PR；本计划不授权直接推送发布。

## 7. 设计覆盖与最终验收矩阵

| 设计条款 | 实施任务 | 必须有的验收证据 |
| --- | --- | --- |
| §3.1/§5 配置与个人限定 | 7, 10, 16 | 默认监督、风险 ack、TTL、Team 拒绝、enabled=false 不变 |
| §3.2/§4.3 文件签发/复用 | 3, 8–10 | 每次 scoped 请求、来源审计；不同 session/workspace/旧 epoch 无复用，人工仍有效 |
| §4.2 授权模型、同会话重授 | 6, 8, 11 | 重授新 ID、原 TTL 不延长、历史与 active 唯一 |
| §4.4 受保护交互 | 2, 12, 15 | 实际平台真实 CLI/TUI、本地伪造/重放/过期失败、凭据不泄露 |
| §4.4 结构化契约与 Once | 1, 5, 13 | 计划证据与真实续跑，通用 Shell、插件等不自批 |
| §4.5 撤销/领取/重启恢复 | 4, 5, 11, 14 | 实际派发 0/0/1；旧信任 ID/revision/epoch 无法领取，恢复无重复 |
| §4.6 审计与查询 | 8–9, 11–15 | grant/auto_approved/revoked 原子提交，批准/领取/终态区分，审计失败不执行 |
| §6 CLI/TUI | 12, 15 | 信任、撤销、JSON、状态刷新、权限与兼容性 |
| §7–§9 失败与六探针 | 1–6, 10, 14–16 | 每项结论有真实命令、环境和断言；关闭不安全自动路径 |
| §10–§13 Dogfooding 与范围 | 16 | 书稿改写、通用 Shell 人工、降级历史；不夹带后续子项目 |

## 8. 执行记录要求

- 每次任务开始记录当前基线 hash、与 v0.27.3 合并状态、执行方式；避免开发期间另一个进程修改同一文件。
- 探针和最终验收逐条保存：命令、平台/后端/服务版本、预期、实际、退出码、通过/失败/阻塞、审计与 dispatch 计数、相关 commit。不保存凭据、原始命令参数或用户书稿内容。
- 本计划仅完成任务拆分；所有验收 checkbox 初始未勾选。实施时按任务完成门槛勾选并记录结果，禁止将计划完成误认为功能完成。
