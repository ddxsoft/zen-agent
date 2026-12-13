# zen-personal MCP stdio 写工具放开设计方案

> **状态**：**Deferred（2026-12-13）**。当前迭代不实施，仅作为本地 stdio MCP 写工具治理的参考设计。
> **deferred 原因**：animation-agent 的 v0.8.0 集成设计首批只开放 HTTP MCP 只读查询（`animation_project_inspect` / `animation_run_show` / `animation_shot_inspect`），受控写入在其路线中属单独扩展项；且 `animation-agent-mcp` 尚未实现。HTTP 只读集成本身不需要本设计中的写入能力。
> **恢复条件**：animation-agent 开放 stdio 写工具，且需要在 Zen 会话中写工作区时，再启用本文。
> **日期**：2026-12-13
> **目标版本**：建议 `v0.29.0` MCP 能力线；版本号由发行流程确定
> **范围**：`zen-personal` 本地交互会话中的本地 stdio MCP 写工具；`zen-team`、远程 HTTP/SSE、mobile、channel、scheduler、ACP、子代理行为不变
> **前置基线**：workspace-write session 审批（`policy_tool_approval_handoff`）、v0.9.2 mutation grant 合同、v0.20.0 MCP stdio 进程会话
> **关联设计**：[个人版审批信任模式](../../superpowers/specs/2026-12-11-personal-approval-trust-modes-design.md)、[v0.9.2 governed expansion](../../architecture/v0.9/v0.9.2/2026-06-24-zen-agent-v0.9.2-governed-expansion-design.md)

---

## 1. 背景与当前事实

MCP 写工具的领域模型、grant 存储、单次审批绑定与审计在 v0.9.2 已经实现，但整条链路被三道闸门封死，生产环境没有任何路径能创建 grant。因此“放开写权限”不是删掉一行校验，而是设计一条可达、可审计、可撤销的授权链。

| 事实 | 证据 |
| --- | --- |
| 配置加载强制 `read_only = true`，否则整份配置报错 | [`mcp_config.rs`](../../../crates/zen-agent-adapters/src/mcp_config.rs) `load_one` |
| 非只读工具在 catalog 归一化时被置为 `InternalOnly + Disabled`，模型不可见 | [`mcp_catalog.rs`](../../../crates/zen-agent-adapters/src/mcp_catalog.rs) `normalize_tool` |
| 没有任何生产代码调用 `upsert_mcp_tool_grant`；CLI 无 grant 入口 | `crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs` 仅被测试与测试夹具调用 |
| admission gate 已有 `mcp_risk_class` / `mcp_grant_verified` 分支 | [`admission_gate.rs`](../../../crates/zen-agent-app/src/app/services/tool/admission_gate.rs) `resolve_mcp_mutation_grant` |
| 个人策略已有 `write_workspace + grant_verified → RequireApproval(WORKSPACE_WRITE)` 分支 | [`static_personal_policy.rs`](../../../crates/zen-agent-adapters/src/policy/static_personal_policy.rs) |
| 普通文件写入已落地会话级 grant 复用（首发可选 `Once`/`Session`） | [`policy_tool_approval_handoff.rs`](../../../crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs) `workspace_session_allowed` |
| stdio MCP 当前以 workspace 只读挂载 + `network=none` 在 Docker 中运行 | [`mcp_stdio_admission.rs`](../../../crates/zen-agent-app/src/app/mcp_stdio_admission.rs) `prepare` |
| 版本入口强制分离 | [`edition_profiles.rs`](../../../crates/zen-agent-core/src/edition_profiles.rs) |

结论：需要补齐的是 **配置声明 → check 物化 → 投影可见 → 逐次审批 → 沙箱执行 → 审计** 的完整链，而不是放开单个布尔值。

---

## 2. 目标与非目标

### 目标

