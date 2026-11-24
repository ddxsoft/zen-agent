# `zen-agent` Monorepo 共享内核与双发行版（`zen-team` / `zen-personal`）架构设计方案

**日期及修订日期**：2026-11-24  
**基线版本**：`v0.25.0-alpha.1`（`master` commit `112a6229`，tag `v0.25.0-m0-baseline`）  
**架构模式**：单主干代码库（`master` Monorepo）+ 共享内核（Shared Core）+ 双组装入口 / 双发行版（`zen-team` 与 `zen-personal`）  
**状态**：设计定稿待评审（`implementation_complete=false`，`release_ready=false`）  
**配套文档**：[分阶段实施任务计划](../../../plans/v0.25.0/2026-11-24-monorepo-dual-edition-implementation-plan.md) · [M0 实测验收报告](../../../plans/v0.25.0/evidence/m0/m0-acceptance-report.md) · [历史：v0.25.0 纯团队设计方案（M1 部分已被本文取代）](2026-11-24-zen-agent-v0.25.0-linux-team-runtime-design.md) · [v0.25.0 开发里程碑台账](2026-11-24-zen-agent-v0.25.0-development-milestones.md)

---

## 1. 背景、战略修订与核心原则

### 1.1 为什么采用「单主干共享内核 + 双发行版」

在 `2026-11-24` 早前的审评中，曾考虑通过彻底删除个人端 9 个 crate（旧 `LD05`/`LD06`）将仓库收敛为纯 Linux 团队服务器。但在进一步评估产品路线后，确定 **`zen-agent` 需要同时面向两类独立产品形态演进**：

1. **`zen-team`（服务器小团队版）**：部署在 Linux 服务器（内网或单台云 VM）上的 5–30 人自托管 Agent 运行时，以 Team Web（及未来团队移动端）为主入口，强调多租户隔离、容器沙箱、审批与审计、高并发 WAL 与无头 Linux 运维闭环。
2. **`zen-personal`（个人单机版）**：部署在个人电脑（Windows / macOS / Linux）上的单人本地 Agent 运行时，以 `zen`（CLI + TUI）和 `zen-agent-acp`（IDE 桥接）为主入口，强调低门槛单机启动、本地工作区交互、长会话记忆与跨平台原生体验。

若拆成两个长期分叉的 Git 分支，核心 Agent 能力（Turn Loop、上下文压缩 Frontier、混合记忆召回、审批五维语义、调度恢复、LLM Bridge、MCP 协议）在几周内就会产生严重的合入冲突与 `cherry-pick` 债务。因此确立 **方案 B**：

- **单一 `master` 主干**：所有共享内核改进一次开发、两版同步受益。
- **双组装入口（Dual Assembly Entrypoints）**：在 `bins/` 下新增 **`bins/zen-team`** 与 **`bins/zen-personal`** 两个 fail-closed 产品组装二进制，明确隔离命令面、配置模型、启动模式与依赖树。
- **双发行版（Dual Distributions）**：两条独立构建/打包/CI 门禁，分别产出 Linux 服务器版 `zen-team` 与个人单机版 `zen-personal`。

### 1.2 与既有 v0.25.0 决策（`LD01`–`LD10`）的承接与取代关系

| 既有决策 | 原阶段 | 在双发行版架构下的最终状态 |
|---|---|---|
| `LD01`–`LD04`（无飞书 Team HTTP/Web 修复、`profile_facts` 租户隔离、无头加密凭据、`RUST_LOG`/JSON 日志与 CI 补盲） | M0 | **已合入公共基线**（`112a6229`，tag `v0.25.0-m0-baseline`），`zen-team` 与 `zen-personal` 共同继承。 |
| `LD05`–`LD06`（原计划删除 6 个个人包、清除全部 Windows 与 `LocalDevSingleUser`） | 旧 M1 | **由本文 `DE01`–`DE06` 取代**：不再删除个人端包与单用户模式，改为通过**双组装入口 + 依赖红线 + Cargo Feature 分层 + 模块解耦**消除“双模式互相污染”的维护税；仍保留修复 `crates → bins` 反向依赖与可选飞书单进程融合。 |
| `LD07`–`LD10`（WAL 读写分离、可配额容器与优雅停机、容器卫生与多用户 MCP/IMDS 防护、团队记忆/ZenKB/多模型、现代内嵌 Team Web） | 旧 M2 | **完整保留为 `zen-team` 轨道 M2**，与 `zen-personal` 个人体验轨道并行推进；其中通用引擎优化（如 WAL 读写池、只读工具并行、多模型路由、子任务执行器）沉淀在共享内核，两版共享红利。 |

