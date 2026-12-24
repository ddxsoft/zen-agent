# zen-agent

`zen-agent` 是一个用 Rust 构建的自托管 Agent 运行时，采用 **单主干（`master`）Monorepo + 共享内核 + 双组装入口 / 双发行版** 架构，同时服务 **服务器小团队版（`zen-team`）** 与 **个人单机版（`zen-personal`）**。

两版共享核心 Agent 运行时（会话与任务主线、上下文与 Frontier 压缩、记忆召回、审批五维语义、后台调度恢复与 LLM/MCP 适配），但在组装入口、身份授权、配置目录与打包发行上执行严格的 fail-closed 隔离。

## 双发行版定位

| 发行版 | 组装入口与产物 | 目标环境 | 优先保证的体验与边界 |
| --- | --- | --- | --- |
| **`zen-team`**（服务器小团队版） | `zen-team` + `zen-agent-sandbox-init` + `zen-agent-session-worker` + `zen-agent-document-worker` | Linux 服务器（内网或单台云 VM，5–30 人） | 强制 `auth.mode = team_enforced`（fail-closed 拒绝单用户模式）。提供无飞书一次性配对码登录、Team Web `HttpOnly` 会话、Docker Session 容器隔离、无头加密凭据后端、RBAC 审批与审计、SQLite WAL + TLS 反代部署。[团队部署说明](packaging/team/README.md) |
| **`zen-personal`**（个人单机版） | `zen-personal`（本地守护进程）+ `zen`（交互 CLI/TUI）+ `zen-agent-acp`（IDE 桥接） | Windows / macOS / Linux 个人本机 | 强制 `auth.mode = local_dev_single_user`（fail-closed 拒绝团队模式）。通过轻量零后端依赖的 `zen` 客户端与本地 `.zen-agent/` 配置完成日常任务、长会话记忆、工具风险审批与故障恢复。 |

> 过渡期仍保留 `zen-agent-service` 作为共享宿主装配库与兼容二进制，直到部署模板与容器镜像在 Phase E2 全面切换至 `zen-team`。

个人版目前沿用监督审批。工作区写入和结构化进程的自动信任均待验收，现有人工审批、审计与恢复流程见 [个人版审批操作指南](docs/operations/2026-12-12-personal-approval-trust-guide.md)。

## 快速构建

```bash
# 构建服务器小团队版发行产物（zen-team + 容器 helper）
bash packaging/editions/build-zen-team.sh --profile release

# 构建个人单机版发行产物（zen-personal + zen + zen-agent-acp）
bash packaging/editions/build-zen-personal.sh --profile release
```

详见 [双发行版构建指南](packaging/editions/README.md) 与 [操作指南](docs/operations/README.md)。

## 架构分层

- **Shared Core（共享内核）**：`zen-agent-domain`（零内部依赖）、`zen-agent-ports`、`zen-agent-core`、`zen-agent-context`、`zen-agent-runtime-query`、`zen-agent-scheduler`、`zen-agent-llm-bridge`、`zen-agent-sandbox-protocol`、`zen-agent-proto`、`zen-agent-adapters`、`zen-agent-app`。
- **`zen-team` 组装边界**：`bins/zen-team` 经 `cargo metadata` 依赖红线测试确保零桌面/CLI/TUI 生产依赖。
- **`zen-personal` 组装边界**：`bins/zen-personal` 负责单用户本地运行时，`zen`（`zen-agent-cli`）与 `zen-agent-acp` 仅依赖轻量 `zen-agent-client`/`zen-agent-proto`。

## 当前状态（v0.32.0）

- 个人版支持通过 Docker 运行 stdio MCP 写工具。使用 `zen mcp check <server_id>` 核对配置并生成授权。CLI 和 TUI 支持单次或会话审批，Workbench 仅支持单次写入审批。[配置与审批说明](docs/superpowers/specs/2026-12-23-v0.32.0-mcp-stdio-write-governance-design.md)

- **技能架构发布候选**：33 个旧技能 gRPC 路由已退役，技能请求统一由 `SkillControl` 提供。CLI、TUI、Personal 和 Team HTTP、ACP 已接入相应技能能力。候选范围与待完成的正式版门禁见 [v0.26.0-rc.1 收尾记录](docs/architecture/v0.26/v0.26.0/2026-11-30-zen-agent-v0.26.0-rc.1-release-closure.md)。
- **公共基线已落地**：`v0.25.0-m0-baseline`（`112a6229`）已完成无飞书 Team HTTP/Web 闭环、`profile_facts` 跨用户隔离、无头 Linux 加密凭据后端、`RUST_LOG`/JSON 日志、Dockerfile 与 CI 补盲。 [M0 验收报告](docs/plans/v0.25.0/evidence/m0/m0-acceptance-report.md)
- **双发行版架构与路线**：[Monorepo 共享内核与双发行版设计方案](docs/architecture/v0.25/v0.25.0/2026-11-24-zen-agent-monorepo-dual-edition-design.md) · [分阶段实施计划](docs/plans/v0.25.0/2026-11-24-monorepo-dual-edition-implementation-plan.md)
- **历史台账**：[v0.24 开发台账](docs/plans/v0.24.0/README.md) · [v0.24 架构收敛设计](docs/architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md)
