# 个人版审批信任模式设计方案（trusted_workspace / trusted_session）

> **状态**：设计待审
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
| 个人策略对 `fs.write/edit/patch`、`native.shell.run`、web 等硬编码 `RequireApproval` | [`static_personal_policy.rs`](../../../crates/zen-agent-adapters/src/policy/static_personal_policy.rs) |
| 普通文件写入已有 workspace-session grant 复用路径：首次批准可选 `Session`，后续同会话/同工作区不再弹 | `91fe1a07` 与 [补丁计划](../../plans/2026-11-30-personal-workspace-write-session-approval-patch-plan.md) |
| 普通 shell 的执行计划固定 `ApproveOnce` + `[Once]`，且领域层禁止可写 opaque shell 使用非 Once 作用域 | [`opaque_shell_admission.rs`](../../../crates/zen-agent-app/src/app/opaque_shell_admission.rs)；[`sandbox_plan.rs`](../../../crates/zen-agent-domain/src/sandbox_plan.rs) `opaque writable shell authority is once-only` |
| 现有审批响应路径围绕人类 ingress 构建，服务端自动解决需要单独的安全路径 | `respond_approval_from_ingress`、`TrustedIngressContext` 相关实现 |

结论：**“关闭审批”不能实现为策略直接 `Allow`**。正确做法是把“信任”作为审批的**解决方式**，保留每次执行的审批记录、沙箱计划、审计与撤销语义。

---

## 2. 目标与非目标

### 目标

1. 个人版新增 `trusted_workspace` 配置档，默认仍是 `supervised`。
2. `trusted_workspace`：个人本地交互会话中的工作区写入不再弹审批，首次写入自动按 `Session` 解决并建立可复用 grant。
3. `trusted_session` 是运行时状态：在 `trusted_workspace` 基础上，操作员对**当前会话**显式开启 shell 信任；本会话内 `native.shell.run` 的 Once 审批由服务端自动解决，仍逐条写审计。
4. 信任可撤销、可过期、可审计；策略或配置 revision 变化立即失效。
5. 团队版、后台、调度、频道、ACP、远程入口永不适用。
6. 不削弱现有安全不变量，不改变 `approval.enabled = false` 的 fail-closed 语义。

### 非目标

- 不做网络、安装、破坏性操作的自动放行。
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
| `trusted_workspace` | `service.json` 配置，新本地交互会话继承 | 工作区写不再弹审批；shell、网络、安装、破坏性仍逐次审批 |
| `trusted_session`（运行时状态） | 在 `trusted_workspace` 基础上，每会话显式 `zen session trust --shell` | 本会话 `native.shell.run` 自动通过；会话结束、TTL、撤销或 revision 变化即失效 |

### 3.2 行为矩阵

| 操作 | `supervised` | `trusted_workspace` | `trusted_session`（已开 shell 信任） |
| --- | --- | --- | --- |
| 读文件 / 检索 | 放行 | 放行 | 放行 |
| `fs.write` / `fs.edit` / `fs.patch` | 首次审批，可记会话 | **自动放行** | 自动放行 |
| `native.shell.run` | 每次审批 | 每次审批 | **自动通过 + 审计** |
| skill / plugin / MCP stdio 可执行 | 每次审批 | 每次审批 | 每次审批（不随 shell 信任扩大） |
| 网络 / 安装 / 破坏性操作 | 逐次审批 | 逐次审批 | 逐次审批 |
| 凭据访问 / 主机提权 | 拒绝 | 拒绝 | 拒绝 |
| 后台 / 调度 / 频道 / ACP / 团队 | 现有行为 | 现有行为 | **永不适用** |

### 3.3 必须保持的不变量

1. **沙箱计划仍是 `ApproveOnce` + `[Once]`**。`opaque writable shell authority is once-only` 不拆；自动解决的是审批请求，不是取消计划授权。
2. **每次执行仍有审批记录**。自动通过写入明确 reason（`approval.trust.auto_approved`）、会话、工具、命令摘要、策略 revision；不是无记录放行。
3. **信任状态只由服务端持有**。模型、工具参数、提示词、技能挂载都不能创建、扩大或伪造信任。
4. **失效条件明确**：会话结束、TTL 到期、`zen session untrust`、策略/配置 revision 变化、sandbox 未就绪、审计写入失败——任一发生即回到人工审批或拒绝。
5. **团队版 fail-closed**：`zen-team` 配置校验直接拒绝非 `supervised` 状态，不提供隐藏开关。

---

## 4. 架构

### 4.1 组件