1. 个人版本地交互会话可以配置**本地 stdio** MCP 写工具，且只有 `write_workspace` 一类。
2. 授权以配置声明为准：`[[mutation_grants]]` + `mutation_scope`，`zen mcp check` 是唯一物化时机。
3. 写工具按风险、scope、上限、过期逐项受限；越界在容器文件系统层面不可能发生。
4. 每次写调用经过既有 `PolicyToolApprovalHandoff`：`supervised` 下首次弹预览、可选 `Once`/`Session`；会话内复用；`trusted_workspace` 落地后同一接缝自动批准。
5. 每次执行产生 redaction-safe 审计；配置、trust、policy revision、grant 过期任一变化都使旧授权失效。
6. 不削弱只读 MCP、团队版、远程入口的现有安全不变量。

### 非目标

- `vcs_mutation`（commit/push/reset）与 `write_external`：本期不可授予。
- 远程 HTTP/SSE 写工具：继续只读。
- 子代理、`zen-team`、mobile、channel、scheduler、ACP、远程 HTTP 会话的写权限。
- 批量免审批、后台无人值守写、自动回滚、跨 workspace grant 共享。
- Windows 原生沙箱（无 Docker）下的写模式。

---

## 3. 版本与入口边界

| 场景 | 写工具行为 |
| --- | --- |
| `zen-personal`，`auth.mode = local_dev_single_user`，本地交互（owner = `local_single_user`，origin = `ExistingClient`） | 允许：grant + 审批 |
| `zen-team` / `team_enforced` | 配置可解析，但 `mcp check` 拒绝物化：`mcp.mutation.personal_edition_required`；写工具永不投影 |
| 远程 HTTP/SSE、mobile、channel、scheduler、ACP、子代理 | 不可见；只读工具行为不变 |
| 个人版但无 Docker（`mcp_stdio` 路由为 `docker_required`） | 写工具不可用：`mcp.stdio.docker_required`；只读 stdio 不变 |

判定在服务端完成，CLI/TUI 只展示结果。任何 `AutoApprove` 分支都必须同时满足「个人版 + 本地交互 + grant 通过校验」，团队与远程入口在来源判定处即被排除。

---

## 4. 分层模型

职责不重叠的两层：

- **静态授权层（config grant）**：回答「这个工具是否被允许写、写在哪、上限多少、何时过期」。由 `zen mcp check` 物化到 `mcp_tool_grants`，配置变更可撤销。
- **运行时审批层（approval）**：回答「这一次是否真的放行」。复用 `PolicyToolApprovalHandoff` 与既有审批权威存储；`Once` 一次性消费，`Session` 在 TTL 内复用。

审批不可替代 grant：没有有效 grant 时，审批不会把工具变成可写（与 v0.9.2 既有约定一致）。

---

## 5. 配置契约

### 5.1 server TOML 新增字段

```toml
server_id = "repo-tools"
transport = "stdio"
command = "bundle/server"
read_only = false                      # 显式声明允许写；缺省仍为 true
allowed_tool_names = ["write_file", "replace_in_file", "search"]

mutation_scope = "src"                 # 本 server 唯一可写子树；"." 表示整个 workspace

[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"         # 当前只接受这一个值
max_input_bytes = 65536
max_output_bytes = 65536
expires_at = "2027-01-31T00:00:00Z"    # 可选

[[mutation_grants]]
tool = "replace_in_file"
risk_class = "write_workspace"
```

字段语义：

| 字段 | 必填 | 说明 |
| --- | --- | --- |
| `read_only` | 否 | 缺省 `true`；写模式必须显式 `false` |
| `mutation_scope` | 写模式必填 | workspace 相对目录；`"."` 表示根；不允许绝对路径与 `..` |
| `mutation_grants[].tool` | 是 | 远端原始工具名，必须出现在 `allowed_tool_names` 中 |
| `mutation_grants[].risk_class` | 是 | 本期只接受 `write_workspace` |
| `mutation_grants[].max_input_bytes` | 否 | 默认 65536，上限 1 MiB |
| `mutation_grants[].max_output_bytes` | 否 | 默认 65536，不得超过 `max_response_bytes` |
| `mutation_grants[].expires_at` | 否 | RFC3339；已过期或超过 90 天拒绝 |