---

## 2. 三层 Monorepo 拓扑与 Workspace 成员归属

在当前 23 个 Cargo Workspace 成员基础上，引入 `bins/zen-team` 与 `bins/zen-personal`，形成 **25 个成员的三层清晰拓扑**：

```mermaid
flowchart TB
  subgraph SharedCore["Layer 1 · Shared Core（共享内核，两版共用）"]
    DOM["zen-agent-domain (零内部依赖)"]
    PRT["zen-agent-ports"]
    COR["zen-agent-core (共享配置基元 + 分版 Profile)"]
    CTX["zen-agent-context"]
    QRY["zen-agent-runtime-query"]
    SCH["zen-agent-scheduler"]
    LLM["zen-agent-llm-bridge"]
    SBP["zen-agent-sandbox-protocol (承接共享协议/ELF校验)"]
    PRO["zen-agent-proto"]
    ADP["zen-agent-adapters (feature 分层: core / team / personal)"]
    APP["zen-agent-app (共享 Turn/Memory/Approval 编排)"]
    SVC["zen-agent-service (共享宿主装配库; 过渡期保留兼容 bin)"]
  end

  subgraph TeamEd["Layer 2 · zen-team 发行版（Linux 小团队服务器）"]
    ZTB["bins/zen-team (Team 唯一组装入口, fail-closed TeamEnforced)"]
    HTT["zen-agent-http [feature: team-http] (Team HTTP/SSE/Web)"]
    SBI["bins/zen-agent-sandbox-init (容器 init)"]
    DOC["bins/zen-agent-document-worker (容器 PDF 渲染)"]
    SWK["zen-agent-session-worker (adapters bin)"]
    CHC["zen-agent-channel-composition (可选飞书回调)"]
  end

  subgraph PersonalEd["Layer 3 · zen-personal 发行版（个人单机）"]
    ZPB["bins/zen-personal (Personal 本地守护进程入口, fail-closed LocalDevSingleUser)"]
    HTP["zen-agent-http [feature: personal-http] (个人 Mobile HTTP)"]
    CLT["zen-agent-client (零后端依赖轻量 gRPC 客户端)"]
    PRS["zen-agent-presentation"]
    TUA["zen-agent-tui-app"]
    TUI["bins/zen-agent-tui"]
    CLI["bins/zen-agent-cli (bin: zen)"]
    ACP["bins/zen-agent-acp (IDE ACP 桥接)"]
  end

  ZTB --> SVC
  ZTB --> HTT
  ZPB --> SVC
  ZPB --> HTP
  SVC --> APP
  APP --> ADP
  APP --> CTX & QRY & SCH
  ADP --> COR & PRT & DOM & SBP
  CLI --> TUI & PRS & CLT
  TUI --> TUA & CLT
  ACP --> CLT
  CLT --> PRO
```

### 2.1 全量 Workspace 成员归属清单（25 包）