```mermaid
flowchart TD
    CFG["service.json approval.preset / trust_ttl_seconds"] --> CORE["zen-agent-core 配置校验"]
    CLI["zen session trust/untrust"] --> SVC["SessionTrustService (app)"]
    TUI["TUI /trust shell"] --> SVC
    SVC --> STORE["SessionShellTrustStore (SQLite)"]
    SVC --> AUDIT["审批/运行时审计"]
    TOOL["模型工具调用"] --> POLICY["StaticPersonalPolicyEvaluator"]
    POLICY --> HANDOFF["PolicyToolApprovalHandoff"]
    HANDOFF --> RESOLVER["ApprovalTrustResolver"]
    RESOLVER --> STORE
    RESOLVER --> AUTHORITY["ApprovalAuthorityStore"]
    RESOLVER --> AUDIT
    AUTHORITY --> EXEC["沙箱执行 / 文件工具"]
```

| 组件 | 位置 | 职责 |
| --- | --- | --- |
| `ApprovalPresetProfile` 扩展 | `zen-agent-core` | 新增 `TrustedWorkspace`；新增 `session_shell_trust`、`acknowledge_risk`、`trust_ttl_seconds` 字段并校验个人版限定 |
| `SessionShellTrustStorePort` | `zen-agent-ports` | 授权、撤销、读取单个会话的 shell 信任 |
| SQLite adapter + schema | `zen-agent-adapters` | 持久化 `personal_session_shell_trust`；WAL 事务 |
| `SessionTrustService` | `zen-agent-app` | 校验 origin/身份/沙箱就绪，创建/撤销信任，写审计 |
| `ApprovalTrustResolver` | `zen-agent-app` | 在 `PolicyToolApprovalHandoff` 创建请求后、进入人工等待前，判断是否可自动解决 |
| 自动解决路径 | `policy_tool_approval_handoff` + `approval_authority_store` | 工作区写按 `Session` 自动解决并落 grant；shell 按 `Once` 自动解决 |
| CLI/TUI | `zen-agent-cli` / `zen-agent-tui-app` | `zen session trust/untrust`、`/trust shell`、状态展示 |

### 4.2 数据模型

只持久化 shell 信任；workspace 信任由 `preset` 与执行 origin 推导，不额外建表。

```sql
CREATE TABLE personal_session_shell_trust (
  trust_id        TEXT PRIMARY KEY,
  workspace_id    TEXT NOT NULL,
  session_id      TEXT NOT NULL,
  state           TEXT NOT NULL CHECK (state IN ('active', 'revoked', 'expired')),
  granted_by      TEXT NOT NULL,
  granted_at      TEXT NOT NULL,
  expires_at      TEXT NOT NULL,
  policy_revision TEXT NOT NULL,
  revoked_at      TEXT,
  revoke_reason   TEXT
);

CREATE UNIQUE INDEX personal_session_shell_trust_active
  ON personal_session_shell_trust(session_id)
  WHERE state = 'active';
```

约束：

- `expires_at` = `granted_at + trust_ttl_seconds`；会话结束即失效，不依赖后台改写
- `policy_revision` 是审批策略与相关配置的摘要 revision；读取时与当前值比对，不一致即视为不信任
- 同一会话只允许一条 `active` 记录；重复 grant 幂等返回现有记录
- 读取时同时校验 `state`、`expires_at`、`policy_revision`；过期不自动改写为 `expired` 也可以，但结果必须是“不信任”
- 撤销是状态迁移，不删除历史

### 4.3 工作区写流程

```text
fs.write / fs.edit / fs.patch
  → policy: RequireApproval
  → PolicyToolApprovalHandoff 创建 workspace-session 请求
  → 已有覆盖 grant？是：走现有复用路径
  → 否：preset = trusted_workspace 且 origin = LocalInteractive 且个人版？
      是：自动按 Session 解决 + 写审计 + 建立 grant
      否：进入人工审批
```

首次自动解决等同用户选择 `Session`，因此后续复用、过期、撤销、敏感路径检查全部走现有实现，不新增第二套 grant。

### 4.4 Shell 流程

```text
zen session trust <session-id> --shell
  → 校验：personal、LocalInteractive、当前进程 ExistingClient（本地 CLI/TUI 客户端身份）、sandbox ready（readiness 已启用且通过证明）
  → 写 personal_session_shell_trust(active)
  → 审计 approval.trust.granted

native.shell.run
  → 计划 ApproveOnce + [Once]
  → PolicyToolApprovalHandoff 创建 Once 请求
  → ApprovalTrustResolver 检查：
       trust active？
       session/workspace 匹配？
       policy_revision 匹配？
       origin = LocalInteractive？
       risk 恰为 {ProcessExecute, WorkspaceWrite}？
       network = None？
       backend ∈ {WindowsNative, LinuxNative} 或已验证的本地 Docker？
  → 全部满足：自动按 Once 解决 + 审计 approval.trust.auto_approved
  → 否则：进入人工审批
  → 走原有 continuation 与终态审计
```