`mutation_scope` 放在 server 级而不是 grant 级：rw 挂载是进程级属性，同一 server 的多个工具共享一个容器，per-tool 路径 scope 无法在内核层分别强制。需要不同写范围时配置多个 server。

### 5.2 校验矩阵（fail-closed）

| 条件 | reason code |
| --- | --- |
| `read_only = false` 但无 `[[mutation_grants]]` | `mcp.config.mutation_grants_required` |
| `read_only = true`（或缺失）且有 grant | `mcp.config.read_only_conflict` |
| `read_only = false` 且 transport 为 http/sse | `mcp.config.mutation_requires_stdio` |
| `risk_class` 不是 `write_workspace` | `mcp.config.mutation_risk_not_grantable` |
| grant tool 不在 `allowed_tool_names` 内 | `mcp.config.mutation_tool_not_allowlisted` |
| `mutation_scope` 为绝对路径、含 `..`、或 canonicalize 后逃出 workspace | `mcp.config.mutation_scope_invalid` |
| 同一 server 内 grant tool 重复 | `mcp.config.mutation_grant_duplicate` |
| `operator_attest_read_only = true` 与 `read_only = false` 同时出现 | `mcp.config.attest_conflicts_mutation` |
| `expires_at` 已过期或超过 90 天 | `mcp.config.mutation_expiry_invalid` |
| 上限为 0 或超出允许范围（input > 1 MiB，output > `max_response_bytes`） | `mcp.config.mutation_limit_invalid` |

配置错误与现有行为一致：整份文件被拒并进入 `McpConfigLoadReport.errors`，不产生半套授权。

---

## 6. check 物化与失效链

`zen mcp check <server>` 的写模式步骤：

1. 解析并校验配置（§5.2）。
2. 连接 server、`tools/list`，确认每个 grant tool 存在于远端目录，否则 `mcp.mutation.grant_tool_missing`。
3. 写入 catalog 快照：仍保存全部 allowlisted 描述符（含非只读），沿用现有 sanitize 与字节上限。
4. 物化 grant：`upsert_mcp_tool_grant`，写入 risk、`workspace_scope`、上限、过期，并绑定 `config_digest` 与 `policy_revision`。
5. 对账删除：配置中已不存在的 tool 删除其 grant，否则落入 `mcp.tool.grant_stale`。
6. 以上在同一事务提交；任一步失败不替换旧快照、不产生半套 grant。

只读 server 不写 grant，行为与今天完全一致。

**失效链**：config digest、trust policy revision、grant 过期任一变化，都会使投影时的 grant 校验失败，工具立即不可见（`mcp.tool.grant_stale` / `mcp.tool.grant_expired`）。恢复只能重新 `mcp check` 并重新审批，不静默复用旧授权。

**远端 hint 冲突**：以 operator 声明为权威；`mcp inspect` 记录 `descriptor_hint_conflict` 与 `read_only_source`，不阻断执行。

---

## 7. 可见性投影

投影输入为 config、snapshot、trust、当前 grant 集合。判定顺序：

```text
trusted? ──否──> 不投影
   │是
effective_read_only = descriptor.read_only || (operator_attest_read_only && read_only)
   │
   ├─ 有效只读 ──> Read + ModelVisible（现有行为）
   └─ 非只读
        ├─ 有有效 grant ──> Write + ModelVisible
        │                    risk_class = WriteWorkspace
        │                    requires_approval_hint = true
        │                    concurrency_safe = false
        │                    max_result_bytes = grant.max_output_bytes
        └─ 无/无效 grant ──> InternalOnly + Disabled（现有行为）
```

grant 有效性逐项核对：存在、`risk = write_workspace`、`config_digest` 与当前一致、`policy_revision` 与当前一致、未过期、tool 仍在 `allowed_tool_names` 内、scope 与投影配置一致。

