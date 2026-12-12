# 个人版审批信任模式设计方案（trusted_workspace / trusted_session）

> **状态**：审评修订稿，Phase 0 待验证
> **目标版本**：建议 `v0.28.0` 写作能力线；版本号由发行流程确定
> **范围**：`zen-personal` 的个人写作/本地自动化体验；`zen-team` 行为不变
> **前置基线**：workspace-write session 审批补丁（`91fe1a07`，见 [补丁计划](../../plans/2026-11-30-personal-workspace-write-session-approval-patch-plan.md)）
> **后续子项目**：注释工具、个人导出、子代理。本设计只覆盖审批模式开关。

---

## 1. 背景与当前事实

用户在个人版写书时，痛点是高频文件修改与本地命令不断触发审批。现状不是“缺一个布尔开关”，而是三层语义没有打通：

| 事实 | 证据 |
| --- | --- |
| `approval.enabled = false` 的语义是**拒绝有效果执行**（`DenyEffectfulExecution`），不是“免审批放行” | [`local_profile.rs`](../../../crates/zen-agent-core/src/local_profile.rs) `resolved_approval_enablement` |
| `approval.risk_rules` 目前只在配置校验中出现，运行时没有消费者 | [`local_profile.rs`](../../../crates/zen-agent-core/src/local_profile.rs) `validate_approval_profile`；个人运行时仍用静态策略 |
| 个人策略对 `native.fs.write`、`native.fs.edit`、`native.fs.patch`、`native.shell.run`、web 等要求审批 | [`static_personal_policy.rs`](../../../crates/zen-agent-adapters/src/policy/static_personal_policy.rs) |
| 普通文件写入已有 workspace-session grant 复用路径：首次批准可选 `Session`，后续同会话/同工作区不再弹 | `91fe1a07` 与 [补丁计划](../../plans/2026-11-30-personal-workspace-write-session-approval-patch-plan.md) |
| 通用 Shell 经 `admit_opaque_shell` 进入 `ScopedApprovalHandoff`。整段命令使用固定风险标签，原生后端允许写工作区，计划固定为 `ApproveOnce` + `[Once]` | [`admission_gate.rs`](../../../crates/zen-agent-app/src/app/services/tool/admission_gate.rs)、[`opaque_shell_admission.rs`](../../../crates/zen-agent-app/src/app/opaque_shell_admission.rs)、[`sandbox_plan.rs`](../../../crates/zen-agent-domain/src/sandbox_plan.rs) |
| 普通回环连接可以被标为 `LocalInteractive` 并产生 `ExistingClient`，这些标记只提供来源分类 | [`session/api.rs`](../../../crates/zen-agent-app/src/session/api.rs) |
| 服务可以从存储中按原 ID 恢复会话，现有文件 grant 可从 SQLite 复用 | [`services/session.rs`](../../../crates/zen-agent-app/src/app/services/session.rs)、[`policy_tool_approval_store.rs`](../../../crates/zen-agent-adapters/src/sqlite/policy_tool_approval_store.rs) |

结论：**“关闭审批”不能实现为策略直接 `Allow`**。正确做法是把“信任”作为审批的**解决方式**，保留每次执行的审批记录、沙箱计划、审计与撤销语义。

---

## 2. 目标与非目标

### 目标

1. 个人版新增 `trusted_workspace` 配置档，默认仍是 `supervised`。
2. `trusted_workspace`：个人本地交互会话中的工作区写入不再弹审批，首次写入自动按 `Session` 解决并建立可复用 grant。
3. `trusted_session` 是运行时状态。操作员通过服务端可验证的交互确认开启当前会话的进程信任。只有内置、受限制且完成验收的结构化进程操作才可获得逐次自动批准。通用 Shell 继续逐条人工审批。
4. 信任可撤销、可过期、可审计。相关策略或配置变化与服务重启均使旧信任失效，会话历史可以恢复。
5. 团队版、后台、调度、频道、ACP、远程入口永不适用。
6. 不削弱现有安全不变量，不改变 `approval.enabled = false` 的 fail-closed 语义。

### 非目标

- 不做网络、安装、破坏性操作的自动放行。
- 不把通用 Shell、解释器、用户脚本或任意命令字符串纳入自动审批。
- 不做 skill / plugin / MCP stdio 进程的会话信任。
- 不做永久信任、跨会话信任或“一次配置全局免审 shell”。
- 不改团队版审批、审批矩阵或风险规则。
- 不在本设计内实现注释工具、个人导出、子代理。

