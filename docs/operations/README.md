# Zen Agent 操作指南

> 当前产品版本：**v0.12.3**（Doctor, Permission E2E, Shell Completions, And Docs Consolidation）
> 最后更新：2026-07-13

本文档是 `docs/operations/` 的**统一入口**，汇总安装、日常使用、各功能域操作与版本文档索引。v0.12 累积操作流程以统一 operator guide 为入口；详细历史边界仍以各子版本 operator guide / known limitations 为准。

---

## 1. 文档导航

| 类型 | 文档 | 说明 |
| --- | --- | --- |
| 快速上手 | [local-self-host-quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) | 最短安装启动路径 |
| 终端分屏 | [wezterm-split-pane-tui-guide](2026-06-22-zen-agent-wezterm-split-pane-tui-guide.md) | WezTerm 分屏跑 TUI + CLI 监控 |
| 安装与配置 | [install-configuration-and-usage-guide](2026-05-05-zen-agent-install-configuration-and-usage-guide.md) | Profile、service.json、优先级（原理仍适用） |
| 当前 v0.12 操作 | [v0.12-operator-guide](2026-07-07-zen-agent-v0.12-operator-guide.md) | CLI/TUI、Chat、Doctor、补全与排障统一入口 |
| 当前里程碑 | [v0.12.3 development milestones](../architecture/v0.12/v0.12.3/2026-07-07-zen-agent-v0.12.3-development-milestones.md) | v0.12.3 M1-M5 范围与门禁 |`n| M5 收尾证据 | [release validation notes](2026-07-07-zen-agent-v0.12-release-validation-notes.md) / [known limitations](2026-07-07-zen-agent-v0.12-known-limitations.md) / [rollback boundary](2026-07-07-zen-agent-v0.12-rollback-boundary.md) | focused closure complete; serialized gate operator-deferred; not release-ready |
| 兼容矩阵 | [hermes-compatibility-matrix](2026-05-05-zen-agent-hermes-compatibility-matrix.md) | 历史入口退休与兼容边界 |

### 按版本查阅 operator guide

| 版本 | 主题 | 文档 |
| --- | --- | --- |
| v0.12.2 | Zen Chat REPL、Non-TTY 回退与发布闭环 | [operator-guide](2026-07-10-zen-agent-v0.12.2-chat-operator-guide.md) |
| v0.12 mainline | CLI/TUI、Chat、Doctor、Shell Completions 与统一排障 | [unified operator guide](2026-07-07-zen-agent-v0.12-operator-guide.md) |
| v0.12.3 | Doctor、Permission E2E、Shell Completions、Docs Consolidation | [design and milestones](../architecture/v0.12/v0.12.3/2026-07-07-zen-agent-v0.12.3-development-milestones.md) |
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

### 构建

```powershell
cargo build --release
```

产物（Windows 带 `.exe`）：

| 二进制 | 用途 |
| --- | --- |
| `target/release/zen-agent-service` | gRPC 控制面服务（唯一真相源，包含任务、存储、LLM、通道状态） |
| `target/release/zen-agent-channeld` | 通道守护进程（负责飞书 Webhook 监听、Email 轮询，作为 gRPC 桥接服务） |
| `target/release/zen` | 推荐 CLI 短命令 |
| `target/release/zen-agent-cli` | CLI 兼容别名 |
| `target/release/zen-agent-tui` | 终端 UI 仪表盘薄客户端 |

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
zen-agent-tui --profile-dir .zen-agent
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

### 验证状态

CLI/TUI 提供了机器可读（JSON）和人眼可读（Text）两种验证路径：

```powershell
# Text 路径验证
zen status

# JSON 路径验证（格式化 pretty JSON 输出至 stdout）
zen status --json