改动集中在两处：

- `normalize_mcp_catalog` 增加「已授权写工具名集合」入参，而不是把 `read_only` 强行置真。
- 两条执行路径的筛除逻辑（`project_snapshot_tools_for_config`、`ready_session_mcp_tools`）从 `config.read_only` 一刀切改为「有效只读 ∪ 已授权写」。

HTTP/SSE 投影只接受有效只读，写工具永不进入。多 server 同名冲突仍按现有逻辑隐藏。

诊断字段：`read_only_source` 增加 `operator_declared_mutation`；`mcp inspect` 逐 tool 输出 `grant_status`（`valid` / `expired` / `stale` / `missing`）与 `descriptor_hint_conflict`。

---

## 8. 审批与信任联动

### 8.1 判定链

```text
admission gate: resolve_mcp_mutation_grant（现有）
  → policy: mcp + write_workspace + grant_verified → RequireApproval(WORKSPACE_WRITE)
  → handoff: 查找会话内覆盖该 tool family 的 grant
        命中 → 校验 session / workspace / scope / policy revision / TTL → 放行
        未命中 → 生成预览，操作员选择 Once 或 Session
  → 执行 → 审计
```

### 8.2 需要修改的三处

1. `workspace_session_allowed`：从「工具名 ∈ `native.fs.write/edit/patch`」扩展为「native fs 写工具 ∪ 合格 MCP 写调用」。合格条件：本地个人会话（`ExistingClient`、无 actor、无 project）、grant 已校验、风险集合仅 `WorkspaceWrite`。
2. `workspace_write_session_grant`：`authorization_root` 从 workspace 根改为 grant 的 `mutation_scope` 根；`allowed_tool_family` 使用规范化工具名 `mcp.<server>.<tool>`；`mount_ceiling` 记录该 scope 的 rw 挂载；`network_ceiling = None`；`backend = Docker`。
3. 审批请求与预览：复用既有 `mcp_approval_binding_digest` / `mcp_preview_summary_json` / `mcp_input_digest` 字段，新增 server、risk、`mutation_scope`、grant digest 与可选 scope/TTL。预览不得包含原始 payload、凭据或可重放材料。

### 8.3 policy 层

个人策略已存在 `write_workspace + grant_verified → require_approval_with_sandbox(WORKSPACE_WRITE)` 分支，保留。需要修正的是风险下限：当 `mcp_risk_class = write_workspace` 且 grant 已校验时，下限为 `WriteWorkspace`，不得因为 `McpStdio` 后端被抬升为 `ExecuteProcess` / `ExternalMutation`（否则会额外要求执行配置摘要，写调用无法落地）。server 进程本身的连接审批仍按现有 `__connect` 流程独立进行。

团队 / toml 风险策略路径不解析 grant，写调用维持 deny。

### 8.4 与信任模式的接缝

`workspace_session_allowed` 的判定结果抽象为「`Prompt` / `AutoApprove`」二值：

- 当前（`supervised`）只有 `Prompt`：首发可选 `Once` 或 `Session`；`Once` 消费后下次调用重新弹窗，`Session` 在 `approval.session_grant_ttl_seconds` 内复用。
- `trusted_workspace` 落地后，对同一合格条件返回 `AutoApprove`，自动按 `Session` 解决并留下审批记录；MCP 侧零改动。若信任模式引入 `runtime_epoch`，`AutoApprove` 同时受 epoch 约束。

`AutoApprove` 必须同时满足个人版本地交互与 grant 合格，团队、远程、子代理、频道、调度、ACP 永远为 `Prompt` 或被排除。

### 8.5 拒绝语义

grant 缺失/过期/stale、scope 根不匹配、非本地个人会话、非 Docker 后端、输入超上限 → deny，reason code 独立且稳定。审批不会把无 grant 的工具变成可写。

---

## 9. 沙箱执行

