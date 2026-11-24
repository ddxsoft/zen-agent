# `zen-agent` 双发行版构建指南（`zen-team` / `zen-personal`）

`zen-agent` 采用 **单主干（`master`）Monorepo + 共享内核 + 双组装入口 / 双发行版** 架构，两个发行版共享核心运行时（`domain`/`ports`/`core`/`context`/`runtime-query`/`scheduler`/`llm-bridge`/`adapters`/`app`），但拥有严格 fail-closed 隔离的组装入口、子命令面与打包产物。

详见：[Monorepo 共享内核与双发行版设计方案](../../docs/architecture/v0.25/v0.25.0/2026-11-24-zen-agent-monorepo-dual-edition-design.md)

## 1. 服务器小团队版（`zen-team`）

- **定位**：Linux 服务器（内网或单台云 VM）上的 5–30 人自托管 Agent 运行时
- **模式守卫**：启动 `zen-team serve` 时强制 `auth.mode = "team_enforced"`，拒绝 `local_dev_single_user`
- **发行二进制**：
  - `zen-team`（主服务 + `team-admin` / `check-team-deployment` / `check-team-open-gate` / `repository-credential` / `healthcheck`）
  - `zen-agent-sandbox-init`（Session 容器内 PID 1 init）
  - `zen-agent-session-worker`（Session 容器内命令执行 worker）
  - `zen-agent-document-worker`（容器内文档/PDF 渲染 worker）
- **构建命令**：
  ```bash
  bash packaging/editions/build-zen-team.sh --profile release
  # 如需关闭本地 ONNX embeddings（减小二进制与依赖）：
  bash packaging/editions/build-zen-team.sh --profile release --no-local-embeddings
  ```

## 2. 个人单机版（`zen-personal`）

- **定位**：Windows / macOS / Linux 个人本机 Agent 运行时与终端/IDE 工具集
- **模式守卫**：启动 `zen-personal serve` 时强制 `auth.mode = "local_dev_single_user"`，拒绝 `team_enforced` 与 `[feishu]` 配置
- **发行二进制**：
  - `zen-personal`（单用户本地守护进程 + `init-profile` / `approve-readonly-http-mcp` / `confirm-remote-stop` / `healthcheck`）
  - `zen`（`zen-agent-cli`，轻量交互式 CLI + 内嵌 TUI）
  - `zen-agent-acp`（本地 IDE ACP 桥接）
- **构建命令**：
  ```bash
  bash packaging/editions/build-zen-personal.sh --profile release
  # 如需关闭本地 ONNX embeddings：
  bash packaging/editions/build-zen-personal.sh --profile release --no-local-embeddings
  ```
