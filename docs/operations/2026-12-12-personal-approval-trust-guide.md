# 个人版审批操作指南

个人版当前采用监督审批。已有人工签发的工作区 Session 授权可按服务配置在原会话和同一工作区内复用。本轮验收结果为方案 C，工作区自动信任和结构化进程自动信任在所有平台保持关闭。具体证据见 [v0.28.0 验收记录](../plans/v0.28.0/validation.md)。

## 三种审批状态

| 状态 | 用途 | 当前可用性 |
| --- | --- | --- |
| `supervised` | 每个需要审批的操作由操作员批准或拒绝。已有的人工 Session 授权在有效作用域内复用。 | 现有默认行为。 |
| `trusted_workspace` | 计划对满足工作区边界和工具契约的文件写入、编辑和补丁自动审批并审计。 | 关闭。等待真实服务与 CLI/TUI 的来源、审批审计和恢复验收。 |
| `trusted_session` | 计划由受保护的本地操作员确认签发仅限当前会话和工作区的短时信任。只有通过生产沙箱契约验收的结构化操作可逐次获得 Once 审批。 | 关闭。Windows 缺少受保护确认和真实进程契约证据。macOS 和 Linux 尚无平台验收记录。当前无获准的生产工具。 |

`acknowledge_risk` 是未来启用自动信任时的显式风险确认。设计中的会话信任 TTL 默认 3600 秒，范围为 60 至 28800 秒，实际允许值还受服务策略限制。现有人工 Session 授权使用服务配置中的有效期、作用域和审批超时。个人版生成的配置已包含 `approval.preset = supervised`。`trusted_workspace` 值以及 `acknowledge_risk`、`session_shell_trust` 配置项尚未接入当前版本。

## 人工审批和诊断

- 在 TUI 的待审项核对工具、参数和工作区。默认选择 Once。仅在请求提供 Session 作用域且确有持续编辑需求时选择 Session。CLI 可用 `zen ops approval approve <approval-request-id> --scope session` 处理提供该作用域的请求。
- 通用 Shell、插件及其他请求继续按现有审批策略处理。通用 Shell 在允许执行的通道上使用人工 Once。执行资格或隔离条件不足时，服务可能拒绝执行。
- 用 `zen session inspect <session-id> --json` 从原会话查看任务和审批状态，保存会话 ID 与审批请求 ID，按 ID 与服务日志及审批审计记录对照。当前个人版的 `inspect` 未投影自动信任来源和执行领取状态。`zen ops approval inspect` 查询要求团队身份。
- 批准并续跑后核对任务终态和工作区产物。审批状态本身只表示审批决定。审批审计无法写入时，受审批约束的执行会中止。修复存储故障后在原会话查看待审状态，使用原请求继续处理。

## 回退与恢复

- 当前部署沿用 `approval.preset = supervised`。保留完整配置中的 `allowed_scopes`、审批超时、授权 TTL 和现有执行审计设置。设置 `approval.enabled = false` 会跳过沙箱运行时初始化。工作区文件写入仍可在人工批准后执行。
- 服务重启时保留 SQLite 数据库和配置目录。重连后使用原会话 ID 查询状态，再按已有的续跑流程处理。保留审批和撤销历史。
- 将来若自动信任功能通过验收，关闭进程信任需通过受保护入口撤销，或配置 `session_shell_trust = forbidden` 后重启。恢复完全监督模式时同时设置 `preset = supervised`。启用这些设置前核对部署版本的配置支持。
- 数据模型升级前做离线 SQLite 备份。需要回退二进制时，用升级前备份和独立数据目录恢复，验证兼容后再切换。