### 9.1 路径选择

写模式 MCP **不进共享会话容器**：共享容器为 native 工具把整个 workspace rw 挂载，无法按 server 收窄 scope。`registered_tools_for_session` 对写 server 强制路由到 app 层专用 Docker 进程会话（现有 `mcp_stdio_admission` / `sandbox_process_bridge` 路径），即使当前会话已有会话容器；每个写 server 一个容器。只读 server 维持现状。

### 9.2 挂载计划

| 挂载 | 来源 | 模式 |
| --- | --- | --- |
| `/.zen-bundle` | 已校验 workload bundle | RO |
| `/workspace/<scope>` | `<workspace>/<scope>`（check 时 canonicalize） | RW |
| `/tmp` | tmpfs 64 MiB | RW, noexec/nosuid/nodev |

不挂载 `/workspace` 根，未授权子树在容器内不存在；`cwd = /workspace`；`network = none`；read-only rootfs；非 root uid；资源上限沿用现有 bundle 计划，并受 grant 输入/输出上限约束。

### 9.3 绑定语义

`/.zen-bundle` 与可执行文件仍做快照摘要绑定；rw 挂载按「路径 + scope + config digest」绑定，不做文件树摘要——否则每次写都会使摘要失效。与现有 `GrantScope.mount_ceiling` 的「配置绑定挂载」约定一致。

### 9.4 会话与并发

每 server 每会话一个常驻进程；写工具 `concurrency_safe = false`，同一 server 串行。会话结束、`__disconnect`、trust/config 变化、进程异常时关闭容器。进程会话 TTL 沿用现有 MCP 会话策略，不因写模式延长。

### 9.5 失败边界

rw 为 bind mount，写入即时落到宿主，没有 staging/回滚层。工具执行失败可能留下部分写入；审计提供 rollback hint（建议以 git 状态对比），不承诺自动回滚。个人版无 Docker 时写工具不可用。

---

## 10. 审计、诊断与运维面

- `zen mcp check`：输出每个 grant 的 `materialized` / `unchanged` / `deleted` / `rejected`；写模式额外显示 scope 与上限。
- `zen mcp inspect`：逐 server 输出 `read_only`、`mutation_scope`、grant 列表（tool / risk / 上限 / 过期 / `grant_status`）、`descriptor_hint_conflict`、`read_only_source`。
- 审计事件：沿用 `PolicyDecisionRecorded` 与审批请求/消费事件；新增 `mcp.mutation.grant_materialized`、`mcp.mutation.grant_revoked`；执行侧扩展现有 `mcp_mutation_outcome`，记录 tool、risk、scope、grant digest、approval id、execution id、结果类别、rollback hint。不得记录原始输入输出、凭据或可重放审批材料。
- 稳定 reason code：配置侧见 §5.2；运行时侧为 `mcp.mutation.grant_tool_missing`、`mcp.mutation.personal_edition_required`、`mcp.tool.grant_missing`、`mcp.tool.grant_expired`、`mcp.tool.grant_stale`、`mcp.tool.grant_invalid`、`mcp.tool.path_out_of_scope`、`mcp.tool.input_too_large`、`mcp.tool.approval_scopes_unavailable`。`mcp.stdio.docker_required` 沿用现有定义。

---

## 11. 失效、撤销与迁移

**失效链**：

| 变化 | 结果 |
| --- | --- |
| config digest 变化 | 快照 stale，全部 grant `grant_stale` |
| trust 撤销/降级、policy revision 变化 | 写工具不可见；session grant 复用失败 |
| grant 过期 | `mcp.tool.grant_expired`；需重新 check 与审批 |
| server 禁用 | 工具不可见 |
| 会话结束 | session grant 失效 |
| 服务重启 | 进程会话与内存态失效；持久 grant 按 revision 与过期重新校验；若信任模式引入 `runtime_epoch`，session grant 额外按 epoch 失效 |