关键点：**不新增 shell 的可复用 grant**。每个命令仍是一次性授权；信任只决定“这次请求是否由服务端代替人批准”。

### 4.5 失效与撤销

| 事件 | 结果 |
| --- | --- |
| 会话结束 | 下一次执行不再命中信任 |
| TTL 到期 | 不再命中；无需后台任务改写状态 |
| `zen session untrust --shell` | 立即 `revoked`；已进入 Pending 的人工审批不被改写 |
| 配置/策略 revision 变化 | 读取时 revision 不匹配，视为不信任 |
| sandbox 未就绪 | 拒绝自动解决，回到人工或直接拒绝 |
| 审计写入失败 | 不自动解决；按现有 fail-closed 路径处理 |

配置切换到 `trusted_workspace` 或切回 `supervised` 均需重启服务；重启会结束现有会话，旧信任自然失效，不需要额外的运行时热切换。

### 4.6 审计

新增三类事件，沿用现有审计通道：

| 事件 | 关键字段 |
| --- | --- |
| `approval.trust.granted` | trust_id、session、workspace、granted_by、expires_at、policy_revision |
| `approval.trust.auto_approved` | source（`preset_trusted_workspace` / `session_shell_trust`）、trust_id（可空）、tool、risk_classes、command_digest（shell）、execution_id、policy_revision |
| `approval.trust.revoked` | trust_id、reason、actor |

要求：

- 先成功写审计，再自动解决；审计失败则不自动解决
- shell 命令只记录摘要与有界预览，避免敏感参数进入审计
- `zen session inspect --json` 与 `zen ops approval` 都能看到自动批准记录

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
- `session_shell_trust`: `forbidden`（默认）| `allowed`；仅表示“允许某会话显式开启”，不会自动给任何会话 shell 信任
- `acknowledge_risk`: `preset = trusted_workspace` 或 `session_shell_trust = allowed` 时必须为 `true`
- `trust_ttl_seconds`: 默认 3600，范围 60–28800；会话结束即失效
- `approval.enabled = false` 语义不变，仍是“拒绝有效果执行”，不是“免审批”

校验规则：

1. `session_shell_trust = allowed` 要求 `preset = trusted_workspace`；`supervised` 下拒绝，因为 shell 信任在语义上已蕴含工作区写信任。
2. `preset = trusted_workspace` 或 `session_shell_trust = allowed` 要求 `auth.mode = local_dev_single_user`；`team_enforced` 拒绝启动。
3. 现有 `risk_rules` 校验保持不变；信任**不是**通过把 `workspace_write` 改成 `allow` 实现的，避免与“写和进程不得 auto-allow”的既有约束冲突。
4. `require_execution_audit = false` 仍然拒绝启动。

---

## 6. CLI / TUI

```text
zen session trust <session-id> --shell [--ttl-seconds 3600]
zen session untrust <session-id> [--shell]
zen session inspect <session-id>          # 输出 trust 状态、到期时间、最近自动批准
```

TUI：

- `/trust shell`、`/untrust shell`
- 状态栏显示 `trusted: shell` 徽标
- 信任态下不再弹 shell 审批，但状态必须可见，避免“不知道为什么没弹”

约束：

- 只接受 `auth.mode = local_dev_single_user`、当前进程 `ExistingClient` 的本地交互会话
- 非交互、后台、ACP、远程入口执行该命令直接报错，不写任何状态
- 撤销立即生效；已进入 Pending 的人工审批不被自动改写
- CLI 与 TUI 都走同一服务端校验，客户端不能自行决定信任

---

## 7. 失败模式（fail-closed）

| 情况 | 行为 |
| --- | --- |
| trust store 读取失败 | 视为不信任，进入人工审批或拒绝 |
| 审计写入失败 | 不自动解决，按现有执行审计失败路径处理 |
| sandbox 未就绪 | 不自动解决；shell 直接拒绝执行 |
| trust 记录与 session/workspace/revision 不匹配 | 视为不信任 |
| 自动解决与撤销并发 | 以 store 原子状态为准；撤销后不再自动通过 |
| 模型尝试构造 trust/auto-approve 入口 | 工具目录中不存在该入口；测试显式断言 |
| 团队/后台/ACP/远程尝试 | 校验直接拒绝或忽略，永不自动通过 |