---

## 3. 行为契约

### 3.1 三种状态

| 状态 | 生效方式 | 含义 |
| --- | --- | --- |
| `supervised` | 默认 | 今天的行为：写文件首次审批、可记住会话；shell 每次审批 |
| `trusted_workspace` | `service.json` 配置，服务启动后用于符合条件的本地个人会话 | 工作区写可自动审批，通用 Shell 逐次人工审批 |
| `trusted_session`（运行时状态） | 在 `trusted_workspace` 基础上，操作员通过 `zen session trust --shell` 确认 | 当前会话的合格结构化进程操作可按 Once 自动批准。会话结束、TTL、撤销、revision 变化或服务重启时失效 |

### 3.2 行为矩阵

| 操作 | `supervised` | `trusted_workspace` | `trusted_session`（已开 shell 信任） |
| --- | --- | --- | --- |
| 读文件 / 检索 | 放行 | 放行 | 放行 |
| `native.fs.write` / `native.fs.edit` / `native.fs.patch` | 首次审批，可记会话 | **符合条件时按 Session 自动审批** | 同左 |
| `native.shell.run` | 每次审批 | 每次审批 | 每次审批 |
| 经服务端批准纳入信任范围的结构化进程工具 | 每次审批 | 每次审批 | **按 Once 自动审批并审计** |
| skill / plugin / MCP stdio 可执行 | 每次审批 | 每次审批 | 每次审批（不随 shell 信任扩大） |
| 网络 / 安装 / 破坏性操作 | 逐次审批 | 逐次审批 | 逐次审批 |
| 凭据访问 / 主机提权 | 拒绝 | 拒绝 | 拒绝 |
| 后台 / 调度 / 频道 / ACP / 团队 | 现有行为 | 现有行为 | **永不适用** |

### 3.3 必须保持的不变量

1. **进程计划使用 `ApproveOnce` + `[Once]`**。每次自动批准仅授权当前执行计划，通用 Shell 的 Once 领域约束保留。
2. **每次执行有可追溯的审批记录**。首次自动批准与文件 grant 复用均关联审批请求、授权来源和执行。审计写入失败时关闭自动路径。
3. **信任状态和确认结果由服务端持有**。模型、工具参数、提示词和技能无法创建、扩大或伪造信任。
4. **进程批准和领取执行授权都校验信任**。两处均核验同一条信任记录及其 revision、运行实例和到期时间。撤销与领取执行授权在同一存储事务边界上确定先后顺序。
5. **团队版 fail-closed**：`zen-team` 配置校验直接拒绝非 `supervised` 状态，不提供隐藏开关。

---

## 4. 架构

### 4.1 组件

```mermaid
flowchart TD
    CLI["CLI / TUI 信任请求"] --> CONFIRM["受保护的本地操作员确认通道"]
    CONFIRM --> SVC["SessionTrustService"]
    CFG["校验后的个人版审批配置"] --> SVC
    TOOL["模型工具调用"] --> POLICY["现有策略准入"]
    POLICY --> FILE["PolicyToolApprovalHandoff"]
    POLICY --> PROCESS["ScopedApprovalHandoff"]
    FILE --> DB["SQLite 审批授权、信任及审计事务"]
    PROCESS --> DB
    SVC --> DB
    DB --> FILEEXEC["文件执行 binding"]
    DB --> CLAIM["begin_execution_intent"]
    CLAIM --> EXEC["进程派发与终态审计"]
```

| 组件 | 位置 | 职责 |
| --- | --- | --- |
| `ApprovalPresetProfile` 扩展 | `zen-agent-core` | 新增 `TrustedWorkspace`；新增 `session_shell_trust`、`acknowledge_risk`、`trust_ttl_seconds` 字段并校验个人版限定 |
| 本地操作员确认 | 服务控制面 | 通过受保护的操作员交互确认授权请求，向服务端返回绑定本次请求的结果 |
| `SessionTrustService` | `zen-agent-app` | 核验来源、确认、配置和会话，创建或撤销进程信任 |
| `PolicyToolApprovalHandoff` | `zen-agent-app` | 工作区写入自动解决为 `Session`，通过现有 grant 模型签发、复用 |
| `ScopedApprovalHandoff` | `zen-agent-app` | 对结构化进程计划按 `Once` 自动解决，沿用进程续跑 |
| `SessionShellTrustStorePort` 与 SQLite 适配器 | `zen-agent-ports`、`zen-agent-adapters` | 持久化信任与来源，和审批授权存储共用事务。自动批准、撤销和 `begin_execution_intent` 的先后由事务提交顺序决定 |
| CLI/TUI | `zen-agent-cli` / `zen-agent-tui-app` | `zen session trust/untrust`、`/trust shell`、状态展示 |