**撤销**：恢复 `read_only = true` 或删除 `[[mutation_grants]]`，下次 `mcp check` 删除 grant 并重建快照。运行中的会话在配置 digest 变化后立即失去写权限。

**迁移**：

- 现有配置（`read_only = true` 或未写字段）零变化，无需迁移。
- 生产环境不存在 MCP grant；历史 `single_use` 记录按一次性审批处理，下次 check 覆盖。
- 降级到旧版本时新增字段会被 `deny_unknown_fields` 拒绝，这是有意为之：必须同时移除写配置，避免旧版本静默忽略授权声明。

---

## 12. 测试与验收矩阵

| 层 | 用例 |
| --- | --- |
| 配置 | 默认值、全部拒绝分支、scope 穿越（`..`、绝对路径、symlink 逃逸）、过期与上限边界 |
| check | 物化幂等、对账删除、grant tool 缺失、事务原子性、digest 失效后 stale |
| 投影 | 只读、已授权写、未授权写、过期、stale、trust 撤销、多 server 冲突 |
| 审批 | `supervised` 首次弹窗、`Once` 与 `Session` 差异、会话内复用、跨会话不复用、子代理/远程/团队拒绝、审批不可替代 grant |
| 沙箱 | 挂载集合等于 scope、容器内读不到授权外路径、写入即时可见、`network=none`、容器清理；Docker live 作为可选 gate |
| 审计 | 必填字段齐全、无原始 payload 泄漏（sentinel 扫描） |
| 回归 | 只读 MCP 全链路、HTTP/SSE、`zen-team` 拒绝物化、mobile/channel 无新增可见性 |
| E2E | mock stdio 写工具 fixture 走完 check → 投影 → 审批 → 写入 → 审计，不依赖真实第三方服务 |

验收门槛：

1. 无 grant、grant 过期、grant stale、输入超限、scope 越界、非个人会话六类请求稳定失败且 reason code 正确。
2. 有 grant 时 `supervised` 首次弹预览；`Session` 在 TTL 内复用、跨会话不复用；`Once` 消费后不可重放。
3. 容器内无法读取或写入 `mutation_scope` 之外的 workspace 路径。
4. 审计无敏感 payload；配置/信任变化后写权限立即失效。
5. 只读 MCP、团队版、远程入口回归全绿。

---

## 13. 已知限制

1. 一期只支持 `write_workspace`；`vcs_mutation` 与 `write_external` 不可授予。
2. 写模式要求 Docker；个人版原生沙箱不提供写 MCP。
3. `mutation_scope` 是 server 级；同 server 多工具共享同一可写子树。
4. 不提供自动回滚；失败可能留下部分写入。
5. 写工具不并发执行，同一 server 串行。
6. 远端 `readOnlyHint` 与 operator 声明冲突时不阻断，只在诊断中标记。

### 13.1 后端实现与设计文档的差距（本期不顺带修复）

以下三点是个人版后端沙箱的既有差距，与本设计不冲突，但决定了「个人版无 Docker 时是否安全」，必须作为已知事实记录，不能以本设计作为「原生后端已隔离」的证据：