---

## 8. Phase 0 探针（实施前必须完成）

现有审批响应围绕人类 ingress 构建，不能默认服务端可以安全地自动解决。实施计划的第一阶段只做验证，不进入正式功能：

1. 在 `PolicyToolApprovalHandoff` 创建 Pending 请求后，新增一个**只供 admission 调用**的窄 store 方法，原子完成：校验请求仍 Pending → 写 `approval.trust.auto_approved` 审计 → 置为 Approved → 返回可执行 binding。
2. 验证 shell 的 Once continuation 在该路径下能正常执行，且计划仍是 `ApproveOnce/[Once]`。
3. 验证工作区写首次自动按 `Session` 解决后，第二次写能命中现有 grant 复用。
4. 验证模型可见工具目录不包含 trust/auto-approve 类工具。
5. 若探针失败：退回“预建 workspace-session grant + shell 独立窄自动批准方法”，不降低领域不变量。

探针输出写入实施版本对应的 `docs/plans/` 目录（例如 `docs/plans/v0.28.0/probe.md`）的验证记录，再据结果决定正式实现细节。

---

## 9. 测试与验收

| 层 | 用例 |
| --- | --- |
| 配置 | 默认 `supervised`；团队拒绝；缺 `acknowledge_risk` 拒绝；TTL 越界拒绝；`enabled=false` 语义不变；`supervised + session_shell_trust=allowed` 拒绝 |
| 域/存储 | trust 记录校验；过期；撤销；revision 变化；并发 grant/revoke；重启持久化；重复 grant 幂等 |
| 准入 | `trusted_workspace` 首次写自动通过且第二次命中 grant；无 trust 时 shell 仍弹；有 trust 时 shell 自动通过；skill/plugin/MCP 不自动；网络/安装/破坏性不自动；后台/ACP/团队不生效 |
| 审计 | 每次自动批准有记录；审计失败不放行；命令摘要不泄露敏感内容 |
| CLI/TUI | trust/untrust/inspect；状态徽标；非交互会话拒绝；撤销后下一条 shell 恢复审批 |
| 回归 | 现有 workspace-session grant、once-only shell、team policy、approval continuation 测试全绿 |

---

## 10. Dogfooding 验收

写第一章时：

1. 开启 `trusted_workspace`，改稿全程**零写文件审批**。
2. 需要跑 Pandoc/Python 时，`zen session trust --shell` 一次，本会话内**零 shell 审批**。
3. 每条自动通过都能在 `zen session inspect` / `zen ops approval` 里查到。
4. `untrust` 后下一条 shell 立即恢复审批。
5. 中途改策略 revision，trust 立即失效。

---

## 11. 风险与未决

| 风险 | 缓解 |
| --- | --- |
| 自动解决路径与人类 ingress 混用，形成“模型自批” | Phase 0 只允许 admission 调用的窄方法；工具目录断言无入口；审计绑定 execution |
| shell 信任扩大后被用于任意代码执行 | 仍受沙箱、workspace 边界、network=None、TTL、会话级撤销约束 |
| 审计记录命令泄露敏感参数 | 只记录摘要和有界预览 |
| 配置 revision 与运行中策略不一致 | trust 读取时比对 revision；重启后才重新加载配置 |
| 用户误以为 `enabled=false` 是免审批 | 文档与启动报错明确说明；不改变其语义 |
| 团队版被误开 | 配置校验 fail-closed；测试覆盖 |

未决但不在本设计内：注释工具、个人导出、子代理的工具收窄与预算模型。

---

## 12. 范围外

- `autonomous`（网络/安装自动放行）
- skill / plugin / MCP stdio 的会话信任
- 永久信任、跨会话信任、远程 HTTP 信任
- 团队版审批矩阵与风险规则变更
- 注释工具、个人导出、子代理

---

## 13. 与后续子项目的关系

本设计是写作能力线的第一步，只解决“改稿与本地命令不被打断”。后续：

1. **注释工具**：消费书稿目录与 `notes.csv`，提供锚点/注号/引文校验；默认只读，写操作复用本设计的 workspace 信任。
2. **个人导出**：Markdown 脚注 → docx/PDF；执行外部转换器时复用 `trusted_session` 的 shell 信任。
3. **子代理**：模型可调用的委托工具；其子会话默认不继承 shell 信任，需单独设计工具收窄与预算。

本设计不提前实现这三项，但为它们保留“本地交互会话 + 可审计信任”的基础。