### 4.2 数据模型

工作区写入沿用现有 grant 表和结构化范围。自动签发的 grant 持久化签发来源、`trust_policy_revision` 和 `runtime_epoch`。迁移前该类已有 grant 按人工签发处理。自动签发的来源与绑定字段必须在创建事务中落库，绑定缺失或不一致时拒绝复用。进程信任在下表保留历史。

```sql
CREATE TABLE personal_session_shell_trust (
  trust_id        TEXT PRIMARY KEY,
  workspace_id    TEXT NOT NULL,
  session_id      TEXT NOT NULL,
  state           TEXT NOT NULL CHECK (state IN ('active', 'revoked', 'expired')),
  granted_by      TEXT NOT NULL,
  granted_at      TEXT NOT NULL,
  expires_at      TEXT NOT NULL,
  trust_policy_revision TEXT NOT NULL,
  runtime_epoch   TEXT NOT NULL,
  ended_at        TEXT,
  end_reason      TEXT
);

CREATE UNIQUE INDEX personal_session_shell_trust_active
  ON personal_session_shell_trust(session_id)
  WHERE state = 'active';
```

- `runtime_epoch` 由服务端在每次启动时生成，即使配置和 session ID 相同也会更新。`trust_policy_revision` 覆盖审批开关、preset、允许作用域、进程信任配置、有效期、风险规则、允许的进程契约和后端信任策略。保留现有审批请求和文件 grant 的领域 revision，用于原有范围检查。
- 进程信任的到期时间由实际确认的 TTL 计算。有效记录必须属于当前会话和工作区，状态为 `active`，当前时间早于到期时间，且 revision、epoch 和会话生命周期均有效。读取可以延迟改写失效状态，历史仍然保留。
- 新授权在同一 SQLite 写事务内重新判定既有 `active` 记录。仍有效时幂等返回原记录，保留其 ID 和到期时间。已到期、revision 过时或 epoch 过时的记录先转为 `expired` 并记录原因，再插入拥有新 `trust_id` 的记录。已撤销的记录保留 `revoked`。延长有效期要先撤销再明确确认。
- 自动批准的进程请求持久化绑定 `trust_id`、`trust_policy_revision`、`runtime_epoch`、session、workspace、到期上界、执行 ID 和计划摘要。`trust_id` 标识单次授权，重授不能使旧审批重新有效。

### 4.3 工作区写流程

```text
native.fs.write / native.fs.edit / native.fs.patch
  → policy: RequireApproval
  → PolicyToolApprovalHandoff 创建 workspace-session 请求
  → 有范围覆盖的人工 grant？按现有规则复用
  → 有范围覆盖的自动 grant？在复用事务中核验本次来源、当前 preset、revision 和 epoch
  → 无可用 grant？满足个人版、本地会话、trusted_workspace 及原有写入保护时
      自动按 Session 解决，持久化 grant 来源与绑定，提交审计
  → 其他情况按现有路径等待人工审批或拒绝
```

人工和自动签发沿用同一套 grant 范围、到期、撤销及敏感路径检查。自动 grant 每次复用还须满足与自动签发相同的来源和配置条件，包括有效果执行启用、本次调用的服务端来源符合条件、请求允许 Session，以及请求、grant 与当前会话的工作区一致。候选自动 grant 失效时可继续寻找覆盖范围的人工 grant。切回 `supervised` 后按原有人工 grant 规则处理，恢复原配置也不会让旧自动 grant 复活。重启后仍在 `trusted_workspace` 的会话可按当前规则重新签发。

自动签发事务写入审批结果、grant、来源和审计。返回可执行 binding 须经过现有原子消费流程。复用事务将来源校验、授权消费与审计一起提交。失败按现有 fail-closed 路径处理。

### 4.4 进程信任和审批流程

#### 开启会话信任

