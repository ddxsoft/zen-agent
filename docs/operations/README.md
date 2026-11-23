# Zen Agent 操作指南

> Cargo 工作区版本为 **0.20.0-alpha.1**，当前开发基线为 **v0.24.0**。`formal_release: false`，`release_ready: false`。
> [项目定位](../../README.md#开发定位) · [v0.24 阶段验收与平台边界](../plans/v0.24.0/README.md)
>
> 基础终端操作沿用 **[v0.19.2 操作指南](2026-09-06-zen-agent-v0.19.2-operator-guide.md)**；新增能力按下列专题文档核对实际配置与验收状态。功能计划编号不代表发行版本。

v0.19.2 已实现：Chat-first Next TUI、13 根规范 CLI、全局上下文规划、有界 frontier、identity-first 混合召回、provider 校准、typed Context Evidence V2，以及 **default-off** 的 semantic fold canary。正式发布、tag、签名与 serialized controller G0–G5 资格均未声明。

---

## 1. 文档导航

| 类型 | 文档 | 说明 |
| --- | --- | --- |
| v0.22.3 检索、历史与反馈 | [操作指南](2026-10-29-zen-agent-v0.22.3-retrieval-guide.md) / [M3-T5实测](../plans/v0.22.3/2026-10-31-zen-agent-v0.22.3-m3-t5-validation-notes.md) | 新profile演练与运维文档已交付；三个独立开关、工作区门禁、重建、回读、反馈保留及备份回退；整版仍未验收通过 |
| v0.22.2 文档交付 | [操作指南](2026-10-28-zen-agent-v0.22.2-document-delivery-guide.md) / [版本入口](../plans/v0.22.2/README.md) | 默认关闭；固定引擎/一次审批/PDF 全页预览/本人下载/恢复已验收，12/12 完成 |
| 通用手机接入与输出 | [R3 交接](../acceptance/yunqi-v1.0-r3-handoff.md) / [v0.22.2 当前源码基线](../architecture/v0.22/v0.22.2/2026-10-28-zen-agent-v0.22.2-document-delivery-design.md#2-实际起点与复用边界) | R3 后已有认证/受校验输出增量；真实 IdP/设备/付费模型资格仍独立核验 |
| v0.22.1 网络/知识工具 | [web and knowledge guide](2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md) | 四工具配置/审批/预算/停用；核心/产品/真实Tavily三项通过，18/18开发结项；原Windows符号链接断言权限缺口单列 |
| **当前操作手册** | [v0.19.2 operator guide](2026-09-06-zen-agent-v0.19.2-operator-guide.md) | 按已实现代码整理的完整操作说明 |
| 快速上手 | [local-self-host-quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md) | 最短安装启动；命令面以 v0.19.2 指南为准 |
| 安装与配置原理 | [install-configuration-and-usage-guide](2026-05-05-zen-agent-install-configuration-and-usage-guide.md) | Profile、`service.json`、优先级 |
| 终端分屏 | [wezterm-split-pane-tui-guide](2026-06-22-zen-agent-wezterm-split-pane-tui-guide.md) | WezTerm 分屏跑 TUI + CLI |
| CLI 迁移 | [v0.18.4 command migration](2026-08-11-zen-agent-v0.18.4-command-migration-guide.md) | 历史根命令 → 现行 13 根规范面 |
| TUI 迁移 | [v0.18.4 M2 TUI migration](2026-08-11-zen-agent-v0.18.4-m2-tui-migration-guide.md) | 退休命令、四二进制集合 |
| Skills | [v0.17.0 governed skills](2026-07-31-zen-agent-v0.17.0-governed-skills-operator-guide.md) | 预览 / 确认 / attach；把旧 `zen skills` 换成 `zen skill catalog` |
| Knowledge | [v0.16.0 Knowledge](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md) | filesystem Retriever、list/inspect/check/search |
| ACP | [v0.15 ACP](2026-07-20-zen-agent-v0.15-acp-operator-guide.md) | Zed 本地 custom agent |
| ACP early-ack | [v0.17.1 note](2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md) | `prebuffer_overflow` |
| 本地集成 | [integrations/acp](../../integrations/acp/README.md) | 可复制 Zed 示例 |
| Scheduler | [v0.14.0](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md) | service-owned 无人值守队列 |
| 兼容矩阵 | [hermes-compatibility-matrix](2026-05-05-zen-agent-hermes-compatibility-matrix.md) | 历史入口退休边界 |

### 按版本查阅

| 版本 | 主题 | 文档 |
| --- | --- | --- |
| v0.22.3 | 记忆检索、历史原文与知识反馈；M3-T5文档/演练完成，回答质量与剩余检索缺口未验收 | [操作指南](2026-10-29-zen-agent-v0.22.3-retrieval-guide.md) / [开发状态](../plans/v0.22.3/README.md) |
| v0.22.2 | 文档写作与 PDF 交付，12/12 完成；Windows 实机三项验收通过 | [操作指南](2026-10-28-zen-agent-v0.22.2-document-delivery-guide.md) / [验收入口](../plans/v0.22.2/README.md) |
| v0.22.1 | 网络检索与知识调用，18/18完成，Tavily公网资格通过 | [使用指南](2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md) / [进度与验证](../plans/v0.22.1/README.md) |
| **v0.19.2** | 召回合并、校准、Evidence V2、semantic fold canary、操作手册 | [operator guide](2026-09-06-zen-agent-v0.19.2-operator-guide.md) / [semantic fold canary](2026-09-03-zen-agent-v0.19.2-semantic-fold-canary-guide.md) / [context evidence v2](2026-09-02-zen-agent-v0.19.2-context-evidence-v2-reference.md) / [M6 evidence](../plans/v0.19.2/2026-09-04-zen-agent-v0.19.2-m6-implementation-evidence.md) / [milestones](../architecture/v0.19/v0.19.2/2026-08-30-zen-agent-v0.19.2-development-milestones.md) |
| v0.19.1 | 确定性有界 frontier（开发默认 bounded） | [operator guide](2026-08-29-zen-agent-v0.19.1-frontier-operator-guide.md) / [known limitations](2026-08-29-zen-agent-v0.19.1-known-limitations.md) / [rollback](2026-08-29-zen-agent-v0.19.1-rollback-boundary.md) |
| v0.19.0 | 全局上下文规划（Planned 开发默认） | [operator guide](2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md) / [known limitations](2026-08-25-zen-agent-v0.19.0-known-limitations.md) / [rollback](2026-08-25-zen-agent-v0.19.0-rollback-boundary.md) |
| v0.18.4 | Qualification-closed；Chat-first omitted-ui；13 根 CLI | [operator guide](2026-08-12-zen-agent-v0.18.4-operator-guide.md) / [migration](2026-08-12-zen-agent-v0.18.4-migration-guide.md) / [command migration](2026-08-11-zen-agent-v0.18.4-command-migration-guide.md) / [known limitations](2026-08-12-zen-agent-v0.18.4-known-limitations.md) / [rollback](2026-08-12-zen-agent-v0.18.4-rollback-boundary.md) |
| v0.18.3 | Unified CLI + Chat-first TTY default | [operator guide](2026-08-11-zen-agent-v0.18.3-operator-guide.md) / [release closure](../architecture/v0.18/v0.18.3/2026-08-11-zen-agent-v0.18.3-release-closure.md) |
| v0.18.2 / v0.18.1 | Next TUI preview | [v0.18.2 preview](2026-08-09-zen-agent-v0.18.2-tui-preview-guide.md) / [v0.18.1 preview](2026-08-08-zen-agent-v0.18.1-tui-preview-guide.md) |
| v0.17.1 | ACP SubmitPrompt early-ack | [operator note](2026-08-07-zen-agent-v0.17.1-acp-early-ack-operator-note.md) |
| v0.17.0 | 受治理 Skill 发现与 session attachment | [operator guide](2026-07-31-zen-agent-v0.17.0-governed-skills-operator-guide.md) |
| v0.16.0 | 可插拔只读 Knowledge | [operator guide](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md) |
| v0.15.x | ACP 桥、权限、取消、可靠性 | [v0.15 ACP](2026-07-20-zen-agent-v0.15-acp-operator-guide.md) |
| v0.14.0 | Scheduler 运行时 | [operator guide](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md) |
| v0.13.4 / v0.13.3 | Skills 有效性与 Daily 推荐 | [v0.13.4](2026-07-13-zen-agent-v0.13.4-effectiveness-operator-guide.md) / [v0.13.3](2026-07-12-zen-agent-v0.13.3-daily-skills-operator-guide.md) |
| v0.12.x | Chat、Doctor、Completions、`zen call` | [v0.12](2026-07-07-zen-agent-v0.12-operator-guide.md)（根命令已迁到 v0.18.4 规范面） |
| v0.11.x | channeld、流式 egress、飞书 | [v0.11.1](2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md) / [v0.11.2](2026-07-07-zen-agent-v0.11.2-streaming-egress-operator-guide.md) |
| v0.10.x | 上下文缩减、Canary、SLO | [v0.10.0](2026-06-27-zen-agent-v0.10.0-operator-guide.md) |
| v0.9.x | MCP SSE / PKCE / 受控扩展 | [v0.9.3](2026-06-26-zen-agent-v0.9.3-operator-guide.md) / [v0.9.2](2026-06-24-zen-agent-v0.9.2-operator-guide.md) |
| v0.8.x | 内存召回、压缩、校准前身 | [v0.8.5](2026-06-23-zen-agent-v0.8.5-operator-guide.md) |
| v0.7.x | 本地生态、Runtime、飞书试点 | 见 `docs/operations/*v0.7*-operator-guide.md` |
| 更早 | v0.6 / v0.5 / v0.3 | 见同目录历史 operator guide |

阅读 v0.17 及更早文档时，把 `zen status`、`zen doctor`、`zen skills`、`zen memory` 等根命令替换为现行规范面，见下一节。

---

## 2. 最短启动路径

### 前置

- 已安装 Rust toolchain（`rust-toolchain.toml`）
- 在 workspace 根目录执行
- 基础终端使用为单用户 workspace-local self-host；固定文档导出另需受信 Docker 配置，见本版专题指南；不声明 systemd / 多租户资格

### 构建与初始化

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo build --release

.\target\release\zen-agent-service.exe init-profile
.\target\release\zen-agent-service.exe serve
```

需要飞书 / Email 时再启动 `.\target\release\zen-agent-channeld.exe serve`。

四二进制允许名单：`zen-agent-service`、`zen`、`zen-agent-acp`、`zen-agent-channeld`。不要发布 `zen-agent-cli` 或独立 TUI 二进制。

默认 profile：`.zen-agent/service.json`、`client.json`、`state.sqlite3`、`skills/`。配置只写 `api_key_env` 这类凭据引用，不写密钥。

### 配置优先级

- Service：命令行 → 环境变量 → `service.json` → 默认值
- `zen`：`--endpoint` → `ZEN_AGENT_ENDPOINT` → `client.json` → `http://127.0.0.1:50051`
- ACP：**只**接受显式 `--endpoint`，不消费 `ZEN_AGENT_ENDPOINT`

### 验证

```powershell
zen ops status
zen ops doctor
zen ops doctor --continue --json
zen
```

Doctor 只读。退出码：`0` 健康/仅警告，`1` 普通失败，`2` 服务不可达或超时。

---

## 3. 日常交互

TTY 下 `zen` 与 `zen chat` 进入 Next TUI。`zen chat --plain` 进入纯文本 REPL。Ask / 管道走 `zen ask`。

```powershell
zen
zen chat
zen chat --plain
zen ask --message "summarize the current task"
Get-Content .\prompt.txt | zen ask
Get-Content .\lines.txt | zen ask --each-line
```

TUI：`Ctrl+K` 命令面板，`F1` 帮助，`Ctrl+C` 取消/清空，`Ctrl+Q` 退出。Work views：Status、Tasks、Skills、MCP、Channels、Diagnostics。

REPL slash：`/quit` `/status` `/session` `/new` `/cancel` `/approve` `/deny` `/skills`，以及 `/skill preview|confirm|reject|explain|recommend|feedback`。**预览不是挂载**；`--skill` 仅本轮。

输出：`--output human|plain|json|jsonl|quiet`。隐藏 `--json` 等价 `--output json`。调试：`zen call --method HealthControl.Check --params '{}'`。补全：`zen completions powershell`。

完整入口矩阵、键位与 slash 列表见 [v0.19.2 操作指南 §4](2026-09-06-zen-agent-v0.19.2-operator-guide.md#4-默认入口与交互)。

---

## 4. 规范命令速查

现行 13 根：`chat` `ask` `session` `task` `skill` `mcp` `channel` `knowledge` `scheduler` `ops` `config` `call` `completions`。

```powershell
zen session create
zen session resume <session_id>
zen session skills status --session-id <uuid>

zen task list --json
zen task inspect <task_id>

zen skill catalog recommend --prompt "review this Rust workspace"
zen skill catalog feedback <name> --helpful

zen knowledge list
zen knowledge check workspace-docs
zen knowledge search "rollback" --backend workspace-docs

zen mcp list
zen mcp check <server-id>
zen config provider status
zen config provider check

zen scheduler status
zen ops stewardship schedule list

zen channel list
zen channel delivery-tick

zen ops memory recall --workspace-id <id> --query "..." --verbose-breakdown
zen ops diagnostics reduction-metrics --workspace-id <id>
zen ops approval approve <id>
```

| 已移除根命令 | 现行 |
| --- | --- |
| `zen status` / `doctor` / `readiness` | `zen ops status` / `ops doctor` / `ops readiness` |
| `zen tasks` / `inspect-task` | `zen task list` / `task inspect` |
| `zen start-session` / `prompt` | `zen session create` / `zen ask` |
| `zen skills` / `session-skills` | `zen skill catalog` / `zen session skills` |
| `zen memory` / `diagnostics` | `zen ops memory` / `zen ops diagnostics` |
| `zen provider-check` / `runtime` | `zen config provider check` / `zen config runtime` |
| `zen stewardship` | `zen ops stewardship` |

完整对照：[command migration](2026-08-11-zen-agent-v0.18.4-command-migration-guide.md)。功能域细节：[v0.19.2 §6](2026-09-06-zen-agent-v0.19.2-operator-guide.md#6-功能域操作)。

---

## 5. v0.19 运行时控制（摘要）

| 能力 | 默认 | 回滚 |
| --- | --- | --- |
| 上下文规划 | Planned（planner + pipeline） | 两个 workspace override 设为 false → Legacy |
| Frontier | 开发默认 bounded | kill-switch → 全 runtime legacy；不关 final guard |
| 校准 | release-default；不可降低 raw estimate | `calibration_rollout.kill_switch` |
| Semantic fold | **关闭** | `semantic_fold.kill_switch=true` 或移出 allowlist |
| Final guard | 每个 provider 尝试一次，强制 | **无关闭开关** |

Evidence V2 为加法投影；畸形时回落旧平面字段。诊断不得包含 prompt、密钥、工具参数或 provider body。专题：

- [v0.19.0 planning](2026-08-25-zen-agent-v0.19.0-context-planning-operator-guide.md)
- [v0.19.1 frontier](2026-08-29-zen-agent-v0.19.1-frontier-operator-guide.md)
- [evidence v2](2026-09-02-zen-agent-v0.19.2-context-evidence-v2-reference.md)
- [semantic fold canary](2026-09-03-zen-agent-v0.19.2-semantic-fold-canary-guide.md)

---

## 6. ACP / Zed 最短路径

1. 启动并验证 `zen-agent-service`。
2. 把 `zen-agent-acp` 放到 Zed 继承的 PATH。
3. 复制 [`integrations/acp/zed.external-agent.example.json`](../../integrations/acp/zed.external-agent.example.json) 的 `agent_servers.zen-agent`。
4. 在已授权绝对路径 workspace 开 thread；关闭该 agent 的 MCP forwarding。

```text
zen-agent-acp --endpoint http://127.0.0.1:50051
```

Zed custom agent 是配置目标，不是认证。不支持 `session/list|load|resume`、跨进程恢复、非空 `mcpServers`。

---

## 7. 操作原则

| 组件 | 可以 | 不可以 |
| --- | --- | --- |
| `zen-agent-service` | SQLite 真相、工具、调度、Provider | — |
| `zen` | 读快照、提交 intent | 扫 PATH、读密钥、直连 Provider / 飞书 |
| `zen-agent-acp` | ACP↔gRPC 桥 | 自动启停 service、消费 `ZEN_AGENT_ENDPOINT` |

只读：`ops readiness` / `ops doctor`。有副作用：`mcp check`、`config provider check`、`channel feishu-check`、`knowledge check`。

---

## 8. 开发验证

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'

cargo test -p zen-agent-app -q
zen --help
zen ops --help
zen skill catalog --help
```

全量 `cargo test -q -j 1` 由 release owner 决定，不构成本文档的发布声明。

---

## 9. 当前不支持 / 未声明

- 正式发布、tag、签名、上传；serialized controller 资格 PASS
- 实际 provider tokenization 安全证明
- 生产全开 semantic fold
- Knowledge 写入 / 远程 / 向量管理面
- ACP Registry 提交、多模态、跨进程 session 恢复
- 任意 Docker 工作负载的全面产品资格（本版只验收固定文档引擎）、远程 Marketplace、浏览器 / 语音 / 视觉
- 自动化 Rollback 执行

排障步骤见 [v0.19.2 操作指南 §8](2026-09-06-zen-agent-v0.19.2-operator-guide.md#8-故障排查)。

---

## 10. 推荐学习路径

1. [v0.19.2 操作指南](2026-09-06-zen-agent-v0.19.2-operator-guide.md) §3–§5
2. Knowledge → Skills → ACP
3. 上下文规划 → Frontier → Evidence V2（不要默认打开 fold）
4. Scheduler / MCP / 通道按需阅读对应版本专题
