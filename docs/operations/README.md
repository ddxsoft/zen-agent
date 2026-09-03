# Zen Agent 操作指南

> 当前开发版本：**v0.19.0 M4**（Implemented / Development-closed；`formal_release: false`；`release_ready: false`）
> 最后更新：2026-08-26

本文档是 `docs/operations/` 的**统一入口**，汇总安装、日常使用、各功能域操作与版本文档索引。v0.19.0 已完成上下文规划基本功能与开发闭环，允许进入 v0.19.1；其资格依据为 owner exception，serialized workspace 为 `NOT_RECERTIFIED`。v0.19.0 不正式发布，正式发布目标为 v0.19.2。

---

## 1. 文档导航

| 类型 | 文档 | 说明 |
| --- | --- | --- |
| 快速上手 | [local-self-host-quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) | 最短安装启动路径 |
| 终端分屏 | [wezterm-split-pane-tui-guide](2026-06-22-zen-agent-wezterm-split-pane-tui-guide.md) | WezTerm 分屏跑 TUI + CLI 监控 |
| 安装与配置 | [install-configuration-and-usage-guide](2026-05-05-zen-agent-install-configuration-and-usage-guide.md) | Profile、service.json、优先级（原理仍适用） |
| v0.18.4 M2 TUI 迁移 | [legacy TUI migration guide](2026-08-11-zen-agent-v0.18.4-m2-tui-migration-guide.md) | 退休命令替代、四二进制集合与完整 v0.18.3 恢复边界 |
| 当前 v0.17.0 Skill 操作 | [governed skills operator guide](2026-07-31-zen-agent-v0.17.0-governed-skills-operator-guide.md) | 推荐、预览、确认、attach/detach、readiness 与恢复 |
| 当前 v0.17.0 发布边界 | [release closure](../architecture/v0.17/v0.17.0/2026-07-31-zen-agent-v0.17.0-release-closure.md) | evidence-dependent conditional 收口 |
| 当前 v0.16.0 Knowledge 操作 | [Knowledge operator guide](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md) | 配置、list/inspect/check/search、readiness 与 Doctor |
| 当前 v0.16.0 发布边界 | [release closure](../architecture/v0.16/v0.16.0/2026-07-27-zen-agent-v0.16.0-release-closure.md) | conditional 收口、门禁缺口与非声明 |
| 当前 v0.15 ACP 操作 | [v0.15 ACP operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md) | Zed 本地 custom agent、权限/取消、诊断与回滚 |
| v0.17.1 ACP early-ack | [early-ack operator note](2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md) | `prebuffer_overflow` 诊断、修复边界与证据入口 |
| 本地集成入口 | [integrations/acp](../../integrations/acp/README.md) | 可复制的 Zed 示例与 PATH/endpoint 说明 |
| Registry 边界 | [ACP registry readiness](2026-07-20-zen-agent-v0.15-acp-registry-readiness.md) | 公开 Registry 缺口清单（非提交物） |
| 当前里程碑 | [v0.15.3 development milestones](../architecture/v0.15/v0.15.3/2026-07-20-zen-agent-v0.15.3-development-milestones.md) | v0.15.3 M1–M5 范围与门禁 |
| 发布收口 | [v0.15.3 release closure](../architecture/v0.15/v0.15.3/2026-07-21-zen-agent-v0.15.3-release-closure.md) | focused closure；Zed 手工采用与 workspace 全量门禁为 NOT RUN |
| CLI/TUI 统一面 | [v0.12 operator guide](2026-07-07-zen-agent-v0.12-operator-guide.md) | Chat、Doctor、Shell Completions、JSON/`zen call` |
| 兼容矩阵 | [hermes-compatibility-matrix](2026-05-05-zen-agent-hermes-compatibility-matrix.md) | 历史入口退休与兼容边界 |

### 按版本查阅 operator guide

