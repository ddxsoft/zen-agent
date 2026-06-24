# Zen Agent 操作指南

> 当前产品版本：**v0.7.9**（Runtime & Ecosystem Completion With Source Policy）  
> 最后更新：2026-06-06

本文档是 `docs/operations/` 的**统一入口**，汇总安装、日常使用、各功能域操作与版本文档索引。详细边界以各版本 operator guide / known limitations 为准。

---

## 1. 文档导航

| 类型 | 文档 | 说明 |
| --- | --- | --- |
| 快速上手 | [local-self-host-quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) | 最短安装启动路径 |
| 终端分屏 | [wezterm-split-pane-tui-guide](2026-06-22-zen-agent-wezterm-split-pane-tui-guide.md) | WezTerm 分屏跑 TUI + CLI 监控 |
| 安装与配置 | [install-configuration-and-usage-guide](2026-05-05-zen-agent-install-configuration-and-usage-guide.md) | Profile、service.json、优先级（基础版 v0.3 撰写，原理仍适用） |
| 当前版本操作 | [v0.7.9-operator-guide](2026-06-06-zen-agent-v0.7.9-operator-guide.md) | Runtime source policy、依赖准备、缓存生命周期 |
| 当前版本限制 | [v0.7.9-known-limitations](2026-06-06-zen-agent-v0.7.9-known-limitations.md) | 明确不做的事项 |
| 兼容矩阵 | [hermes-compatibility-matrix](2026-05-05-zen-agent-hermes-compatibility-matrix.md) | 历史入口退休与兼容边界 |

### 按版本查阅 operator guide

| 版本 | 主题 | 文档 |
| --- | --- | --- |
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

### 构建

```powershell
cargo build --release
```

产物（Windows 带 `.exe`）：

| 二进制 | 用途 |
| --- | --- |
| `target/release/zen-agent-service` | gRPC 控制面服务（唯一真相源） |
| `target/release/zen` | 推荐 CLI 短命令 |
| `target/release/zen-agent-cli` | CLI 兼容别名 |
| `target/release/zen-agent-tui` | 终端 UI 薄客户端 |

### 初始化 Profile

```powershell
.\target\release\zen-agent-service.exe init-profile
```

默认在 workspace 根目录创建 `.zen-agent/`：

```
.zen-agent/
├── service.json      # 服务配置
├── client.json       # CLI/TUI 端点
├── state.sqlite3     # 状态库
└── skills/           # Profile 级 skill
```

Skill 发现顺序：`.zen-agent/skills/*.json` → `<workspace>/skills/*.json`（workspace 覆盖 profile）。

### 配置优先级

**Service 侧**：命令行参数 → 环境变量 → `service.json` → 默认值

**CLI/TUI 侧**：`--endpoint` → `ZEN_AGENT_ENDPOINT` → `client.json` → `http://127.0.0.1:50051`

共享 profile 目录：

```powershell
# Service
zen-agent-service serve --profile-dir .zen-agent

# CLI / TUI
zen --profile-dir .zen-agent status
zen-agent-tui --profile-dir .zen-agent --view status
```

---

## 3. 启动与验证

### 启动服务

```powershell
# 使用 stub provider（无需 API key）
.\target\release\zen-agent-service.exe serve

# 使用真实模型：编辑 service.json 将 chat_model.provider 设为 openai-compatible
$env:OPENAI_API_KEY = "your-key"
.\target\release\zen-agent-service.exe serve
```

覆盖监听地址：

```powershell
zen-agent-service serve --bind-address 127.0.0.1:50052
# 同步更新 client.json 的 service_endpoint
```

### 验证状态

```powershell
zen status
zen-agent-tui --view status
```

期望看到 `status: SERVING` 及支持的 RPC 列表。

---

## 4. 核心日常操作

### 4.1 流式会话工作流

```powershell
zen start-session
zen prompt <session-id> "hello" --stream
zen watch-events <session-id>
zen transcript <session-id>
zen inspect-session <session-id>
```

附加 skill：

```powershell
zen prompt <session-id> "summarize repo" --skill skill.workspace-research --stream
```

### 4.2 Provider 与模型

```powershell
zen provider-status
zen provider-profiles
zen models
zen switch-model <model>
zen switch-provider-profile <profile-name>
zen provider-check              # 显式连通性检查（有副作用）
```

### 4.3 审批与安全

```powershell
zen prompt <session-id> 'tool:native.shell.run {"command":"echo hello"}'
zen inspect-session <session-id>    # 查看 approval id、sandbox、budget、risk
zen approve <approval-id> --note "approved" --remember
zen deny <approval-id> --note "not safe"
zen remembered-approvals
zen revoke-remembered-approval <id>
```