1. **原生后端的控制集合是自证的。** `native_local_supported_controls` 声称包含 `FilesystemPolicy`、`NetworkIsolation`、`MemoryLimit`、`PidsLimit` 等，但 `native_local_enforced_controls` 只列 `EnvironmentAllowlist`、`ProcessTreeContainment`、`ScratchLimit`、`WallClockLimit`、`InputLimit`、`OutputLimit`、`ResourceIdentity`，Linux 额外只有 `CpuLimit` 与 `NoNewPrivileges`。各 plan 的 `required_controls` 直接取自 `attestation.supported_controls()`，`verify_plan` 只做「supported ⊇ required」的超集比较，等于自己证明自己；真正起约束作用的是 `prepare` 的 origin/mode 白名单与 attestation findings 披露。证据：[`native_local.rs`](../../../crates/zen-agent-adapters/src/sandbox/native_local.rs) `native_local_enforced_controls`、`native_local_supported_controls`、`prepare`；[`sandbox_runtime.rs`](../../../crates/zen-agent-domain/src/sandbox_runtime.rs) `verify_plan`；以及 `opaque_shell_admission`、`mcp_stdio_admission`、`constrained_process_descriptor` 中 `required_controls: attestation.supported_controls().clone()` 的写法。
2. **Linux 原生没有 Landlock / seccomp / namespace 实现。** 配置校验强制 `landlock_required`、`network_namespace`、`resource_limits` 为 true（[`local_profile.rs`](../../../crates/zen-agent-core/src/local_profile.rs) `validate_sandbox_profile`），但仓库内搜不到 Landlock、seccomp、`unshare`、`prctl(PR_SET_NO_NEW_PRIVS)` 的实现，适配器实际只有 rlimit（`RLIMIT_CPU`、`RLIMIT_FSIZE`）、环境白名单与进程组终止。设计文档 §4.3 描述的「user/mount/pid/network namespace + Landlock ABI 3 + seccomp + cgroup v2」与当前代码不一致（[v0.20.0 sandbox design](../../superpowers/specs/2026-09-10-v0.20.0-backend-sandbox-and-human-approval-design.md)）。
3. **Windows 的 restricted token 只有配置位，没有实现。** 配置校验要求 `restricted_token = true`，但 attestation finding 直接写 `job_object_kill_on_close_no_restricted_token`；实际边界是 Job Object（kill-on-close、内存/进程数限制）+ 空环境 + 受控 cwd + 交互审批，不是文件系统沙箱。

**对本设计的影响**：个人版原生后端的真实语义是「受监督的本机执行」，隔离强度由 Docker 提供。因此本设计不在原生路径上放开写 MCP；写模式只依赖 Docker 专用容器与 scope 子树挂载。上述差距需要独立立项修复，修复前不得在任何文档中把原生后端表述为已提供文件系统或网络隔离。

---

## 14. 实施触点（供后续计划拆分）

| 层 | 主要文件 | 职责 |
| --- | --- | --- |
| 配置 | `crates/zen-agent-adapters/src/mcp_config.rs`、`crates/zen-agent-app/src/mcp/operator.rs` | 新字段解析、校验矩阵、配置摘要 |
| 域 | `crates/zen-agent-domain/src/tool_registry.rs` | grant 语义调整（`approval_mode` 不再强制 `single_use`）、scope 辅助方法 |
| 存储 | `crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs`、`schema.rs` | 对账删除、按 server 列出 grant |
| 投影 | `crates/zen-agent-adapters/src/mcp_catalog.rs`、`crates/zen-agent-app/src/mcp/catalog_projection.rs`、`app/services/tool/catalog_resolver.rs`、`app/services/tool/container_dispatcher/session_mcp.rs` | 已授权写工具可见性 |
| 审批 | `crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs`、`app/core_types.rs`、`app/services/tool/admission_gate.rs` | 会话 grant 扩展、预览字段、风险下限 |
| 沙箱 | `crates/zen-agent-app/src/app/mcp_stdio_admission.rs`、`app/sandbox_process_bridge.rs`、`crates/zen-agent-adapters/src/sandbox/docker/*` | scope 子树 rw 挂载、专用进程会话 |
| 策略 | `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`、`toml_risk_policy.rs` | 个人允许、团队拒绝 |
| 运维面 | `bins/zen-agent-cli`、`crates/zen-agent-client`、`crates/zen-agent-proto/proto/zen_agent/control_plane.proto`、`crates/zen-agent-tui-app` | check/inspect 输出、审批卡片 |
| 文档 | `docs/operations/` | operator guide、known limitations、rollback boundary |

---

**状态说明**：本文是设计稿，不替代 implementation plan、proto/config schema 或 live 验证。实现前需按 `writing-plans` 拆分里程碑，并保留只读路径回归与团队版边界测试。