| 版本 | 主题 | 文档 |
| --- | --- | --- |
| v0.19.2 M5 | Optional semantic fold canary（release-default disabled；cost ACK required） | [semantic fold canary guide](2026-09-03-zen-agent-v0.19.2-semantic-fold-canary-guide.md) |
| v0.19.0 | 全局上下文规划基本功能（Development-closed；not formally released） | [operator guide](2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md) / [known limitations](2026-08-25-zen-agent-v0.19.0-known-limitations.md) / [rollback boundary](2026-08-25-zen-agent-v0.19.0-rollback-boundary.md) / [validation notes](2026-08-25-zen-agent-v0.19.0-release-validation-notes.md) / [development closure](../architecture/v0.19/v0.19.0/2026-08-25-zen-agent-v0.19.0-development-closure.md) / [v0.19.1 handoff](../plans/v0.19.1/2026-08-26-zen-agent-v0.19.1-entry-handoff.md) |
| v0.18.4 | Qualification-closed（M1–M3 PASS；M4 qualification PASS；serialized NOT RUN；not release-ready） | [operator guide](2026-08-12-zen-agent-v0.18.4-operator-guide.md) / [migration guide](2026-08-12-zen-agent-v0.18.4-migration-guide.md) / [known limitations](2026-08-12-zen-agent-v0.18.4-known-limitations.md) / [rollback boundary](2026-08-12-zen-agent-v0.18.4-rollback-boundary.md) / [release validation](2026-08-12-zen-agent-v0.18.4-release-validation-notes.md) / [qualification closure](../architecture/v0.18/v0.18.4/2026-08-12-zen-agent-v0.18.4-release-closure.md) / [mainline status](../architecture/v0.18/2026-08-12-zen-agent-v0.18-mainline-status.md) / [command migration guide](2026-08-11-zen-agent-v0.18.4-command-migration-guide.md) / [M2 TUI migration guide](2026-08-11-zen-agent-v0.18.4-m2-tui-migration-guide.md) / [development milestones](../architecture/v0.18/v0.18.4/2026-08-11-zen-agent-v0.18.4-development-milestones.md) |
| v0.18.3 | Unified CLI + Chat-first omitted-ui TTY default（`--ui legacy` 保留；`Implemented / Default-switched / Conditional`） | [release closure](../architecture/v0.18/v0.18.3/2026-08-11-zen-agent-v0.18.3-release-closure.md) / [operator guide](2026-08-11-zen-agent-v0.18.3-operator-guide.md) / [known limitations](2026-08-11-zen-agent-v0.18.3-known-limitations.md) / [rollback boundary](2026-08-11-zen-agent-v0.18.3-rollback-boundary.md) / [release validation](2026-08-11-zen-agent-v0.18.3-release-validation-notes.md) / [command migration guide](2026-08-10-zen-agent-v0.18.3-command-migration-guide.md) / [M5 evidence](../plans/v0.18.3/2026-08-11-zen-agent-v0.18.3-m5-implementation-evidence.md) |
| v0.18.2 | Virtualized rich rendering + operator work views preview (opt-in `--ui next`) | [preview guide](2026-08-09-zen-agent-v0.18.2-tui-preview-guide.md) / [known limitations](2026-08-09-zen-agent-v0.18.2-known-limitations.md) / [rollback](2026-08-09-zen-agent-v0.18.2-rollback-boundary.md) / [release validation](2026-08-09-zen-agent-v0.18.2-release-validation-notes.md) / [default-switch draft](2026-08-09-zen-agent-v0.18.3-default-switch-rollback-procedure-draft.md) / [release closure](../architecture/v0.18/v0.18.2/2026-08-09-zen-agent-v0.18.2-release-closure.md) |
| v0.18.1 | TUI Application Core and Chat-first preview (opt-in `--ui next`) | [preview guide](2026-08-08-zen-agent-v0.18.1-tui-preview-guide.md) / [known limitations](2026-08-08-zen-agent-v0.18.1-known-limitations.md) / [rollback](2026-08-08-zen-agent-v0.18.1-rollback-boundary.md) / [release validation](2026-08-08-zen-agent-v0.18.1-release-validation-notes.md) / [release closure](../architecture/v0.18/v0.18.1/2026-08-08-zen-agent-v0.18.1-release-closure.md) |
| v0.17.1 | ACP SubmitPrompt early-ack（prebuffer overflow 修复） | [operator note](2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md) / [known limitations](2026-08-07-zen-agent-v0.17.1-known-limitations.md) / [rollback](2026-08-07-zen-agent-v0.17.1-rollback-boundary.md) / [release closure](../architecture/v0.17/v0.17.1/2026-08-07-zen-agent-v0.17.1-release-closure.md) |
| v0.17.0 | 受治理的按需 Skill 发现与 session attachment | [operator guide](2026-07-31-zen-agent-v0.17.0-governed-skills-operator-guide.md) / [known limitations](2026-07-31-zen-agent-v0.17.0-known-limitations.md) / [rollback](2026-07-31-zen-agent-v0.17.0-rollback-boundary.md) / [release closure](../architecture/v0.17/v0.17.0/2026-07-31-zen-agent-v0.17.0-release-closure.md) |
| v0.16.0 | 可插拔只读 Knowledge backend、检查证据与 operator surface | [operator guide](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md) / [known limitations](2026-07-27-zen-agent-v0.16.0-known-limitations.md) / [rollback](2026-07-27-zen-agent-v0.16.0-rollback-boundary.md) / [release closure](../architecture/v0.16/v0.16.0/2026-07-27-zen-agent-v0.16.0-release-closure.md) |
| v0.15.6 | 有界模型调用恢复、显式终态与跨表面一致投影 | [design](../superpowers/specs/2026-07-22-v0.15.6-model-call-reliability-boundary-design.md) / [qualification evidence](../plans/v0.15.6/2026-07-22-zen-agent-v0.15.6-model-call-reliability-evidence.md) |
| v0.15.3 | ACP 兼容契约冻结、Zed 本地打包、operator/Registry 边界、采用收口 | [operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md) / [registry readiness](2026-07-20-zen-agent-v0.15-acp-registry-readiness.md) / [release closure](../architecture/v0.15/v0.15.3/2026-07-21-zen-agent-v0.15.3-release-closure.md) |
| v0.15.2 | 交互式权限、Turn 取消、同进程多轮连续性 | [design](../architecture/v0.15/v0.15.2/2026-07-19-zen-agent-v0.15.2-interactive-permission-turn-cancellation-design.md) / [release closure](../architecture/v0.15/v0.15.2/2026-07-20-zen-agent-v0.15.2-release-closure.md) |
| v0.15.1 | Tool call 可视化与有界 ledger | [release closure](../architecture/v0.15/v0.15.1/2026-07-19-zen-agent-v0.15.1-release-closure.md) |
| v0.15.0 | ACP stdio 骨架、workspace 绑定、流式 chat loop | [release closure](../architecture/v0.15/v0.15.0/2026-07-17-zen-agent-v0.15.0-release-closure.md) / [bridge design](../architecture/v0.15/2026-07-17-zen-agent-v0.15-acp-protocol-bridge-design.md) |
| v0.14.0 | Service-owned 无人值守 Scheduler 运行时 | [operator-guide](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md) |
| v0.13.4 | Skills 有效性反馈（helpful / unhelpful / needs-review） | [operator-guide](2026-07-13-zen-agent-v0.13.4-effectiveness-operator-guide.md) |
| v0.13.3 | Daily Skills 推荐与只读规划面 | [operator-guide](2026-07-12-zen-agent-v0.13.3-daily-skills-operator-guide.md) |
| v0.12.3 / v0.12 mainline | CLI/TUI、Chat、Doctor、Shell Completions 与统一排障 | [unified operator guide](2026-07-07-zen-agent-v0.12-operator-guide.md) |
| v0.12.2 | Zen Chat REPL、Non-TTY 回退与发布闭环 | [operator-guide](2026-07-10-zen-agent-v0.12.2-chat-operator-guide.md) |
| v0.12.1 | TUI 仪表盘与交互式面板 | [operator-guide](2026-07-09-zen-agent-v0.12.1-tui-dashboard-operator-guide.md) |
| v0.12.0 | JSON 机器可读输出与只读 `zen call` 调试 | [client-foundation-notes](2026-07-07-zen-agent-v0.12.0-client-foundation-notes.md) |
| v0.11.2 | 流式输出（Streaming Egress）、原子回退与 Worker 租约 | [operator-guide](2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md) |
| v0.11.1 | Channel 守护进程（channeld）与传输注册表 | [operator-guide](2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md) |
| v0.11.0 | 飞书闭环回复与工作流提取 | [operator-notes](2026-07-06-zen-agent-v0.11.0-feishu-closed-loop-notes.md) |
| v0.10.5 | 限制性 LLM Canary 评估表面与 Canary 决策 | [operator-guide](2026-07-02-zen-agent-v0.10.5-operator-guide.md) |
| v0.10.3 | 生产缩减 Orchestrator Canary 部署与 SLO | [operator-guide](2026-06-30-zen-agent-v0.10.3-operator-guide.md) |
| v0.10.2 | 上下文缩减 Orchestrator 显式 Canary 部署策略 | [operator-guide](2026-06-29-zen-agent-v0.10.2-operator-guide.md) |
| v0.10.1 | 缩减 Orchestrator、工作内存（Working Memory）与 Archivist 细化 | [operator-guide](2026-06-28-zen-agent-v0.10.1-operator-guide.md) |
| v0.10.0 | 上下文与内存优化、分段预算、混合检索与隐私边界 | [operator-guide](2026-06-27-zen-agent-v0.10.0-operator-guide.md) |
| v0.9.3 | MCP SSE 传输与 PKCE 认证授权 | [operator-guide](2026-06-26-zen-agent-v0.9.3-operator-guide.md) |
| v0.9.2 | MCP 受控扩展、配置审查提案与单次变更授权 | [operator-guide](2026-06-24-zen-agent-v0.9.2-operator-guide.md) |
| v0.9.1 | MCP OAuth 设备流认证与撤销 | [operator-guide](2026-06-23-zen-agent-v0.9.1-operator-guide.md) |
| v0.9.0 | 只读 MCP 工具配置与 Stdio/HTTP 信任策略 | [operator-guide](2026-06-23-zen-agent-mcp-operator-guide.md) |
| v0.8.5 | 内存重要性审查标记、Hygiene 快照与质量评估指标 | [operator-guide](2026-06-23-zen-agent-v0.8.5-operator-guide.md) |
| v0.8.4 | SQLite FTS5/Keyword 检索、精确评分拆分与 Workspace 规则 | [operator-guide](2026-06-22-zen-agent-v0.8.4-operator-guide.md) |
| v0.8.3 | 内存提取策略（MemoryDeposition）、Archivist 触发与按需召回 | [operator-guide](2026-06-21-zen-agent-v0.8.3-operator-guide.md) |
| v0.8.2 | LLM 自动压缩策略、熔断器与尝试证据 | [operator-guide](2026-06-07-zen-agent-v0.8.2-operator-guide.md) |
| v0.8.1 | SQLite 内存 recall 诊断、Citation 审查与写入脱敏 | [operator-guide](2026-06-07-zen-agent-v0.8.1-operator-guide.md) |
| v0.8.0 | 上下文压力评估、预估 Guard 与后置使用校准 | [operator-guide](2026-06-07-zen-agent-v0.8.0-operator-guide.md) |
| v0.7.9 | Plugin runtime、source policy、依赖准备、缓存 | [operator-guide](2026-06-06-zen-agent-v0.7.9-operator-guide.md) |
| v0.7.8 | Managed runtime bootstrap、node/python | [operator-guide](2026-06-05-zen-agent-v0.7.8-operator-guide.md) |
| v0.7.7 | Provider streaming、thinking、cost evidence | [operator-guide](2026-06-04-zen-agent-v0.7.7-operator-guide.md) |
| v0.7.6 | 飞书频道生产试点 | [operator-guide](2026-05-28-zen-agent-v0.7.6-operator-guide.md) |
| v0.7.5 | Anthropic provider profile | [operator-guide](2026-05-28-zen-agent-v0.7.5-operator-guide.md) |
| v0.7.4 | 定时调度、due-run、任务图交接 | [operator-guide](2026-05-27-zen-agent-v0.7.4-operator-guide.md) |
| v0.7.3 | 任务图、委托计划、进度传播 | [operator-guide](2026-05-26-zen-agent-v0.7.3-operator-guide.md) |
| v0.7.2 | 远程 registry、安装审查、staged proposal | [operator-guide](2026-05-26-zen-agent-v0.7.2-operator-guide.md) |
| v0.7.1 | HTTP/SSE MCP 传输 | [operator-guide](2026-05-25-zen-agent-v0.7.1-operator-guide.md) |
| v0.7.0 | 本地生态系统、MCP、executable source 生命周期 | [operator-guide](2026-05-25-zen-agent-v0.7.0-operator-guide.md) |
| v0.6.x | MCP、凭证、Hook、Coder 变更等 | 见 `docs/operations/*v0.6*-operator-guide.md` |
| v0.5.x | 频道、自治、技能包、调度意图等 | 见 `docs/operations/*v0.5*-operator-guide.md` |
| v0.3 | 流式会话、审批、Provider 切换 | [operator-guide](2026-05-07-zen-agent-v0.3-operator-guide.md) |