| 归属层 | 包名 | 产物（bin/lib） | 当前状态与演进定位 |
|---|---|---|---|
| **Shared Core** | `zen-agent-domain` | lib | 领域模型与不变量（零内部依赖），两版严格共享 |
| **Shared Core** | `zen-agent-ports` | lib | 端口 trait 定义（仅依赖 `domain`），两版严格共享 |
| **Shared Core** | `zen-agent-core` | lib | 配置与 Profile 基元；Phase 2 清晰拆分为 `shared`、`personal_profile`（`.zen-agent/`）、`team_profile`（FHS `/etc/zen-agent`） |
| **Shared Core** | `zen-agent-context` | lib | 上下文装配与 Frontier 压缩，两版严格共享 |
| **Shared Core** | `zen-agent-runtime-query` | lib | 会话与任务读模型，两版严格共享 |
| **Shared Core** | `zen-agent-scheduler` | lib | 后台作业与调度器，两版严格共享 |
| **Shared Core** | `zen-agent-llm-bridge` | lib | LLM Provider 适配层，两版严格共享 |
| **Shared Core** | `zen-agent-sandbox-protocol` | lib | 沙箱通信协议；Phase 2 迁入 `sandbox-init` 共享常量/ELF 校验以消除 `crates → bins` 反向依赖 |
| **Shared Core** | `zen-agent-proto` | lib | 控制面 gRPC 协议定义（`zen-personal` 的 `zen`/`acp` 主通道 + `zen-team` 内部管理/测试） |
| **Shared Core** | `zen-agent-adapters` | lib + `zen-agent-session-worker` | 存储、MCP、沙箱、凭据后端；Phase 2 按 feature 拆分 `desktop-keyring` / `headless-secrets` / `team-docker` / `local-embeddings` |
| **Shared Core** | `zen-agent-app` | lib | 核心编排与用例层；Phase 2/3 将纯 Team 治理与纯 Personal 策略逐步收口为可插拔域模块 |
| **Shared Core（宿主装配层）** | `zen-agent-service` | lib + 兼容 bin | 承接共享控制面装配逻辑；Phase 1 作为 `zen-team` 与 `zen-personal` 的共享依赖库并保留兼容二进制，Phase 2 演进为按 edition feature 裁剪的宿主装配库 |
| **Shared HTTP（分版 feature）** | `zen-agent-http` | lib | Phase 1 维持现状；Phase 2 拆出 `team-http`（Team Web/API/SSE）与 `personal-http`（个人 Mobile OIDC）两个独立 feature/模块 |
| **`zen-team` 专属** | `bins/zen-team`（**新增**） | bin `zen-team` | **服务器小团队版唯一主入口**，fail-closed 强制 `TeamEnforced` |
| **`zen-team` 专属** | `bins/zen-agent-sandbox-init` | bin `zen-agent-sandbox-init` | Session 容器内 PID 1 init（Linux 容器镜像产物） |
| **`zen-team` 专属** | `bins/zen-agent-document-worker` | bin `zen-agent-document-worker` | 容器内文档/PDF 渲染 worker |
| **`zen-team` 专属** | `crates/zen-agent-channel-composition` | lib | 渠道回调装配（供可选飞书单进程接入使用） |
| **`zen-team` 过渡归档** | `bins/zen-agent-channeld` | bin `zen-agent-channeld` | 旧独立渠道守护进程；待可选飞书回调并入 `zen-team` 单进程后归档 |
| **`zen-personal` 专属** | `bins/zen-personal`（**新增**） | bin `zen-personal` | **个人单机版守护进程与本地配置入口**，fail-closed 强制 `LocalDevSingleUser` |
| **`zen-personal` 专属** | `bins/zen-agent-cli` | bin `zen` | 个人交互式 CLI + 启动内嵌 TUI（依赖轻量 `client`） |
| **`zen-personal` 专属** | `bins/zen-agent-tui` | lib + probe bin | 个人终端交互 UI |
| **`zen-personal` 专属** | `crates/zen-agent-tui-app` | lib | TUI 状态机与视图逻辑 |
| **`zen-personal` 专属** | `crates/zen-agent-presentation` | lib | CLI/TUI 输出渲染层 |
| **`zen-personal` 专属** | `bins/zen-agent-acp` | bin `zen-agent-acp` | 本地 IDE ACP 协议桥接 |
| **`zen-personal` 专属** | `crates/zen-agent-client` | lib | 轻量 gRPC 客户端 SDK（仅依赖 `proto`，零服务端/DB 依赖） |