CLI/TUI 向服务申请一次性确认请求。服务保存随机挑战，绑定操作员、`grant_shell_trust`、session、workspace、TTL、当前 revision 和 epoch，确认窗口为 120 秒。确认通道使用平台提供的受保护本地交互，显示这些授权信息及可自动审批的工具范围。服务端只接受受信任验证方为本次挑战给出的显式用户确认结果，并在同一事务中消费挑战、创建信任和写授权审计。请求重放、过期、篡改绑定或确认失败均不得创建或延长信任。

普通 gRPC 可发起挑战，无法提交受保护通道的确认结果。`LocalInteractive` 和 `ExistingClient` 继续用于准入分类，操作员身份以受保护通道核验为准。禁止依赖客户端传入的交互标志、环境变量、`--yes` 或仅能证明本机来源的凭据作为确认。Phase 0 须在实际目标平台证明操作员确认通道成立。缺少证明的环境保持进程信任关闭。

#### 结构化进程准入

自动审批仅适用于有固定服务端契约且显式登记的内置结构化工具。每个契约绑定可执行文件身份，采用类型化参数，校验并封存工作区输入和输出路径，固定可写范围，限制子进程和脚本执行，并要求后端证明网络已禁用及所需的文件约束已经生效。风险标签、`network=None` 或后端名称仅用于核验计划，不能单独作为入选证明。网络、安装及破坏性操作保留现有审批或拒绝规则。

```text
内置结构化进程工具
  → 现有策略与后端证明校验，生成 ApproveOnce / [Once] 计划
  → ScopedApprovalHandoff 创建绑定到执行计划的 Pending 请求
  → 审批事务复核候选请求、进程契约、当前信任和本次调用的服务端来源
  → 合格时写信任绑定与 approval.trust.auto_approved，按 Once 批准
  → 现有进程续跑调用 begin_execution_intent，原子复核绑定并领取执行授权
  → 领取成功后派发，进入现有终态审计和恢复流程
```

通用 `native.shell.run` 沿用 `admit_opaque_shell` 的人工 Once 路径，不能通过解释命令字符串转换为结构化自动审批。进程信任只适用于生产中明确登记并走完端到端验收的契约。Phase 0 可使用现有测试用结构化进程描述符验证链路，测试夹具不能作为可发布的生产能力。

### 4.5 失效与撤销

| 事件 | 结果 |
| --- | --- |
| 会话结束 | 当前会话的进程信任和自动文件 grant 失效 |
| TTL 到期 | 对应信任或 grant 失效，读取可以延迟改写状态 |
| `zen session untrust --shell` | 同一事务撤销进程信任和该会话尚未使用的确认挑战，保留待人工处理的 Pending 请求 |
| 相关配置或策略 revision 变化 | 旧绑定失效。继续使用新 revision 需要重新签发或确认 |
| 服务重启 | 切换到新 epoch。旧自动文件 grant、进程信任和未领取的进程自动审批失效，历史记录和 session ID 可以保留 |
| 证明不足、后端不就绪或审计失败 | 关闭对应自动路径，由现有策略决定人工审批或拒绝 |

配置切换通过服务重启生效。若相关策略允许在进程内更新，每次生效都使用新 revision，即使之后恢复相同策略内容。自动批准和授权领取核验服务端的当前 revision。

`begin_execution_intent` 成功提交是进程派发的授权界线。自动批准事务和领取事务须在取得 SQLite 写锁后，以当前时间重新校验同一个 `trust_id` 的状态、到期时间、revision、epoch、会话和计划绑定。撤销先提交时，未领取的自动审批不得派发，即使请求已处于 Approved。原自动审批及其审计保留，续跑按现有失败处理结束或建立新的人工请求。禁止以同一份自动审批重试。执行意图先提交时，本次派发已取得授权，撤销只约束后续领取。已启动的操作可走既有取消路径。进程重启恢复继续使用现有执行意图对账规则，旧 epoch 的自动审批不能用于重新派发。

### 4.6 审计

新增三类事件，沿用现有审计通道：

| 事件 | 关键字段 |
| --- | --- |
| `approval.trust.granted` | trust_id、session、workspace、granted_by、expires_at、trust_policy_revision、runtime_epoch |
| `approval.trust.auto_approved` | source、request_id、trust_id 或 grant_id、tool、risk_classes、execution_id、计划摘要（进程）、trust_policy_revision、runtime_epoch |
| `approval.trust.revoked` | trust_id、reason、actor |