### 4.4 任务与会话控制

```powershell
zen tasks
zen task <task-id>
zen inspect-task <task-id>
zen interrupt-session <session-id>
zen resume-session <session-id>
zen cancel-task <task-id> --note "operator canceled"
zen watch-task <task-id>
```

### 4.5 扩展与兼容

```powershell
zen extensions
zen compatibility
zen readiness --json              # 无副作用就绪诊断
```

### 4.6 TUI 视图

```powershell
zen-agent-tui --view status
zen-agent-tui --view tasks
zen-agent-tui --view session --session-id <id>
zen-agent-tui --view task --task-id <id>
zen-agent-tui --view chat --session-id <id>
zen-agent-tui --view channel-review
zen-agent-tui --view aggregated-diagnostics
zen-agent-tui --view memory-evidence --workspace-id <id>
```

---

## 5. 功能域操作速查

> CLI 推荐用 `zen`；下文示例使用 `zen`，与 `zen-agent-cli` 等价。  
> **原则**：CLI/TUI 只渲染 service-owned 快照或提交 operator intent，不直接读 SQLite、不扫 PATH、不持有密钥。

### 5.1 本地生态系统（v0.7.0+）

```powershell
zen readiness --json
zen mcp list
zen mcp inspect <name>
zen mcp check <name>              # 显式启动 stdio 验证（有副作用）
zen mcp enable|disable <name> --reason "..."

zen executable-source inspect <source-kind> <id>
zen executable-source degrade|recover|disable|enable <source-kind> <id> --reason "..."
zen executable-source rollback-evidence <source-kind> <id> --reason "..."
```

详见 [v0.7.0-operator-guide](2026-05-25-zen-agent-v0.7.0-operator-guide.md)。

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

详见 [v0.7.2-operator-guide](2026-05-26-zen-agent-v0.7.2-operator-guide.md)。

### 5.3 任务图与委托（v0.7.3+）

```powershell
zen task-graph list
zen task-graph inspect <graph-id>
zen task-graph plan <session-id> ...
zen task-graph cancel-child|cancel <id>
zen task-graph resume-parent <graph-id>
```

详见 [v0.7.3-operator-guide](2026-05-26-zen-agent-v0.7.3-operator-guide.md)。

### 5.4 定时调度（v0.7.4+）

```powershell
zen stewardship schedule preview ...
zen stewardship schedule approve|reject <id>
zen stewardship schedule activate|pause|resume|cancel <id>
zen stewardship schedule list
zen stewardship schedule upcoming
zen stewardship scheduled-automation ...
```

详见 [v0.7.4-operator-guide](2026-05-27-zen-agent-v0.7.4-operator-guide.md)。

### 5.5 Provider Profile（v0.7.5+）

```powershell
zen provider-profiles
zen provider-check [profile-name]
zen switch-provider-profile <name>
```

详见 [v0.7.5-operator-guide](2026-05-28-zen-agent-v0.7.5-operator-guide.md)。

### 5.6 飞书频道（v0.7.6+）

```powershell
zen channel list
zen channel feishu-check
zen channel transport-test ...
zen channel bindings ...
zen channel approve|reject|rebind ...
zen channel delivery ...
zen channel delivery-tick
```

详见 [v0.7.6-operator-guide](2026-05-28-zen-agent-v0.7.6-operator-guide.md)。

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

**约束**：

- `readiness` / `runtime list` 无副作用，不下载
- `bootstrap` 是唯一可下载 runtime 归档的路径，须通过 source policy 与 checksum
- 默认 `auto_download_fallback = false`

详见 [v0.7.8-operator-guide](2026-06-05-zen-agent-v0.7.8-operator-guide.md)。

### 5.8 依赖准备（v0.7.9+）

```powershell
zen dependency inspect <source>
zen dependency prepare <source>     # 生成提案，默认不执行包管理器
zen dependency review <proposal-id>
zen dependency run <proposal-id>    # 默认禁用，记录 disabled-run evidence
```

详见 [v0.7.9-operator-guide](2026-06-06-zen-agent-v0.7.9-operator-guide.md)。

### 5.9 自治与 Stewardship（v0.5+）

```powershell
zen stewardship goal ...
zen stewardship follow-up ...
zen stewardship trigger ...
zen stewardship memory ...
zen autonomy ...
zen memory-evidence <workspace-id> --goal-id <id>
```

详见 [v0.5-operator-guide](2026-05-14-zen-agent-v0.5-operator-guide.md)、[v0.5.3-operator-guide](2026-05-18-zen-agent-v0.5.3-operator-guide.md)。