---

## 3. 核心架构决策（`DE01`–`DE06`）

### `DE01`：双组装入口与 Fail-Closed 运行模式隔离

消除当前单个 `zen-agent-service` 同时暴露团队和个人子命令、且容易因配置误配而落入错误运行模式的风险：

| 维度 | `bins/zen-team`（二进制 `zen-team`） | `bins/zen-personal`（二进制 `zen-personal`） |
|---|---|---|
| **允许的 `AuthMode`** | 仅允许 `AuthMode::TeamEnforced`；若配置为 `LocalDevSingleUser` 或缺失 `auth.mode`，**启动即 fail-closed 退出**，并提示改用 `zen-personal` | 仅允许 `AuthMode::LocalDevSingleUser`；若配置为 `TeamEnforced` 或包含 `[feishu]` 团队配置，**启动即 fail-closed 退出**，并提示改用 `zen-team` |
| **子命令集合** | `serve`、`team-admin`、`check-team-deployment`、`check-team-open-gate`、`repository-credential`、`healthcheck` | `serve`、`init-profile`、`approve-readonly-http-mcp`、`confirm-remote-stop`、`healthcheck` |
| **显式禁止暴露的命令** | 不暴露 `init-profile`、`approve-readonly-http-mcp`、`confirm-remote-stop` | 不暴露 `team-admin`、`check-team-deployment`、`check-team-open-gate`、`repository-credential` |
| **默认凭据策略** | 无头 Linux `EncryptedFileSecretBackend`（systemd `CREDENTIALS_DIRECTORY` / `0600` KEK），禁止依赖桌面 D-Bus Keyring | 桌面平台优先系统 Keyring（支持 Windows/macOS/Linux 桌面），无桌面环境可回退加密文件后端 |
| **默认目录布局** | FHS 服务端路径（`/etc/zen-agent`、`/var/lib/zen-agent`） | 用户/工作区本地目录（`.zen-agent/`） |

> **为什么不把 `zen`（CLI/TUI）直接编进 `zen-personal` 单二进制（Phase 1）？**  
> 当前 `zen-agent-cli`（`zen`）已具备优良的轻量客户端边界（仅依赖 `client`/`proto`/`tui`，不链接 `sqlx`/`axum`/`ort`/`zen-agent-app`）。保持 `zen-personal`（本地守护进程与配置管理）+ `zen`（交互式终端）+ `zen-agent-acp`（IDE 桥接）组成 **`zen-personal` 发行包**，可确保客户端编译极快、崩溃隔离、且不破坏现有边界测试。后续在个人版体验阶段（Phase 3），可通过 `zen` 自动检测并拉起本地 `zen-personal serve` 实现“单命令开箱即用”体验。

### `DE02`：机械可检验的依赖红线（`cargo metadata` 守护）

在测试套件中新增并纳入 CI 必跑的 `edition_boundaries` 依赖图守卫（基于 `cargo metadata --locked --format-version 1` 校验传递依赖）：

1. **`zen-team` 零个人桌面依赖红线**：`zen-team` 生产依赖树中**禁止出现** `zen-agent-cli`、`zen-agent-tui`、`zen-agent-tui-app`、`zen-agent-presentation`、`zen-agent-acp`、`zen-agent-client`（以及 `ratatui`、`crossterm`、`syntect`、`pulldown-cmark`、`portable-pty`、`agent-client-protocol`）。
2. **`zen-personal` 轻量客户端零服务端依赖红线**：`zen-agent-cli`、`zen-agent-tui`、`zen-agent-acp`、`zen-agent-client` 生产依赖树中**禁止出现** `zen-team`、`zen-personal`、`zen-agent-service`、`zen-agent-app`、`zen-agent-adapters`。
3. **双入口互不依赖红线**：`zen-team` 与 `zen-personal` 彼此独立，严禁相互依赖。
4. **共享业务内核零反向依赖红线**：延续既有 [business_crate_boundaries.rs](../../../../crates/zen-agent-app/tests/business_crate_boundaries.rs)，并扩展检查在 Phase 2 完成后消除 `crates/* → bins/zen-agent-sandbox-init` 反向依赖。