要求：

- 审计与对应的授权、撤销或自动审批状态在同一事务提交。自动文件 grant 的复用审计关联原始签发记录、grant ID 与本次请求。
- 自动审批审计只记录结构化工具标识、计划摘要及授权绑定。原始命令、参数和确认凭据不进入信任审计。
- `zen session inspect --json` 与 `zen ops approval` 可区分已批准、已领取和终态，保留失效信任的审批历史。

---

## 5. 配置契约

继续使用现有 `approval` 块，扩展 `preset`：

```json
"approval": {
  "enabled": true,
  "preset": "trusted_workspace",
  "session_shell_trust": "allowed",
  "acknowledge_risk": true,
  "trust_ttl_seconds": 3600,
  "request_ttl_seconds": 300,
  "session_grant_ttl_seconds": 3600,
  "require_execution_audit": true,
  "risk_rules": {
    "read": "allow",
    "workspace_write": "approve",
    "process_execute": "approve_once",
    "network": "approve_once",
    "install": "approve_once",
    "destructive": "approve_once",
    "credential_access": "deny",
    "host_elevation": "deny"
  }
}
```

字段语义：

- `preset`: `supervised`（默认）| `trusted_workspace`
- `session_shell_trust`: `forbidden`（默认）| `allowed`。仅允许操作员请求开启结构化进程信任，实际授权还要求本地确认通道和适用工具已经就绪。
- `acknowledge_risk`: `preset = trusted_workspace` 或 `session_shell_trust = allowed` 时必须为 `true`
- `trust_ttl_seconds`: 默认 3600，范围 60–28800。CLI 请求的 TTL 必须处于同一范围，且不得高于服务配置上限。
- `approval.enabled = false` 语义不变，仍是“拒绝有效果执行”，不是“免审批”

校验规则：

1. `session_shell_trust = allowed` 要求 `preset = trusted_workspace`；`supervised` 下拒绝，因为 shell 信任在语义上已蕴含工作区写信任。
2. `preset = trusted_workspace` 或 `session_shell_trust = allowed` 要求 `auth.mode = local_dev_single_user`；`team_enforced` 拒绝启动。
3. 现有 `risk_rules` 校验保持不变；信任**不是**通过把 `workspace_write` 改成 `allow` 实现的，避免与“写和进程不得 auto-allow”的既有约束冲突。
4. `require_execution_audit = false` 仍然拒绝启动。
5. 进程信任的确认通道或生产工具集合不可用时，服务拒绝开启会话进程信任，独立判定工作区写入能力。若 Phase 0 无法证明确认和结构化执行边界，本版本保持进程信任关闭。

---

## 6. CLI / TUI

```text
zen session trust <session-id> --shell [--ttl-seconds 3600]
zen session untrust <session-id> [--shell]
zen session inspect <session-id>          # 输出 trust 状态、到期时间、最近自动批准
```

TUI：

- `/trust shell`、`/untrust shell`
- 状态栏显示 `trusted: structured process`。检查详情展示已授权的工具范围、到期时间及最近的自动批准。
- 确认界面注明通用 Shell 仍逐次审批。状态展示根据当前信任有效性更新，服务重启后恢复会话时重新读取。

约束：

- 只接受 `auth.mode = local_dev_single_user` 的本地个人会话。CLI 与 TUI 使用同一确认契约。`--shell` 与 `/trust shell` 是请求开启结构化进程信任的入口。
- 无受保护通道确认的普通本地客户端不能开启信任。非交互、后台、调度、频道、ACP、团队及远程入口拒绝信任请求。
- 撤销也须验证本地操作员身份并绑定目标会话。撤销提交后立即约束尚未领取的进程授权，语义见 §4.5。

---

## 7. 失败模式（fail-closed）

| 情况 | 行为 |
| --- | --- |
| 信任或 grant 存储读取失败 | 关闭对应自动路径，由现有策略决定人工审批或拒绝 |
| 审计写入失败 | 不自动解决，按现有执行审计失败路径处理 |
| 后端证明不足、未登记契约或通用 Shell | 进入现有人工审批或拒绝路径 |
| 确认缺失、过期、重放或绑定不符 | 拒绝创建信任 |
| 信任绑定到旧 revision、旧 epoch 或其他会话 | 拒绝自动批准及未领取的自动执行授权 |
| 自动解决与撤销并发 | 撤销先提交则禁止自动领取。已批准但尚未领取的请求不得派发 |
| grant 已过期仍占用 active 索引 | 重授事务结束旧记录后插入新记录，并发重授只产生一条有效记录 |
| 模型尝试构造 trust/auto-approve 入口 | 工具目录中不存在该入口；测试显式断言 |
| 团队/后台/ACP/远程尝试 | 校验直接拒绝或忽略，永不自动通过 |

