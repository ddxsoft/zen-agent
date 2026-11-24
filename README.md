# zen-agent

zen-agent 是一个用 Rust 构建的自托管 Agent 运行时，面向个人本地使用和 10–20 人团队的单机部署。它以会话和任务为主线，负责上下文与记忆、工具调用与审批、定时与后台作业，以及任务恢复和运行审计。个人模式和团队模式共享运行时，分别执行各自的身份和资源授权规则。

## 开发定位

| 场景 | 优先保证的体验与边界 |
| --- | --- |
| 个人本地 | 通过 `zen` 的 CLI 和交互终端完成日常任务。长会话能继续使用关键上下文与经授权的记忆。工具按风险执行审批和隔离策略，服务重启后依据持久化状态判断任务能否续接。个人移动端沿用独立的身份与资源所有权校验。 |
| 团队单机 | 面向 10–20 人，在单节点上提供带权限、配额、审计和沙箱隔离的协作能力。部署目标为 Linux + Docker + SQLite WAL，经 TLS 反代对外访问。真实部署资格以现场验收记录为准。 [团队部署说明](packaging/team/README.md) |
| 接入 | `zen-agent-service` 提供 gRPC 控制面，`zen` 和 ACP 接入作为客户端。移动端与团队 Web 各用自己的 HTTP 身份边界，渠道由可选的 `zen-agent-channeld` 接入。 [入口与身份边界](docs/plans/v0.24.0/evidence/m0/10-http-platform.md) |

v0.24 的开发顺序是先修复已承诺能力，再收敛架构。优先验证长会话、授权记忆、真实请求入口、高风险工具审批和后台作业恢复。结构调整按实际调用链和消费者推进，压缩纯转发和重复装配。构建与性能收益用同环境测量确认。 [v0.24 架构设计](docs/architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md)

`zen-agent-app` 负责运行时构建、适配器装配和应用入口。会话与任务查询、调度、上下文规划分别落在 [`zen-agent-runtime-query`](crates/zen-agent-runtime-query)、[`zen-agent-scheduler`](crates/zen-agent-scheduler) 和 [`zen-agent-context`](crates/zen-agent-context)。改变调用链时，以真实入口行为、授权范围、持久化语义和故障恢复为验收依据。隔离后端不可用时拒绝执行，效果未知的作业进入恢复或人工核对。 [应用 crate 拆分设计](docs/superpowers/specs/2026-11-23-app-crate-boundaries-design.md)

## 当前状态（v0.25.0 启动）

- Cargo 工作区版本已同步至 `0.25.0-alpha.1`，当前主线聚焦 **10–20 人小团队 Linux 纯内网单机节点**（含无飞书一次性设备配对码登录、Web `HttpOnly` 会话及面向未来小团队手机 App 的统一 HTTP 入口）。 [v0.25.0 配对登录设计](docs/plans/2026-11-24-team-pairing-auth-design.md) · [v0.25.0 实现计划](docs/plans/2026-11-24-team-pairing-auth.md)
- 上一阶段 `v0.24.0` 架构收敛已完成 **20/21** 项（M0、M2、M3 出口通过，M1 按 M1-T4.4 延期条件收尾），历史台账见 [v0.24 开发台账](docs/plans/v0.24.0/README.md)。
- 当前数据和配套客户端以 `5c72a0ec` 为起点。回退演练以保全恢复点后的写入和撤销状态为要求，效果未知的操作保持阻塞。 [恢复与回退证据](docs/plans/v0.24.0/evidence/m0/12-new-project-recovery.md)

启动服务、配置客户端和使用终端入口，请参阅 [操作指南](docs/operations/README.md)。