### `DE03`：Cargo Feature 分层裁剪（Phase 2 落地）

Phase 1 先完成双组装入口与运行时 fail-closed 隔离；Phase 2 在共享层引入显式编译期 feature，避免两版背负彼此的第三方依赖与代码体积：

- **`zen-agent-adapters`**：
  - 将当前一刀切的 `full` 拆分为：`core-storage`（SQLite/FTS/工具基础）、`headless-secrets`（AES-256-GCM 加密文件后端）、`desktop-keyring`（桌面 `keyring`）、`team-docker`（Session 容器与仓库传输 worker）、`channels`（飞书回调）、`local-embeddings`（可选 ONNX，默认不强制编入最小发行包）。
  - `zen-team` 在 Linux 构建时可完全关闭 `desktop-keyring` 与 `windows-sys`；`zen-personal` 在跨平台构建时保留 `desktop-keyring` 与本地原生执行器。
- **`zen-agent-http`**：
  - 拆分为 `team-http` 与 `personal-http` 两个独立 feature/模块，彻底解耦 Team Web/API 与个人 Mobile OIDC 路由。
- **`zen-agent-service`**：
  - 暴露 `edition-team` 与 `edition-personal` 两个 feature（默认两者均开以保持兼容二进制与全量 workspace 测试通过）；`bins/zen-team` 仅启用 `edition-team`，`bins/zen-personal` 仅启用 `edition-personal`。

### `DE04`：配置与目录模型分治（Phase 2 落地）

在 `zen-agent-core` 中保留共享配置结构体（LLM Provider、上下文/记忆策略、工具与审批基础策略、调度器参数），同时把顶层配置解析拆成两套语义清晰的加载器：
- **Team Profile Loader**：面向 FHS 目录（`/etc/zen-agent/service.json`、`/var/lib/zen-agent/`），默认 `AuthMode::TeamEnforced`，严禁隐式回退到当前目录 `.zen-agent/`。
- **Personal Profile Loader**：面向工作区/用户目录（`.zen-agent/service.json`、`.zen-agent/client.json`），默认 `AuthMode::LocalDevSingleUser`，支持 Windows/macOS/Linux 跨平台路径。

### `DE05`：双发行版构建产物与打包目录规范

统一在 `packaging/` 下明确区分双发行版资产：

| 发行版 | 打包目录 | 构建命令 | 发行产物清单 | 目标平台 |
|---|---|---|---|---|
| **`zen-team`** | `packaging/team/`、`packaging/service/`、`packaging/session/`、`packaging/document/` | `cargo build --locked --release -p zen-team -p zen-agent-sandbox-init -p zen-agent-document-worker` + `--bin zen-agent-session-worker` | `zen-team`（主服务 + 运维 CLI）、`zen-agent-sandbox-init`、`zen-agent-session-worker`、`zen-agent-document-worker`、systemd/Nginx/Caddy/Docker 镜像 | Linux (`x86_64` / `aarch64`) |
| **`zen-personal`** | `packaging/personal/`（新增） | `cargo build --locked --release -p zen-personal -p zen-agent-cli -p zen-agent-acp` | `zen-personal`（本地守护进程与配置管理）、`zen`（CLI + TUI）、`zen-agent-acp`（IDE 桥接） | Linux / Windows / macOS |

> 过渡期保留 `bins/zen-agent-service` 兼容二进制，直至 `packaging/service/Dockerfile`、`packaging/team/zen-agent-team.service` 及既有文档/测试全部平滑切换至 `zen-team`。

### `DE06`：三层 CI 门禁矩阵（单主干防互相回归）

