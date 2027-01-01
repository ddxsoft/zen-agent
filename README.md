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

## 当前状态（v0.36.0）

[下载 v0.36.0 源码](https://github.com/ddxsoft/zen-agent/releases/tag/v0.36.0) · [发布记录](docs/operations/2027-01-01-zen-agent-v0.36.0-release-closure.md) · [三阶段验收](docs/architecture/2027-01-01-zen-agent-context-roadmap.md#五按版验收清单)

- **长会话与恢复**　压缩时保留用户更正、有效约束和未解决的事项。会话投影与检查点在同一事务中保存，重启或发生并发冲突后，从可验证的进度恢复。[长任务验收](docs/operations/v0.36.0-context-acceptance.md)
- **审批续跑与请求预算**　恢复时重新核对所有者、知识来源和工具权限。首轮请求、工具循环、换路由和重试共用预算规则，发送前再检查实际请求大小。[审批与召回](docs/operations/v0.34.1-context-acceptance.md) · [预算与工具快照](docs/operations/v0.35.0-context-acceptance.md)
- **个人版只读观测**　支持通过 `GET /api/workbench/v1/sessions/{id}/context` 查看最近一次请求的脱敏统计。客户端应先检查 `features.session_context_read`。Team 不提供此接口。[OpenAPI 3.1 契约](docs/contracts/workbench-v1.openapi.json)覆盖 55 条路径、63 个操作。

## 此前版本

- **远端 HTTP/SSE MCP 写治理与受控 Workbench 操作（v0.34.0）**：个人版支持 TLS 默认、Origin 绑定的远端 `http`/`sse` MCP 写工具（`write_external`、`vcs_mutation`、`EXTERNAL_MUTATION` 沙箱、严格 `Once`-only `RemoteEgress` 审批与脱敏审计）；Local Web Workbench 新增受控 MCP 检查与单工具/全量撤销路由（对称 RAII 并发保护），当时的 OpenAPI 3.1 契约覆盖 45 条路径、47 个操作。[设计规格](docs/superpowers/specs/2026-12-27-v0.34.0-remote-mcp-write-governance-and-workbench-controls-design.md) · [OpenAPI 3.1 契约](docs/contracts/workbench-v1.openapi.json)
- **Local Web Workbench 同源托管与 CLI 启动（v0.33.0）**：支持 fail-closed `static_dir` 同源静态资源托管、CSP 防护、`workbench.json` 发现与 `zen workbench open` 零 query fragment 握手。[设计规格](docs/superpowers/specs/2026-12-27-v0.33.0-local-workbench-frontend-design.md)
- **Docker 隔离 stdio MCP 写治理（v0.32.0）**：个人版支持通过 Docker 运行 stdio MCP 写工具。使用 `zen mcp check <server_id>` 核对配置并生成授权。CLI 和 TUI 支持单次或会话审批，Workbench 仅支持单次写入审批。[配置与审批说明](docs/superpowers/specs/2026-12-23-v0.32.0-mcp-stdio-write-governance-design.md)
- **子智能体终态汇总等待与路由绑定加固（M2）**：`native.agent.wait` 支持 `mode: "all_terminal"` 一次等待所选直属子任务进入终态，并加固审批模型路由绑定与原子模型切换。[最小升级方案](docs/architecture/2026-12-30-subagent-minimal-upgrade-design.md) · [M2 验收记录](docs/operations/2026-12-30-subagent-m2-acceptance.md)
- **版本收尾记录**：[v0.34.0 发布收尾记录](docs/operations/2026-12-30-zen-agent-v0.34.0-release-closure.md)
- **历史基线与路线**：[v0.26.0-rc.1 收尾记录](docs/architecture/v0.26/v0.26.0/2026-11-30-zen-agent-v0.26.0-rc.1-release-closure.md) · [Monorepo 双发行版设计](docs/architecture/v0.25/v0.25.0/2026-11-24-zen-agent-monorepo-dual-edition-design.md) · [v0.24 开发台账](docs/plans/v0.24.0/README.md)