### 5.10 技能包与生命周期（v0.4–v0.5.4）

```powershell
zen skill-packages ...
zen skill-candidates ...
zen skill-lifecycle ...
zen learning-intents ...
zen profile ...
```

---

## 6. 操作原则（所有版本通用）

### 薄客户端边界

| 组件 | 可以做 | 不可以做 |
| --- | --- | --- |
| `zen-agent-service` | 持有 SQLite 真相、执行工具、调度、Provider 调用 | — |
| `zen` / `zen-agent-tui` | 读 service 快照、提交 operator intent | 扫 PATH、读密钥、本地算 checksum、直接调 Provider/飞书 API |

### Readiness vs Check

| 操作 | 副作用 | 用途 |
| --- | --- | --- |
| `zen readiness` | 无 | 解释当前就绪状态、原因码、下一步建议 |
| `zen mcp check` / `provider-check` / `channel feishu-check` | 有（显式 operator intent） | 验证真实连通性或启动 |

### 密钥与脱敏

- 配置中只存 **credential ref 名称**（如 `OPENAI_API_KEY`），不存密钥值
- 所有 evidence 使用 **label / summary**，不暴露敏感绝对路径或密钥原文

### 工具调用约定

- 正式路径：`tool:native.echo {"text":"..."}`、`tool:native.fs.write {...}` 等
- 已退休：`tool:echo`、历史 Python 入口（`cli.py`、`ui-tui/` 等）

---

## 7. 开发与验证

### 运行测试

```powershell
# 全量（发布前）
cargo test -q -j 1

# 按 crate 聚焦
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-app --test managed_runtime_bootstrap_workflow_smoke -q
```

各版本 release validation notes 见 `docs/operations/*-release-validation-notes.md`。

### 查看 CLI 完整命令树

```powershell
zen --help
zen runtime --help
zen channel --help
zen stewardship schedule --help
```

---

## 8. 故障排查

### 连接不到 service

1. 确认 `zen-agent-service serve` 进程在运行
2. 检查 `.zen-agent/client.json` 的 `service_endpoint`
3. 确认未通过 `--endpoint` / `ZEN_AGENT_ENDPOINT` 指向错误地址

### 端口冲突

修改 `service.json` 的 `bind_address`，或 `serve --bind-address 127.0.0.1:50052`，并同步 `client.json`。

### Readiness 显示 hidden / degraded

1. 运行 `zen readiness --json` 查看 reason code
2. 检查 trust、credential ref、sandbox、runtime、manifest 证据
3. 对需要 live 验证的场景，使用对应的 `check` 命令（非 readiness）

### Runtime 未就绪

1. `zen runtime list` 查看 resolution state 与 reason code
2. 企业/离线环境：配置 manual path，而非依赖自动下载
3. 需要下载时：`zen runtime bootstrap` + source policy + checksum

### 客户端视图不完整

信任 service-owned 快照；**不要**从 CLI/TUI 直接读 `.zen-agent/`、SQLite 或 `SKILL.md`。

---

## 9. 当前版本明确不支持（v0.7.9）

摘自 [known-limitations](2026-06-06-zen-agent-v0.7.9-known-limitations.md)：

- 默认 runtime 自动下载、包管理器自动安装
- Docker 沙箱、MCP OAuth、远程 marketplace 安装
- Ruby/Go/Java runtime kinds
- Provider cost 默认计入 budget
- CLI/TUI 本地 runtime/dependency/cache 真相
- Git 变更、浏览器/语音/视觉能力
- 自动 rollback 执行

---

## 10. 推荐学习路径

1. **第一次使用**：[quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) → 本节 §3–§4
2. **理解架构原则**：本节 §6 + [v0.3-operator-guide](2026-05-07-zen-agent-v0.3-operator-guide.md) 的诊断章节
3. **扩展 MCP/技能**： [v0.7.0](2026-05-25-zen-agent-v0.7.0-operator-guide.md) → [v0.7.2 registry](2026-05-26-zen-agent-v0.7.2-operator-guide.md)
4. **生产 Provider**： [v0.7.5](2026-05-28-zen-agent-v0.7.5-operator-guide.md) → [v0.7.7](2026-06-04-zen-agent-v0.7.7-operator-guide.md)
5. **Runtime 治理**： [v0.7.8](2026-06-05-zen-agent-v0.7.8-operator-guide.md) → [v0.7.9](2026-06-06-zen-agent-v0.7.9-operator-guide.md)
6. **频道集成**： [v0.7.6](2026-05-28-zen-agent-v0.7.6-operator-guide.md)