将 [.github/workflows/ci.yml](../../../../.github/workflows/ci.yml) 重组为三个职责清晰的验证段（或并行 job），确保单 `master` 主干下任意改动都不会悄悄破坏另一发行版：

1. **Shared Core Gate**：全工作区 `rustfmt`、`cargo check --locked --workspace --lib --bins`、`cargo clippy`、`domain`/`ports`/`adapters`/`app` 核心行为测试与 `business_crate_boundaries`。
2. **`zen-team` Edition Gate**：`zen-team` 入口契约与 fail-closed 模式测试、依赖红线测试（无桌面/CLI 依赖）、`zen-agent-service` Team 集成测试（`team_auth`/`team_sessions`/`workspace_files`/`team_governance`/`team_deployment_preflight`/`team_web`/`logging`）、`team_web_behavior.test.cjs`、`packaging/team/tests/`、Docker 构建上下文校验。
3. **`zen-personal` Edition Gate**：`zen-personal` 入口契约与 fail-closed 模式测试、依赖红线测试（轻量客户端零服务端依赖）、`zen-agent-cli` / `zen-agent-client` / `zen-agent-acp` 核心冒烟测试，并预留 Windows Runner 交叉编译/冒烟扩展位。

---

## 4. 双轨演进路线总览（共享内核 + 并行产品迭代）

```mermaid
flowchart LR
  M0["M0 公共基线 (已完成)\n112a6229 / v0.25.0-m0-baseline"]
  E1["Phase E1 (1–2天)\n双组装入口 zen-team + zen-personal\nfail-closed 守卫 + 依赖红线 + CI 三层门禁"]
  E2["Phase E2 (1–2周)\n共享内核解耦与 Feature 物理隔离\n修 sandbox-init 反向依赖 / 拆 http 与 core 配置 / 切换打包"]
  T2["Track T · zen-team M2 (3–5周)\nWAL 读写分离 / 优雅停机 / 容器与 MCP 加固\n团队记忆与 ZenKB / 单进程飞书 / 现代 Team Web"]
  P2["Track P · zen-personal P1/P2 (并行)\n无 Docker 原生本地执行器 / zen 自动拉起本地服务\n工具并行 + Plan Mode + 拦截型 Hook (沉淀共享内核)"]

  M0 --> E1 --> E2
  E2 --> T2
  E2 --> P2
```

> **核心收益**：`T2` 与 `P2` 中所有属于 Agent 核心执行力的升级（如 SQLite WAL 读写池、只读工具并行、多模型 Profile 路由、委托子任务执行消费者、拦截型 Hook、Plan Mode）都直接落在 Shared Core 中，**一次实现，双版同时升级**；而部署、鉴权、UI 与沙箱后端的差异被严格隔离在各自发行版边界内。

---

## 5. 审评确认项（进入 Phase E1 前）

在启动 [分阶段实施任务计划](../../../plans/v0.25.0/2026-11-24-monorepo-dual-edition-implementation-plan.md) 的 **Phase E1** 前，请确认以下 3 项边界口径无异议：

1. **二进制命名**：团队主程序命名为 `zen-team`、个人本地守护进程命名为 `zen-personal`、个人交互终端保持 `zen`（`zen-agent-cli`），过渡期保留 `zen-agent-service` 兼容二进制。
2. **个人版进程形态**：Phase E1/E2 保持「`zen-personal` 守护进程 + 轻量 `zen` CLI/TUI + `zen-agent-acp`」三件套发行，不把 `zen-agent-app`/SQLite 强塞进 `zen` 客户端；Phase 3 通过 `zen` 自动管理本地 `zen-personal` 守护进程实现一键启动体验。
3. **推进节奏**：先执行 **Phase E1（双组装入口 + 依赖红线 + 打包脚本 + CI 三层门禁）**，确认全绿后再执行 **Phase E2（Feature 物理隔离与 `sandbox-init`/HTTP/配置拆分）**，随后并行进入 **Track T（`zen-team` M2）** 与 **Track P（`zen-personal` 本地能力补齐）**。