---

## 2. 环境与构建

### 前置条件

- 已安装 **Rust toolchain**（见仓库根目录 `rust-toolchain.toml`）
- 在 **workspace 根目录**执行命令
- 当前阶段为 **单用户 workspace-local self-host**，不提供 Docker / systemd / 多租户部署
- ACP 本地采用另需：`zen-agent-acp` 对 **Zed 可见的 PATH**，以及操作员自行启动的 `zen-agent-service`

### 构建

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo build --release
```

产物（Windows 带 `.exe`）：

| 二进制 | 用途 |
| --- | --- |
| `target/release/zen-agent-service` | gRPC 控制面服务（唯一真相源，包含任务、存储、LLM、通道状态） |
| `target/release/zen` | 唯一终端客户端；包含命令、Chat 与 operator Work views |
| `target/release/zen-agent-acp` | ACP v1 stdio 桥（由编辑器拉起；不自动启动 service） |
| `target/release/zen-agent-channeld` | 通道守护进程（飞书 Webhook、Email 轮询，作为 gRPC 桥接服务） |

### 初始化 Profile

```powershell
.\target\release\zen-agent-service.exe init-profile
```

默认在 workspace 根目录创建 `.zen-agent/`：

```
.zen-agent/
├── service.json      # 服务配置
├── client.json       # zen 客户端端点
├── state.sqlite3     # 状态库
└── skills/           # Profile 级 skill
```

Skill 发现顺序：`.zen-agent/skills/*.json` → `<workspace>/skills/*.json`（workspace 覆盖 profile）。

### 配置优先级

**Service 侧**：命令行参数 → 环境变量 → `service.json` → 默认值

**zen 客户端侧**：`--endpoint` → `ZEN_AGENT_ENDPOINT` → `client.json` → `http://127.0.0.1:50051`

**ACP 桥**：仅接受显式 `--endpoint`（默认 `http://127.0.0.1:50051`）。**不消费** `ZEN_AGENT_ENDPOINT`。

共享 profile 目录：

```powershell
# Service
zen-agent-service serve --profile-dir .zen-agent

# 终端客户端
zen --profile-dir .zen-agent status
zen --profile-dir .zen-agent
```

---

## 3. 启动与验证

### 启动服务

在单机协同拓扑中，推荐同时启动控制面服务和通道守护进程：

```powershell
# 1. 启动 gRPC 控制面服务
.\target\release\zen-agent-service.exe serve

# 2. 启动通道守护进程（用于外部事件接入，如飞书/Email）
.\target\release\zen-agent-channeld.exe serve
```

ACP / Zed 路径：**先**确认 service 可达，再由编辑器按配置拉起 `zen-agent-acp`。示例不安装软件、不代启 service。

### 验证状态

`zen` 提供机器可读（JSON）和人眼可读（Text）两种验证路径：

```powershell
# Text 路径验证
zen status

# JSON 路径验证（格式化 pretty JSON 输出至 stdout）
zen status --json

# 只读诊断汇总（不修复配置、不改 service 状态）
zen doctor
zen doctor --continue
zen doctor --json

# 交互式终端界面验证
zen
```

期望看到 `status: SERVING` 及支持的 RPC 列表。Doctor 退出码：`0` 健康/仅警告，`1` 普通失败，`2` 服务不可达或超时。

---

## 4. 核心日常交互接口

当前产品通过 `zen` 提供终端 Chat、operator Work views 与 JSON 只读调试；编辑器侧由 ACP 桥接入。

### 4.1 终端 Chat 交互 (`zen chat`)

`zen chat` 提供轻量级终端 Chat REPL：

- **REPL 交互**：当 stdin 和 stdout 均为 TTY 且无参数时，运行 `zen chat` 开启 `zen> ` REPL。
- **单次交互 (One-shot)**：支持通过 `-m` 或直接传入消息（例如 `zen chat -m "summarize the current session"`）。
- **非 TTY 管道模式**：接收外部管道流输入（例如 `"prompt 1\nprompt 2" | zen chat`），每一非空行作为一个 Prompt 串行提问。
- **支持的 Slash 指令 (在 REPL 中运行)**：
  - `/quit` 或 `/exit`：退出 REPL。
  - `/status`：向 stderr 输出当前会话 ID、激活技能和事件模式的状态摘要。
  - `/session`：向 stderr 打印当前会话 ID。
  - `/new`：开启一个新会话，并将 REPL 切换到该新会话中。
  - `/approve [note]`：批准当前会话中最新的一笔 pending 审批请求。
  - `/deny [note]`：拒绝当前会话中最新的一笔 pending 审批请求。
  - `/skill <name>`：在会话中动态加载/卸载指定技能。

### 4.2 交互式终端与 operator Work views (`zen`)

在 TTY 中运行 `zen` 进入当前交互式终端，运行 `zen chat` 直接进入 Chat。Status、Tasks、Session、Channels、MCP 与 Diagnostics 等 operator Work views 均由这一运行时提供；按 `?` 查看当前键位，按 `Ctrl+Q` 退出。

### 4.3 机器可读 JSON 输出与 `zen call`

- **JSON 格式化输出**：使用 `--json` 参数可使以下命令输出包含 `{ "ok": true/false, "data": {}, "error": {} }` 的机器可读数据结构：
  ```powershell
  zen status --json
  zen tasks --json
  zen transcript <session_id> --json
  zen inspect-session <session_id> --json
  zen inspect-task <task_id> --json
  ```
- **调试线 `zen call`**：提供无反射的白名单 RPC 只读调试命令：
  ```powershell
  zen call --method HealthControl.Check --params '{}'
  zen call --method RuntimeControl.GetVersion --params '{}'
  zen call --method SessionControl.GetSessionShell --params '{}'
  zen call --method SessionControl.GetSession --params '{"session_id":"<id>"}'
  ```

### 4.4 Doctor 与 Shell Completions（v0.12.3+）

```powershell
zen doctor
zen doctor --continue
zen doctor --json

zen completions bash
zen completions zsh
zen completions fish
zen completions powershell
```

Doctor 只读，不修复配置、不触发主动 provider/MCP check、不写 RPC。Completions 从当前 clap 命令树生成静态脚本，不联系 service、不读凭证、不安装文件。详情见 [v0.12 operator guide](2026-07-07-zen-agent-v0.12-operator-guide.md)。

### 4.5 ACP 桥与 Zed 本地采用（v0.15.x）

Wire 锁定：ACP v1，`agent-client-protocol 1.2.0`，schema 1.4.0。

支持的生产面：`initialize`、`session/new`、`session/prompt`、`session/cancel`、一次性 permission（Allow once / Reject once）、session update 流式文本与 tool 投影。

最小成功路径：

1. 操作员启动并验证 `zen-agent-service`（默认 `http://127.0.0.1:50051`）。
2. 构建/安装 `zen-agent-acp`，确保其在 **Zed 继承的 PATH** 上。
3. 将 [`integrations/acp/zed.external-agent.example.json`](../../integrations/acp/zed.external-agent.example.json) 中的 `agent_servers.zen-agent` 复制到 Zed → Agent Settings → Add Agent → Add Custom Agent。
4. 在**已授权的绝对路径 workspace** 中开新 external-agent thread；Zed 经 `session/new.cwd` 提供工作目录。
5. 提交文本 prompt，观察流式文本。

```text
zen-agent-acp --endpoint http://127.0.0.1:50051
```

约束摘要：

- 关闭对该 external agent 的 MCP forwarding（非空 `mcpServers` → `acp.session.mcp_servers.unsupported`）。
- 不要用环境变量覆盖 cwd；相对/越权路径 → `session.working_directory.must_be_absolute`。
- `session/cancel` 映射到 service-owned `CancelTurn`（原因：ACP client requested cancellation）；不要用 `InterruptSession` 代替 Turn 取消。
- 权限超时/取消/断连走 fail-closed；不要自动放行。
- 仓库示例**不会**被自动发现；**不是** ACP Registry 清单。

完整步骤、失败矩阵与客户端支持级别见 [v0.15 ACP operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md)。本地集成短说明见 [integrations/acp](../../integrations/acp/README.md)。

| 客户端 | v0.15.3 状态 |
| --- | --- |
| Zed custom agent | Supported configuration target（配置目标，非认证） |
| Grok TUI | Experimental/Unverified |
| third-party VS Code ACP Client | Experimental/Unverified |
| Visual Studio | Unsupported/Deferred |
| JetBrains | Unsupported/Deferred |

---

## 5. 功能域操作速查

> 当前终端客户端仅使用 `zen`；下文示例统一采用这一入口。
> **原则**：zen/ACP 只渲染 service-owned 快照或提交 operator intent，不直接读 SQLite、不扫 PATH（ACP 二进制安装除外）、不持有密钥。

### 5.1 本地生态系统与 MCP（v0.7.0+ / v0.9.x+）

#### Stdio 与基础配置

对 stdio/HTTP 的 MCP 服务进行检查与启停：

```powershell
zen mcp list
zen mcp inspect <server-id>
zen mcp check <server-id>              # 显式启动验证并创建快照（有副作用）
zen mcp enable|disable <server-id> --reason "..."
```

配置信任策略：

```powershell
zen external-source-trust upsert --source-kind mcp --source-id mcp.<server-id> --transport stdio --allow-local-process --credential-scope mcp --permission read
```

#### MCP 注册表候选工作流 (Registry Candidates)

```powershell
zen mcp registry discover
zen mcp registry inspect <candidate_id>
zen mcp registry approve <candidate_id>
zen mcp registry revoke-approval <candidate_id>
zen mcp registry apply <candidate_id> --draft-digest <digest> --expected-config-revision <revision>
```

#### PKCE / OAuth 授权流程

针对需要授权的 HTTP/SSE MCP 服务，通过设备流或 PKCE 绑定凭证：

```powershell
zen mcp authorize --pkce <server_id>
zen mcp authorization-status <server_id>
zen mcp revoke-authorization <server_id>
```

> **ACP 注意**：编辑器侧 MCP forwarding 与 service 侧 MCP 配置是不同边界。v0.15 ACP 拒绝 session 上非空 `mcpServers`；日常 MCP 运维仍用本节 CLI。

### 5.2 远程 Registry 与安装审查（v0.7.2+）

```powershell
zen registry list
zen registry inspect <source>
zen registry refresh <source>
zen registry catalog <source>
zen registry entry <source> <entry-id>
zen registry review <source> <entry-id>
zen registry approve-review|reject-review <proposal-id>
zen registry proposals
```

### 5.3 任务图与委托（v0.7.3+）

```powershell
zen task-graph list
zen task-graph inspect <graph-id>
zen task-graph plan <session-id> ...
zen task-graph cancel-child|cancel <id>
zen task-graph resume-parent <graph-id>
```

### 5.4 定时调度（v0.7.4+）与 Scheduler 运行时（v0.14.0+）

Stewardship 调度面（既有）：

```powershell
zen stewardship schedule preview ...
zen stewardship schedule approve|reject <id>
zen stewardship schedule activate|pause|resume|cancel <id>
zen stewardship schedule list
zen stewardship schedule upcoming
zen stewardship scheduled-automation ...
```

Service-owned Scheduler（v0.14.0；CLI 为薄传输）：

```powershell
zen scheduler status
zen scheduler status --json
zen scheduler queue --limit 20
zen scheduler inspect --kind background_job --id <opaque-work-id>
zen scheduler retry --kind background_job --id <id> --expected-state RETRY_SCHEDULED --expected-updated-at <ts> --reason "..."
zen scheduler cancel --kind scheduled_automation --id <id> --expected-state READY --expected-updated-at <ts> --reason "..."
zen scheduler recover-stale preview --limit 20
zen scheduler recover-stale apply --preview-token <token> --reason "..."
```

健康态：`DISABLED` / `HEALTHY` / `DEGRADED` / `STALLED` / `RECOVERY_REQUIRED`。`RECOVERY_REQUIRED` 需人工决策，不是自动重放许可。Stewardship 无人值守 worker 仍为 opt-in/default-off。详情见 [v0.14.0 scheduler operator guide](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md)。

### 5.5 Provider Profile（v0.7.5+）

```powershell
zen provider-profiles
zen provider-check [profile-name]
zen switch-provider-profile <name>
```

### 5.6 飞书频道与流式通道（v0.7.6+ / v0.11.x+）

```powershell
zen channel list
zen channel feishu-check
zen channel transport-test ...
zen channel bindings ...
zen channel approve|reject|rebind ...
zen channel delivery ...
zen channel delivery-tick
```

**流式通道（Streaming Egress）约束**：

- 默认流式策略为关闭状态，需配置 `channel_streaming.enabled=true` 开启。
- 对接的 Adapter 必须实现 `ChannelStreamDeliveryPort` 接口，否则自动降级为 Outbox 原子发送（Atomic Fallback）。
- Ticker 执行端受 SQLite 后置的 Delivery Worker Lease 租约锁保护，确保多实例环境下单写入者安全。

### 5.7 Managed Runtime（v0.7.8+）

```powershell
zen runtime list
zen runtime source-policy
zen runtime bootstrap <node|python> --download-source <url> --checksum <sha256>
zen runtime cache list
zen runtime cache inspect <cache-key>
zen runtime cache verify <cache-key>
zen runtime cache prune              # 生成清理提案（无副作用）
zen runtime cache cleanup --apply    # 显式应用清理（有副作用）
```

### 5.8 依赖准备（v0.7.9+）

```powershell
zen dependency inspect <source>
zen dependency prepare <source>     # 生成提案，默认不执行包管理器
zen dependency review <proposal-id>
zen dependency run <proposal-id>    # 默认禁用，记录 disabled-run evidence
```

### 5.9 内存库召回与质检 (v0.8.0 - v0.8.5+)

#### 内存质检命令

```powershell
zen memory recall --verbose-breakdown          # 显式检索调试并展示评分组件拆分
zen memory importance list                     # 展示待审批/已提交的重要性标签
zen memory importance commit <tag_id>          # 提交并生效标签
zen memory importance override <tag_id> --boost <value> # 手动重写 boost 权重
zen memory quality                             # 拉取 advisory 级别的内存库质量指标
```

- **检索机制**：使用 SQLite FTS5 进行全文索引，遇到 FTS 不可用的查询自动降级为关键字检索（`keyword_fallback`）。
- **重要性权重**：通过标记可以为记忆分配 Boost 权重：`ExplicitUserEdict = 8`，`RepeatedToolFailure = 6`，`StableWorkspaceDecision = 4`。
- **质检分析指标**：`paraphrase_miss_proxy_rate`（同义转换丢失率估算）与 `vector_candidate_readiness`（向量候选就绪度）作为手动调整策略的咨询指标。

### 5.10 上下文缩减与 SLO 监控 (v0.10.0 - v0.10.5+)

#### 缩减调试诊断

```powershell
zen diagnostics reduction-metrics              # 查看缩减指标统计（llm_breaker_open 等）
zen diagnostics canary-promotion record        # 记录人工判定的 Canary 评估快照
zen diagnostics canary-promotion list          # 查看历史 persisted 评估列表
```

- **上下文预算**：服务依据 `ContextBudgetPolicy` 管理上下文配额，按照 System 安全、User 最新、Replay Tail、Compaction 投影、Recall 记忆及技能快的优先级顺序进行分段预算截断（Section Trimming）。
- **监控指标**：操作员需监控 `ContextStatsSnapshot` 中的 `utilization_pct`、`pressure_source`、`compaction_disabled` 和 `last_reduction_outcome` 以检测系统瓶颈。
- **LLM 压缩与熔断器**：可选的 LLM 自动压缩（Compaction）和 Autocompact 受 LLM 熔断器状态控制（`closed`、`open`、`half_open`）。熔断器因连续校验失败或超时跳闸时，系统无缝回退至 Deterministic 压缩。

### 5.11 Daily Skills 与有效性反馈（v0.13.3+ / v0.13.4+）

规划面为**只读展示**；命令提示需人工复制到既有操作面执行。

```powershell
zen skills recommend --prompt "review this Rust workspace"
zen skills recommend --prompt "..." --active-skill skill.rust-review
zen skills recommend --json
zen skills recommend --limit 5
zen skills recommend --no-prompt
zen skills explain skill.rust-review
zen skills feedback-summary <name> [--json]
zen skills feedback <name> --helpful|--unhelpful|--needs-review [--json]
```

Chat REPL：`/skill feedback <name> helpful|unhelpful|needs-review`。TUI Skills 详情：`h`/`x`/`n` 预备反馈，Enter 确认，Esc 取消。详见 [v0.13.3](2026-07-12-zen-agent-v0.13.3-daily-skills-operator-guide.md) 与 [v0.13.4](2026-07-13-zen-agent-v0.13.4-effectiveness-operator-guide.md)。

### 5.12 ACP 本地采用与 Registry 边界（v0.15.3）

- 操作旅程：[v0.15 ACP operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md)
- 本地示例：[integrations/acp](../../integrations/acp/README.md)
- 公开 Registry 缺口：[registry readiness](2026-07-20-zen-agent-v0.15-acp-registry-readiness.md)（Missing/Deferred；非 `agent.json`）

回滚：从 Zed `agent_servers` 移除 `zen-agent` 条目并停止/卸载 `zen-agent-acp`。**不**改动 service 数据、CLI、TUI。

---

## 6. 操作原则（所有版本通用）

### 薄客户端边界

| 组件 | 可以做 | 不可以做 |
| --- | --- | --- |
| `zen-agent-service` | 持有 SQLite 真相、执行工具、调度、Provider 调用 | — |
| `zen` | 读 service 快照、提交 operator intent | 扫 PATH、读密钥、本地算 checksum、直接调 Provider/飞书 API |
| `zen-agent-acp` | ACP↔gRPC 桥接、投影 session/Turn/permission | 持有 service 真相、自动启停 service、消费 `ZEN_AGENT_ENDPOINT`、Registry 安装 |

### Readiness vs Check

| 操作 | 副作用 | 用途 |
| --- | --- | --- |
| `zen readiness` / `zen doctor` | 无 | 解释当前就绪状态、原因码、下一步建议 |
| `zen mcp check` / `provider-check` / `channel feishu-check` | 有（显式 operator intent） | 验证真实连通性或启动 |

### 密钥与脱敏

- 配置中只存 **credential ref 名称**（如 `OPENAI_API_KEY`），不存密钥值。
- 所有 evidence 使用 **label / summary**，不暴露敏感绝对路径或密钥原文。
- Zed 示例 `env` 必须为空；不得嵌入密钥或 shell wrapper。

---

## 7. 开发与验证

### 运行测试

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'

# 全量（发布前；由 release owner 决定是否运行）
cargo test -q -j 1

# 按 crate 聚焦
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test managed_runtime_bootstrap_workflow_smoke -q

# v0.15.3 ACP focused（M5 收口常用）
cargo test -p zen-agent-acp --test v0_15_3_boundary_smoke -q
cargo test -p zen-agent-acp --test local_client_config_smoke -q
cargo test -p zen-agent-acp --test compatibility_fixtures_smoke -q
cargo test -p zen-agent-acp --test multi_turn_continuity_smoke -q
```

### 查看 CLI 完整命令树

```powershell
zen --help
zen runtime --help
zen channel --help
zen skills --help
zen scheduler --help
zen stewardship schedule --help
```

---

## 8. 故障排查

### 模型调用了 `native` 等不可见工具名（v0.15.4）

现象：模型把 toolset/前缀（如 `native`）当成工具名调用。旧行为常表现为 `policy rejected tool: native` 且 CLI `category: unknown`。

v0.15.4 起（model 路径）：

1. 在策略之前按本轮可见工具名 gate；未知/不可见名记 `unknown_or_invisible_tool`，写入带可见名列表的 tool_result，并 Continue（每轮最多 2 次可恢复拒绝，含同批）。
2. 第 3 次同轮拒绝 fail-closed；**预算保持 2**（未放宽）。
3. CLI `format_operator_error` 将该类映射为 `category: tool`。
4. 操作员 `tool:` 路径 **不**启用该 gate；`tool:unknown.tool` 仍走 policy fail-closed。
5. **不会**自动把 `native` 改名为 `native.fs.list`。
6. 可恢复拒绝的 tool_result 可含 `suggested_exact_names`（同前缀子集）以及可选 `did_you_mean`（仅当唯一候选时；**仅提示，不执行改名**）。请求级 system note 会明确禁止单独调用 `native` 等前缀。

证据：`docs/plans/v0.15.4/2026-07-22-zen-agent-v0.15.4-implementation-evidence.md`、`docs/plans/v0.15.4/2026-07-22-zen-agent-exact-name-feedback-hardening-evidence.md`。

### Provider 工具名兼容策略（v0.15.5）

`chat_model.tool_name_policy` 未配置时等同于 `auto`：

- `openai_compatible` 和 `anthropic_compatible` 自动使用 `provider_safe_v1`，只改变发给 Provider 的工具名；Registry、授权、审计和执行仍使用原有 canonical 名（例如 `native.fs.list`）。
- `stub` 在 `auto` 下保持 `passthrough`。
- `zen provider status` 显示 `configured_tool_name_policy`、`effective_tool_name_policy`；`zen doctor` 显示策略和 `provider_safe_v1` 算法版本。
- 若真实 Provider 显示 `effective_tool_name_policy: passthrough`，CLI/doctor 会给出兼容性警告。

回滚时，在 profile 的 `chat_model` 中设置 `"tool_name_policy": "passthrough"` 并重启 `zen-agent-service`。该回滚可能重新暴露 Provider 对点号等字符的限制，不会重命名内部工具。

可选 SiliconFlow/Kimi-K2.5 在线 canary 需要操作员显式提供凭据，可能产生费用，不属于离线验收门禁。不得把 API key、Authorization header、工具参数或原始 Provider 响应写入证据。

证据：`docs/plans/v0.15.5/2026-07-22-zen-agent-v0.15.5-provider-tool-wire-name-projection-evidence.md`。

### 模型调用可靠性（v0.15.6）

可靠性策略位于 profile 的 `chat_model.reliability`。未配置时采用安全默认值：同一 Provider 最多 3 次、全路由最多 5 次，退避从 500ms 到 5000ms，在连续 2 次可恢复失败后重建请求级 Provider client。跨 Provider fallback **默认关闭**，仅配置 routes 不会启用它。

```json
{
  "chat_model": {
    "reliability": {
      "transient_recovery_enabled": true,
      "max_attempts_per_provider": 3,
      "max_total_attempts": 5,
      "base_delay_ms": 500,
      "max_delay_ms": 5000,
      "client_rebuild_after_failures": 2,
      "fallback": {
        "enabled": false,
        "routes": []
      }
    }
  }
}
```

修改 `service.json` 后重启 `zen-agent-service` 生效。`timeout_secs` 是一次 Provider 请求的总超时；`stream_idle_timeout_secs` 是收到上一帧/增量后允许的最大静默时间，两者不要混用。模型级 timeout 覆盖 Provider 级 timeout。原有 `prompt_too_long` 单次压缩恢复仍保留并计入统一尝试预算。

正常事件顺序为：

```text
ModelCallStarted
ProviderErrorClassified
[ModelRetryScheduled | ProviderClientRebuilt | ModelFallbackSelected]*
[AssistantTurnCompleted | AssistantTurnInterrupted | AssistantTurnFailed]
TaskStateChanged
```

每轮只有一个 assistant terminal event。诊断仅公开类别、尝试号、剩余预算、延迟、代次、恢复路径、fallback 是否启用及脱敏路由标签；不得记录 URL、API key、Authorization header 或原始 Provider body。CLI 将恢复进度写入 stderr，JSON/stdout 只保留最终结果；TUI 的 terminal 状态保持到下一次提交。

回滚到 v0.15.5 的瞬态失败行为：

```json
{
  "chat_model": {
    "reliability": {
      "transient_recovery_enabled": false,
      "fallback": {
        "enabled": false,
        "routes": []
      }
    }
  }
}
```

重启 service 后生效。该回滚关闭 timeout/network/5xx 的重试、退避、client rebuild 和 fallback，但不关闭既有的 prompt-too-long 压缩恢复。事件与快照字段是可向后兼容的附加字段，**无需数据库回滚**。

可选离线后 canary：保持 fallback false，通过受控代理注入两次可重试失败，核对尝试 1–3、阈值处 client generation rebuild、单一 assistant terminal event 以及 TUI/CLI 可见结果。跨 Provider canary 必须显式设置 `fallback.enabled=true`，同时提供凭据环境变量、操作员批准和费用确认；证据只记录脱敏类别与时间戳。

证据：`docs/plans/v0.15.6/2026-07-22-zen-agent-v0.15.6-model-call-reliability-evidence.md`。

### 连接不到 service / channeld

1. 确认 `zen-agent-service serve` 与 `zen-agent-channeld serve` 进程均在运行。
2. 检查 `.zen-agent/client.json` 的 `service_endpoint`。
3. 确认未通过 `--endpoint` / `ZEN_AGENT_ENDPOINT` 指向错误地址。
4. 可先跑 `zen doctor --continue` 收集只读诊断。

### 端口冲突

修改 `service.json` 的 `bind_address`，或通过 `serve --bind-address 127.0.0.1:50052` 启动，并同步更新 `client.json`。若使用 ACP，同步改 Zed 示例中的 `--endpoint`。

### LLM 压缩故障 / 熔断器异常

1. 查看 `diagnostics reduction-metrics` 中的 `llm_breaker_open_count` 与 `llm_validation_failure_count`。
2. 将 `ContextReductionPolicyOverride.llm` 清空，或手动配置 `tool_llm_summarizer_enabled=false` 以停用 LLM 压缩，降级至确定性 deterministic 压缩策略。
3. 检查 cheap-model 标签对应的 Provider 状态。

### ACP / Zed 桥接失败

| 现象 | 边界/码 | 安全动作 |
| --- | --- | --- |
| Zed 无法拉起 bridge | PATH | 安装/构建 `zen-agent-acp`，核对 Zed 继承的 PATH；查 bridge stderr |
| initialize / prompt 连不上 service | 显式 `--endpoint` | 启动 service 并核对端点 |
| cwd 相对或越权 | `session.working_directory.must_be_absolute` | 打开已授权的绝对路径 workspace |
| Zed 转发 MCP | `acp.session.mcp_servers.unsupported` | 关闭该 agent 的 MCP forwarding |
| 草稿 extra cwd | `acp.session.additional_directories.unsupported` | 移除 `additionalDirectories` |
| 权限无响应 | `acp.permission.timeout` | 重建客户端/服务状态；必要时新开 thread |
| 取消进行中的 Turn | `session/cancel` | 等待终态；原因映射为 ACP client requested cancellation |
| 其他桥/写/服务错误 | ACP logs + bridge stderr | Zed：`dev: open acp logs`；修复后新开 thread |

---

## 9. 当前版本明确不支持 / 未声明（v0.16.0）

当前 Knowledge 限制以 [v0.16.0 known limitations](2026-07-27-zen-agent-v0.16.0-known-limitations.md) 和 [release closure](../architecture/v0.16/v0.16.0/2026-07-27-zen-agent-v0.16.0-release-closure.md) 为准；ACP 历史边界参见 [v0.15 ACP operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md) 与 [registry readiness](2026-07-20-zen-agent-v0.15-acp-registry-readiness.md)。

**Knowledge**

- 仅提供只读 filesystem Retriever；无 Admin、写入、删除、重建、远程、SaaS、向量或 UI 管理面
- 启动、readiness 与 Doctor 不执行主动 backend 探测；仅显式 `zen knowledge check` 执行有界检查
- Knowledge 不替换 Memory，不拥有或迁移 Memory 数据
- v0.16.0 收口为 **conditional**；workspace 全量回归已按操作员决定延期

**ACP / 编辑器**

- 非空 MCP forwarding、`additionalDirectories`
- `session/list` / `load` / `resume` / `close` / `delete`、跨进程恢复
- 请求级 `$/cancel_request`、ACP auth / `authMethods`
- plan / usage / thinking、多模态内容、terminal/fs methods
- 公开 ACP Registry 提交/发布、可分发 binary/npx/uvx、正式图标与 manifest
- 将 Grok / VS Code / Visual Studio / JetBrains 标为 Supported（除文档中的 Experimental/Deferred 外）
- Zed 手工采用在本收口中为 **NOT RUN**（本地配置可用，未做交互式采用证明）
- `cargo test --workspace` 与 workspace Clippy 为 **NOT RUN**（无全仓 PASS 声明）

**平台通用（仍适用）**

- Docker 沙盒环境与远程 Marketplace 安装
- Ruby/Go/Java 等 runtime 类型支持
- 浏览器、语音与视觉输入输出能力
- 自动化 Rollback 执行
- Scheduler：无跨区域协调、无默认开启的计划副作用、无 client 侧租约/fencing 所有权（见 [v0.14.0 known limitations](2026-07-15-zen-agent-v0.14.0-known-limitations.md)）

> 相对 v0.12.2 已知限制：`zen doctor`、Shell Completions、Permission E2E（ACP 一次性 allow/reject）与 ACP 桥本身已交付；勿再按旧版「无 doctor / 无补全」理解当前基线。

---

## 10. 推荐学习路径

1. **第一次使用**：[quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) → 本文 §3–§4（Chat / TUI / Doctor）
2. **Knowledge 配置与检索**：[v0.16.0 Knowledge operator guide](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md)
3. **核心交互界面**：本文 §4 + [v0.12 operator guide](2026-07-07-zen-agent-v0.12-operator-guide.md)
4. **ACP 与 Zed 本地采用**：本文 §4.5 → [integrations/acp](../../integrations/acp/README.md) → [v0.15 ACP operator guide](2026-07-20-zen-agent-v0.15-acp-operator-guide.md)
5. **理解架构与操作原则**：本文 §6 + [ACP bridge design](../architecture/v0.15/2026-07-17-zen-agent-v0.15-acp-protocol-bridge-design.md)
6. **Skills 日常推荐与反馈**：[v0.13.3](2026-07-12-zen-agent-v0.13.3-daily-skills-operator-guide.md) → [v0.13.4](2026-07-13-zen-agent-v0.13.4-effectiveness-operator-guide.md)
7. **Scheduler 无人值守面**：[v0.14.0 scheduler operator guide](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md)
8. **扩展 MCP/注册表**：[v0.7.0 本地生态](2026-05-25-zen-agent-v0.7.0-operator-guide.md) → [v0.9.2 MCP受控扩展](2026-06-24-zen-agent-v0.9.2-operator-guide.md) → [v0.9.3 SSE/PKCE](2026-06-26-zen-agent-v0.9.3-operator-guide.md)
9. **内存库与检索质量治理**：[v0.8.3](2026-06-21-zen-agent-v0.8.3-operator-guide.md) → [v0.8.4](2026-06-22-zen-agent-v0.8.4-operator-guide.md) → [v0.8.5](2026-06-23-zen-agent-v0.8.5-operator-guide.md)
10. **上下文缩减与 SLO 监控**：[v0.10.1](2026-06-28-zen-agent-v0.10.1-operator-guide.md) → [v0.10.3](2026-06-30-zen-agent-v0.10.3-operator-guide.md)
11. **通道集成与流式输出**：[v0.7.6](2026-05-28-zen-agent-v0.7.6-operator-guide.md) → [v0.11.1](2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md) → [v0.11.2](2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md)
12. **Runtime 与依赖治理**：[v0.7.8](2026-06-05-zen-agent-v0.7.8-operator-guide.md) → [v0.7.9](2026-06-06-zen-agent-v0.7.9-operator-guide.md)