# TUI 界面验证
zen-tui
```

期望看到 `status: SERVING` 及支持的 RPC 列表。

---

## 4. 核心日常交互接口

自 v0.12.x 起，产品重构了操作员交互界面，包含轻量级终端交互、交互式 TUI 仪表盘和 JSON 级只读调试：

### 4.1 终端 Chat 交互 (`zen chat`)
`zen chat` 提供了轻量级的终端 Chat REPL 界面：
- **REPL 交互**：当 stdin 和 stdout 均为 TTY 且无参数时，运行 `zen chat` 开启 `zen> ` REPL。
- **单次交互 (One-shot)**：支持通过 `-m` 或直接传入消息运行单次提问（例如 `zen chat -m "summarize the current session"`）。
- **非 TTY 管道模式**：接收外部管道流输入（例如 `"prompt 1\nprompt 2" | zen chat`），每一非空行作为一个 Prompt 串行提问。
- **支持的 Slash 指令 (在 REPL 中运行)**：
  - `/quit` 或 `/exit`：退出 REPL。
  - `/status`：向 stderr 输出当前会话 ID、激活技能和事件模式的状态摘要。
  - `/session`：向 stderr 打印当前会话 ID。
  - `/new`：开启一个新会话，并将 REPL 切换到该新会话中。
  - `/approve [note]`：批准当前会话中最新的一笔 pending 审批请求。
  - `/deny [note]`：拒绝当前会话中最新的一笔 pending 审批请求。
  - `/skill <name>`：在会话中动态加载/卸载指定技能。

### 4.2 TUI 仪表盘 (`zen-tui`)
`zen-tui` 启动一个完整的终端多面板监控仪表盘。
- 支持的全局快捷键切换面板：
  - `F1`：**Status（状态）面板** —— 显示服务健康、运行时状态。
  - `F2`：**Tasks（任务）面板** —— 任务列表及任务详情叠加层。
  - `F3`：**Chat（会话聊天）面板** —— 提供会话多行编辑、会话浏览与审批的交互。
  - `F4`：**Channels（通道）面板** —— 对飞书和Email进行审批、绑定和状态重置。
  - `F5`：**MCP（生态系统）面板** —— 显示 MCP 授权详情并允许启用/停用操作。
  - `F6`：**Diagnostics（诊断）面板** —— 读取并显示只读的聚合分析指标。
  - `?`：打开帮助覆盖图。
  - `Ctrl+Q`：退出仪表盘。
  - `Esc`：关闭覆盖弹窗或清理本地交互状态。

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

---

## 5. 功能域操作速查

> CLI 推荐用 `zen`；下文示例使用 `zen`，与 `zen-agent-cli` 等价。  
> **原则**：CLI/TUI 只渲染 service-owned 快照或提交 operator intent，不直接读 SQLite、不扫 PATH、不持有密钥。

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

### 5.4 定时调度（v0.7.4+）

```powershell
zen stewardship schedule preview ...
zen stewardship schedule approve|reject <id>
zen stewardship schedule activate|pause|resume|cancel <id>
zen stewardship schedule list
zen stewardship schedule upcoming
zen stewardship scheduled-automation ...
```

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

- 配置中只存 **credential ref 名称**（如 `OPENAI_API_KEY`），不存密钥值。
- 所有 evidence 使用 **label / summary**，不暴露敏感绝对路径或密钥原文。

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

### 查看 CLI 完整命令树

```powershell
zen --help
zen runtime --help
zen channel --help
zen stewardship schedule --help
```

---

## 8. 故障排查

### 连接不到 service / channeld

1. 确认 `zen-agent-service serve` 与 `zen-agent-channeld serve` 进程均在运行。
2. 检查 `.zen-agent/client.json` 的 `service_endpoint`。
3. 确认未通过 `--endpoint` / `ZEN_AGENT_ENDPOINT` 指向错误地址。

### 端口冲突

修改 `service.json` 的 `bind_address`，或通过 `serve --bind-address 127.0.0.1:50052` 启动，并同步更新 `client.json`。

### LLM 压缩故障 / 熔断器异常

1. 查看 `diagnostics reduction-metrics` 中的 `llm_breaker_open_count` 与 `llm_validation_failure_count`。
2. 将 `ContextReductionPolicyOverride.llm` 清空，或手动配置 `tool_llm_summarizer_enabled=false` 以停用 LLM 压缩，降级至确定性 deterministic 压缩策略。
3. 检查 cheap-model 标签对应的 Provider 状态。

---

## 9. 当前版本明确不支持（v0.12.2）

摘自 [known-limitations](2026-07-10-zen-agent-v0.12.2-known-limitations.md)：

- 没有 `zen doctor` 配置完整性诊断。
- 没有 Shell 命令行参数自动补全。
- 没有完整的 Hermes 级 Slash 命令注册表。
- 权限端到端（Permission E2E）机制仍不可用。
- 默认的 Runtime 自动下载与包管理器自动运行。
- Docker 沙盒环境与远程 Marketplace 安装。
- Ruby/Go/Java 等 runtime 类型支持。
- 浏览器、语音与视觉输入输出能力。
- 自动化 Rollback 执行。

---

## 10. 推荐学习路径

1. **第一次使用**：[quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) → 本文 §3–§4 (Chat REPL & TUI)
2. **核心交互界面**：本文 §4 (TUI 交互式仪表盘与 `zen chat` 终端交互)
3. **理解架构与操作原则**：本文 §6 + [v0.3-operator-guide](2026-05-07-zen-agent-v0.3-operator-guide.md) 的诊断章节
4. **扩展 MCP/注册表**：[v0.7.0 本地生态](2026-05-25-zen-agent-v0.7.0-operator-guide.md) → [v0.9.2 MCP受控扩展](2026-06-24-zen-agent-v0.9.2-operator-guide.md) → [v0.9.3 SSE/PKCE](2026-06-26-zen-agent-v0.9.3-operator-guide.md)
5. **内存库与检索质量治理**：[v0.8.3 按需召回](2026-06-21-zen-agent-v0.8.3-operator-guide.md) → [v0.8.4 FTS5检索与权重](2026-06-22-zen-agent-v0.8.4-operator-guide.md) → [v0.8.5 重要性标记与质检](2026-06-23-zen-agent-v0.8.5-operator-guide.md)
6. **上下文缩减与 SLO 监控**：[v0.10.1 缩减 Orchestrator](2026-06-28-zen-agent-v0.10.1-operator-guide.md) → [v0.10.3 压缩 Canary 部署与 SLO](2026-06-30-zen-agent-v0.10.3-operator-guide.md)
7. **通道集成与流式输出**：[v0.7.6 飞书接入](2026-05-28-zen-agent-v0.7.6-operator-guide.md) → [v0.11.1 Channeld 守护进程](2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md) → [v0.11.2 流式输出](2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md)
8. **Runtime 与依赖治理**：[v0.7.8 Managed Runtime](2026-06-05-zen-agent-v0.7.8-operator-guide.md) → [v0.7.9 依赖准备与缓存](2026-06-06-zen-agent-v0.7.9-operator-guide.md)