---

## 8. Phase 0 探针（实施前必须完成）

Phase 0 只通过现有入口和最小测试夹具验证设计。自动审批的内部接口由对应的准入或续跑路径调用，模型工具目录、通用审批响应 RPC 和插件入口均不得暴露该接口。六项探针按以下条件判定是否通过。

| 探针 | 验证路径 | 通过条件 |
| --- | --- | --- |
| 1. 进程范围（§4.4） | 通过真实工具准入提交结构化测试操作和 `native.shell.run`，在同一会话、已授权并具备后端证明时比较结果 | 合格结构化请求可按 Once 自动批准。通用 Shell 即使具有相同风险标签和 `network=None` 仍等待人工审批。未登记契约、越界路径、未证明的控制及网络、安装、破坏性操作均无法命中自动分支 |
| 2. 操作员确认（§4.4） | 从实际目标平台的 CLI/TUI 确认通道取得服务端可验证的交互结果，再用普通回环 gRPC、非交互客户端和重放请求执行负例 | 有效确认仅能授权指定操作员、会话、工作区及 TTL 一次。仅有 `LocalInteractive` / `ExistingClient`、过期、绑定错误或重放均无法创建信任 |
| 3. 文件 grant 与降级（§4.3） | 走 `PolicyToolApprovalHandoff` 完成首次自动 Session 审批及同会话复用。保留数据库并重启至 `supervised`，按原 ID 恢复会话，再切回原配置 | 自动签发和复用各有审计。旧自动 grant 在降级后不能复用，切回原配置也不会复活。覆盖同一范围的人工 grant 仍按当前人工规则使用。自动签发或复用审计失败时不产生可执行 binding |
| 4. 撤销与执行领取（§4.5） | 在候选读取后、自动批准后和领取后设置确定性并发屏障，分别提交撤销。用同样的领取点验证到期、revision 变化、重授和服务重启 | 撤销先于批准时不得自动批准。批准后撤销先于领取时无后端派发。领取先提交的执行最多派发一次并照常对账。相同 session ID 的旧 epoch 或旧 `trust_id` 不得领取 |
| 5. 实际进程续跑（§4.4） | 通过 `ScopedApprovalHandoff` 创建带执行计划的 Once 请求，沿真实进程续跑调用 `begin_execution_intent`，使用可计数后端验证派发与恢复 | 审批、执行意图和终态审计关联同一请求与计划。自动审批只产生 Once 授权。派发前的必要审计失败时不派发，重复提交或恢复不会重复派发。通用 Shell 的人工续跑保留 |
| 6. 同会话重授（§4.2） | 在实际 SQLite 信任表中留下过期、旧 revision 或旧 epoch 的 active 行，再发起确认；同时覆盖重复授权和并发重授 | 有效旧记录幂等返回且原 TTL 不延长。失效旧记录在重授事务中结束，新记录有独立 ID，历史可查询且同一会话最多一条 active 记录 |

探针结果写入实施版本对应的 `docs/plans/` 目录，例如 `docs/plans/v0.28.0/probe.md`。记录实际入口、后端、正负例和失败点。文件与进程能力各自通过后才可启用。进程部分缺少平台上的确认能力、原子领取证明或合格的生产工具时，进程信任保持关闭，通用 Shell 继续走人工审批。文件部分失败时保留现有人工 Session 签发和复用流程。

---

## 9. 测试与验收

