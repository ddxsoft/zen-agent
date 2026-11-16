# M1 团队模式开放检查

适用范围：单一受控数据根的 M1 开发/维护部署。M1 没有多用户真实存量；本流程只复核归属并决定能否启动，不迁移、认领或修复数据。数据负责人停服后执行检查，记录数据根及输出，再启动同一数据根。不要将运行中的人工 SQL 修改当作受支持操作。

## 开放条件

- 活动 Session 的 owner/workspace 非空；本地单用户哨兵不算团队 owner。
- owner 存在于 team_users 且 enabled；Workspace 存在、未归档，owner/project 与 Session 一致。
- 已有 Session 的 owner 有且只有一个可用默认 Workspace；同一 owner 不能存在重复默认项。无 Session 的新登记用户仍在首次使用时创建默认 Workspace。
- T4.3 已使缺少可信身份的旧 Pending/Approved 审批失效；Consumed 历史可保留。本检查不会将活动审批改为 STALE。
- fenced 数据根布局、数据库完整性和审批 epoch 满足现有 M0 合同。
- 检查范围说明：本检查只打开运行时库，覆盖 sessions/team_users/team_workspaces 与旧审批表。独立 access 库中的 artifacts/outputs/document_exports 以及 memories/history 的归属**不在**检查内；这些旧行在团队模式下不可见（统一 `not_found` 或按 owner 过滤），不会让开放判定失败。2026-11-16 已移除 M4-T3 的存量认领流程；团队上线采用干净初始化的库，详见 [M4 部署说明](m4-deployment-runbook.md)。不能把本检查通过当成全库归属完整的证明。

任一检查不满足，返回非零并保留原库；业务服务不得开放。报告包含 UTC 检查时间、实际 SQLite 路径、表/行 ID/原因。schema/路径/读取错误也拒绝开放。报告属于主机维护证据，不放入公共健康响应。

## 执行

在仓库根 PowerShell 中，将下面变量替换为 service profile 中相同的 database_url；fenced 布局传配置数据根，不能绕过该目录检查而改传内部 SQLite 文件。路径中若有空格，保留变量与参数引号。

```powershell
$teamDatabaseUrl = 'sqlite://E:/zen-data/state.db'
cargo run -p zen-agent-service --no-default-features -- check-team-open-gate --database-url "$teamDatabaseUrl"
# 仅在 exit code=0 且 data_ready=true 时，启动使用同一 database_url 的团队 profile。
cargo run -p zen-agent-service --no-default-features -- serve --profile-dir 'E:/zen-data/.zen'
```

检查命令不加载登录凭据、不启动监听、不创建不存在的库、不执行迁移或本地 owner 回填。尚不存在的空数据根无需预建假库：首次团队启动先初始化，再执行同一检查；已有库在任何自动 schema 安装前先检查，避免启动过程掩盖旧活动授权问题。

`team_enforced` 启动失败时完整错误含 `team.migration_required` 和具体问题行（读取错误保留原始错误）。不能切换成 local_dev_single_user 为团队数据补 owner，也不能将数据统一归给管理员。身份登记/启用仅用于已确认成员；T5 不提供旧无主数据修复命令，旧活动授权继续遵循 M0 审批 epoch 升级规则。

本检查不覆盖 access 库（artifacts/outputs/document_exports）和 memories/history 的归属，也不扫描它们的 NULL 行；这些资源在团队模式下对所有人不可见，不是"已迁移"。当前上线流程采用干净团队库；旧数据保留需求需另行确定处置方案，不再提供 M4-T3 的认领或双库迁移命令。

团队服务启动成功后，`/health/ready` 的 `data_ready=true` 表示本次启动归属检查已通过，并非持续全库扫描；每个受保护请求仍核验当前用户和资源授权。健康端点不暴露问题行和主机路径。停止服务后重新检查可获得新的逐行证据。

开放的 gRPC 仅含已收口的 Session/Task 资源、Admin 模型/通道管理，以及携带可信 actor 的 SubmitPrompt/RespondApproval；提交先检查 Session，审批先检查所属 Task，Once 消费继续使用 T4.3 原事务授权。其余未收口 RPC 继续拒绝；旧 mobile OIDC 不能进入团队模式。

## 反向代理与限流

团队服务强制绑定 loopback，公网只经反向代理暴露。以下公开路径必须在代理层限流并在部署记录中写明阈值：`/auth/device/start`（创建登录请求）、`/auth/device/poll`（轮询）、`/auth/device`（确认页与提交）、`/auth/feishu/callback`（OAuth 回调）、飞书 Webhook 转发。认证入口的设备码只靠 10 位十六进制熵抗枚举，服务内不另设尝试次数限制；TLS 也由代理终止，见 `team service requires loopback and a protected transport proxy` 的启动检查。

## 证据记录

每次真实部署在维护记录中保存：检查的 UTC 时间、配置 database_url 与数据根、输出 report.database_path、issues 与 data_ready、命令退出码、运行版本/提交，以及是否已启动同一数据根。发现问题时记录“拒绝开放”和问题行，不能把后续手工处理前的报告复用为新的开放证据。

## 本次离线证据（2026-11-13，Asia/Shanghai）

- 数据根：测试通过 tempfile 在 `E:/taiyi-soft/zen-agent/.dsh-tmp` 下分配；fixture 结束自动清理，不是生产数据根。完整日志保存在该目录，不纳入 Git。
- 命令：`cargo test -p zen-agent-adapters --test team_open_gate -q -j1`，集中真实 SQLite fixture 检查完整库、无主/未知/停用 owner、重复默认 Workspace、缺列旧 schema、旧活动审批、重复结论与无写入。
- 服务命令：`cargo test -p zen-agent-service --no-default-features --test team_auth grpc_server_authenticates_all_descriptor_entries -q -j1`，复用真实监听 fixture 检查开放后 readiness、入口认证、跨 owner 拒绝，以及停用 Session owner 后重新装配拒绝并报告行 ID。
- 实际通过数和编译范围以 [实施证据](m1-implementation-evidence.md) 的 T5 记录为准。没有执行真实部署开放；飞书真机、HTTPS/系统 keyring 联调未验，不以 fixture 替代。
- 本次证据只覆盖运行时库，未包含 artifacts/outputs/document_exports 与 memories/history 的归属；不能将本次证据当成全库归属或完整恢复证据；原 M4-T3 存量扫描/认领能力已移除。

## M4 试点前待办

按 [M4 部署说明](m4-deployment-runbook.md) 使用干净初始化的团队库，完成备份、散列/引用/配额对账及独立根恢复演练。原存量扫描、认领提议/用户确认和双库迁移能力已于 2026-11-16 移除，不再作为本版本待办。旧版半完成迁移副本不在当前上线流程的支持范围内，不能仅因本检查通过就开放。