| 对应探针 | 验收用例 |
| --- | --- |
| 1. 进程范围 | 已信任会话中的已登记生产工具可逐次自动审批。通用 Shell、解释器或用户脚本、网络、安装、破坏性操作、越界路径、缺少强制隔离证明的后端和 skill/plugin/MCP 不能自动通过。后台、调度、频道、ACP、团队及远程入口均不继承信任 |
| 2. 操作员确认 | CLI 与 TUI 显示授权范围，真实本地确认成功；普通回环 gRPC、非交互客户端、重放、过期及错误会话、工作区、TTL 的证明均失败。信任凭据不进入模型上下文或审计 |
| 3. 文件 grant 与降级 | 首次自动签发 Session、第二次复用，来源可查。用同一 SQLite 数据库和 session ID 在 `supervised` 重启后，旧自动 grant 不通过，人工 grant 仍可使用。切回原配置后只允许新签发；受保护路径及原有人工审批仍正确 |
| 4. 撤销与执行领取 | 验证撤销发生在批准前、批准后领取前和领取后三种顺序，按 §4.5 检查实际派发计数。过期、revision 变化或重新授权后旧批准无法领取。重启保留审计与会话历史，旧 epoch 的信任及未领取的自动授权失效 |
| 5. 实际进程续跑 | 一次自动批准、一次执行意图、一次派发及对应终态审计均关联同一请求和执行计划。故障注入验证审计失败不放行，续跑重试和恢复不重复派发，通用 Shell 的人工 Once 与原进程续跑能正常完成 |
| 6. 同会话重授 | 到期、revision 变化、重启后可重新确认并拿到新 `trust_id`。确认重试或并发重授只保留一条有效记录，历史有效期不延长，旧记录及结束原因可查询 |
| 配置与界面回归 | 默认 `supervised`。缺风险确认、TTL 越界、团队启用和 `supervised + session_shell_trust=allowed` 均拒绝。保留 `enabled=false` 的行为。检查 CLI/TUI 的授权、撤销、状态与审计展示。模型工具目录不出现信任管理或自动批准入口 |

---

## 10. Dogfooding 验收

写第一章时：

1. 开启 `trusted_workspace`，普通工作区内的合格改稿操作无需手动确认。
2. 从通用 Shell 运行 Pandoc 或 Python 时，仍逐条审批。若已有通过验收的内置结构化工具，经本地确认后验证该工具可以逐次自动获批。
3. 在 `zen session inspect` 和 `zen ops approval` 查看自动审批、文件 grant 复用以及实际派发结果。
4. 撤销后，结构化工具的新请求回到人工审批，尚未领取的自动审批不会派发。
5. 切回 `supervised` 后重启，恢复原会话并验证自动 grant 和进程信任失效，审批历史仍可查看。

---

## 11. 风险与未决

| 风险 | 缓解 |
| --- | --- |
| 自动解决路径与人类 ingress 混用，形成“模型自批” | Phase 0 只允许 admission 调用的窄方法；工具目录断言无入口；审计绑定 execution |
| 固定风险标签被当成实际操作能力 | 通用 Shell 保留人工审批，每个可自动审批的结构化工具需单独验证可执行文件、参数、路径和后端约束 |
| 本机来源被当成操作员确认 | 通过受保护的本地通道确认，证明绑定具体请求且只消费一次 |
| 审计记录命令泄露敏感参数 | 只记录工具标识及计划摘要 |
| 重启恢复或并发撤销使旧信任被沿用 | 文件 grant 复用及进程执行领取校验当前 revision 和 epoch，撤销和领取事务确定派发授权的先后 |
| 用户误以为 `enabled=false` 是免审批 | 文档与启动报错明确说明；不改变其语义 |
| 团队版被误开 | 配置校验 fail-closed；测试覆盖 |

未决但不在本设计内：注释工具、个人导出、子代理的工具收窄与预算模型。

---

## 12. 范围外

- `autonomous`（网络/安装自动放行）
- 通用 Shell、解释器和任意脚本的自动审批
- skill / plugin / MCP stdio 的会话信任
- 永久信任、跨会话信任、远程 HTTP 信任
- 团队版审批矩阵与风险规则变更
- 注释工具、个人导出、子代理

---

## 13. 与后续子项目的关系

本设计减少常规改稿和受限结构化进程操作中的手动审批。后续子项目可按同一信任边界接入。

1. **注释工具**：消费书稿目录与 `notes.csv`，提供锚点/注号/引文校验；默认只读，写操作复用本设计的 workspace 信任。
2. **个人导出**：Markdown 脚注 → docx/PDF。外部转换器可以通过内置结构化工具单独申请加入 `trusted_session` 的操作范围，并按 §4.4 验证。
3. **子代理**：模型可调用的委托工具。子会话拥有独立授权边界，后续单独设计工具范围与预算。

本设计不提前实现这三项，但为它们保留“本地交互会话 + 可审计信任”的基础。
