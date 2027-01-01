# Zen Agent 操作指南

当前源码版本为 `0.36.0`。请从同一标签构建服务端、CLI 和 ACP。参见 [v0.36.0 发布记录](2027-01-01-zen-agent-v0.36.0-release-closure.md) 与[上下文验收记录](v0.36.0-context-acceptance.md)。

个人版 Workbench 在 `features.session_context_read` 为 `true` 时，可通过经认证的 `GET /api/workbench/v1/sessions/{id}/context` 读取最近一次请求的脱敏统计。没有可靠数据时按未知处理，不沿用上一次成功值。设置环境变量 `ZEN_AGENT_DISABLE_WORKBENCH_SESSION_CONTEXT` 并重启个人版服务即可关闭该入口。团队版不提供此接口。

个人版还支持 Docker 隔离的 stdio MCP 写工具（需配置可写子目录并运行 `zen mcp check <server_id>`）、默认 TLS 与 Origin 绑定的远端 `http`/`sse` MCP 写工具（严格 `Once`-only 审批）、Local Web Workbench 同源静态托管与受控 MCP 运维（`zen workbench open`），以及子智能体 `native.agent.wait` 的 `all_terminal` 终态等待模式。[v0.34.0 发布收尾](2026-12-30-zen-agent-v0.34.0-release-closure.md) · [stdio MCP 写治理](../superpowers/specs/2026-12-23-v0.32.0-mcp-stdio-write-governance-design.md) · [远端 MCP 写治理](../superpowers/specs/2026-12-27-v0.34.0-remote-mcp-write-governance-and-workbench-controls-design.md)

写工具的 Linux 工作负载包（含清单和依赖）须在 1 MiB 以内。若检查返回 `mcp.stdio.snapshot_too_large`，请移除调试符号及无关文件，更新清单中的文件摘要后重试。该限制独立于单次工具调用的输入输出额度。

升级后，旧版审批摘要不再匹配，请重新审批。已有 `single_use` 授权只能单次使用，Workbench 也只允许单次写入。新写调用的 `tool_calls.input_json` 仅保存参数摘要，升级不会清理历史记录。

| 使用场景 | 运行入口 | 配置 |
| --- | --- | --- |
| 自己在 Windows、macOS 或 Linux 上运行 | `zen-personal` 本地服务 + `zen` CLI/TUI，可加 `zen-agent-acp` | 工作区下的 `.zen-agent/`，`auth.mode = "local_dev_single_user"` |
| 小团队在 Linux 服务器上共享 | `zen-team` + Session、文档等容器辅助程序 + HTTPS Web 入口 | 独立团队 profile 和工作区卷，`auth.mode = "team_enforced"` |

## 1. 个人版安装和启动

安装 Rust stable（仓库通过 `rust-toolchain.toml` 指定）及平台链接工具。Windows 使用默认的 MSVC 工具链时，准备 Visual Studio C++ Build Tools。在仓库根目录构建。已有同一版本的发行包时，可以将三个程序解压到同一目录并加入 `PATH`。

**Windows PowerShell**

```powershell
cargo build --locked --release -p zen-personal -p zen-agent-cli -p zen-agent-acp
$env:Path = "$((Resolve-Path .\target\release).Path);$env:Path"
```

**macOS / Linux**

```bash
bash packaging/editions/build-zen-personal.sh --profile release
export PATH="$PWD/target/release:$PATH"
```

进入要授权给 Agent 的工作区。首次运行先初始化，再启动服务。初始化会保留已有配置。从旧的 `zen-agent-service` 切换时，先核对 profile 和数据库路径，并停止占用同一端口的服务。

```text
zen-personal init-profile --root-dir .
zen-personal serve --profile-dir ./.zen-agent
```

保持服务所在终端运行，在同一工作区的另一终端验证。新终端也需要能从 `PATH` 找到刚构建的二进制。用显式端点固定要验证的服务地址。

```text
zen --endpoint http://127.0.0.1:50051 ops status
zen --endpoint http://127.0.0.1:50051 ops doctor --continue --output json
zen --endpoint http://127.0.0.1:50051 chat --plain
```

如果 `zen` 能找到相邻目录或 `PATH` 中的 `zen-personal`，且未显式指定端点，`zen` 或 `zen chat` 可以按需启动本地服务。用 `zen daemon status`、`zen daemon start`、`zen daemon stop` 管理其启动的进程。设置 `ZEN_AGENT_NO_AUTO_LAUNCH=1` 可关闭自动启动。手动在前台启动的服务用其终端的 `Ctrl+C` 停止。[个人版打包与初始化](../../packaging/personal/README.md)

## 2. 配置模型和连接

| 路径 | 用途 |
| --- | --- |
| `.zen-agent/service.json` | 服务监听、授权工作区、`chat_model`、沙箱和审批 |
| `.zen-agent/client.json` | `zen` 的 `service_endpoint` |
| `.zen-agent/state.sqlite3/` | 默认 SQLite 状态根，包含 `runtime-v0200.sqlite3` 和 `epoch-v0200.json`，自定义路径以服务配置为准 |
| `.zen-agent/skills/`、`mcp/`、`knowledge/` | 技能、MCP Server 和知识源的配置位置，按功能添加 |

`zen` 的端点优先级为显式 `--endpoint`、`ZEN_AGENT_ENDPOINT`、所选 profile 的 `client.json`、默认 `http://127.0.0.1:50051`。从别的目录运行时，可用 `zen --profile-dir <绝对路径> …` 读取指定 profile；多个服务实例还需要使用各自的端口。

新 profile 的默认模型是 `stub`，可用于启动验收。接入真实模型时，按供应商提供的 API 地址和模型 ID 修改 `service.json` 的 `chat_model`。例如 OpenAI 兼容适配器使用以下字段，`base_url` 填 API 基础地址，适配器会追加 `/chat/completions`。

```json
{
  "provider": "openai_compatible",
  "base_url": "https://api.example.com/v1",
  "model": "your-model-id",
  "api_key_env": "ZEN_CHAT_API_KEY"
}
```

把密钥交给启动服务的终端或服务管理器，配置只写环境变量名。改动服务配置后重启，再在客户端核对当前模型及 Provider Profile。

```text
zen config provider status
zen config provider profiles
zen config provider check
zen ask "请回复 OK"
```

`config provider check` 会主动检查配置的供应商。切换已配置的 Provider Profile 用 `zen config provider switch-profile <profile-name>`；纯文本会话中用 `/profile` 或 `/model` 查看对应入口。这里的 Provider Profile 是模型连接配置，`--profile-dir` 选择的是本地运行配置目录。

## 3. 对话、会话和任务

以下命令中的尖括号是占位符，请填入实际 ID 或名称。

```text
zen
zen chat --plain
zen ask "请总结当前工作区的 README"
zen chat --plain --session-id <session-id>
zen session inspect <session-id>
zen session transcript <session-id>
zen task list
zen task inspect <task-id>
```

在支持的交互终端中，`zen` 或 `zen chat` 打开 TUI；`--plain` 打开文本交互。启动纯文本会话后记下 `session` 行中的 ID，用它续聊或查询记录。REPL 常用命令有 `/session`、`/new`、`/cancel`、`/approve`、`/deny` 和 `/quit`。

自动化场景用 `zen ask`。例如 PowerShell 可运行 `Get-Content -Raw .\prompt.txt | zen ask --output json`。脚本需要逐行处理输入时，使用 `--each-line`；需要持续输出事件时，查看 `zen ask --help` 的 `--stream` 选项。

## 4. 技能与审批

v0.26 的技能入口集中在 `zen skill`。旧文档中的 `zen session skills …` 请迁移到对应的 `zen skill use`、`status` 或 `remove`。CLI、TUI、Personal / Team HTTP 和 ACP 使用本版技能能力；跨版本客户端遇到技能 RPC 不可用时，先核对与服务端的版本是否一致。

```text
zen skill catalog list
zen skill catalog recommend --prompt "检查这个 Rust 工作区"
zen skill use <skill-name> --session-id <session-id>
zen skill status --session-id <session-id>
zen skill remove <skill-name> --session-id <session-id>
```

`skill use` 先生成审查结果，交互终端可在审查后确认。脚本应从准备结果读取 `proposal_id` 和 `expected_revision`，随后运行 `zen skill use <skill-name> --session-id <session-id> --confirm <proposal-id> --expected-revision <revision>`。提案过期或修订号变化时，重新审查。临时给一轮请求指定技能可用 `zen ask "…" --skill <skill-name>`。目录、包、候选和生命周期的参数见 `zen skill --help`。

收到工具审批时，依据实际操作选择范围。当前主干的个人版支持在同一会话和工作区内复用 `native.fs.write`、`native.fs.edit`、`native.fs.patch` 的会话审批，默认有效期 1 小时，配置项为 `approval.session_grant_ttl_seconds`，上限 8 小时。需逐次确认时显式使用 `once`。

```text
zen ops approval approve <approval-id> --scope once
zen ops approval approve <approval-id> --scope session
zen ops approval deny <approval-id>
```

该写入复用只适用于个人版符合策略的工作区文件操作。团队版、ACP、Shell 及网络操作按对应审批策略处理。[个人版审批说明](../../packaging/personal/README.md#文件写入的审批复用)

## 5. MCP 与知识检索

**MCP。** 在当前服务的 profile 下新增 `mcp/<server-id>.toml`，配置 transport、地址或进程、凭据引用及精确的工具允许名单。以下是本机只读 HTTP Server 的配置示例，端口和工具名按实际 Server 修改。

```toml
server_id = "local-docs"
display_name = "Local Docs"
enabled = true
transport = "http"
endpoint_url = "http://127.0.0.1:8765/mcp"
allow_localhost = true
startup_policy = "manual"
read_only = true
allowed_tool_names = ["search"]
```

新增或修改配置后重启服务。确认工具行为，登记该来源的信任，再主动检查。

```text
zen config external-source-trust list
zen config external-source-trust upsert --source-kind mcp --source-id mcp.<server-id> --transport http --allow-network-egress --credential-scope mcp --permission read
zen mcp list
zen mcp check <server-id>
zen mcp inspect <server-id>
```

`mcp check` 会实际连接配置的 Server 并记录探测结果。检查结果显示 `ready` 后，到 `mcp inspect` 核对当前工具和权限。按会话显式连接或断开时，可用 `zen mcp connect <server-id> --session-id <session-id>` 或相同参数的 `zen mcp disconnect`。[MCP 专题](2026-06-23-zen-agent-mcp-operator-guide.md)

**本机 SAG Wiki。** 以下命令在已有此集成的 Windows 仓库根目录运行。

```powershell
.\.zen-agent\start-zen-with-sag.ps1 -VerifyOnly
zen --endpoint http://127.0.0.1:50051 --profile-dir ./.zen-agent mcp inspect sag_wiki
```

脚本启动 SAG API、按需启动兼容服务、登记信任并检查 MCP。它复用已在 `50051` 监听的服务，因此该进程须加载当前 profile 并具备所需凭据。SAG CLI 位于 `.zen-agent/sag-wiki/sag-cli/`，数据位于 `.zen-agent/sag-wiki/data/`；MCP 使用 `http://127.0.0.1:24685/mcp`，允许 `search`、`folders`、`match`。脚本、数据和凭据属于本机配置，新检出的仓库需要另行安装和配置。

**Knowledge。** 本地文件源通过 `knowledge/*.toml` 声明；可参考文件源配置或 ZenKB HTTP 示例。以下用已配置的 `workspace-docs` 为例，实例的实际 ID 以 `list` 输出为准。

```text
zen knowledge list
zen knowledge inspect workspace-docs
zen knowledge check workspace-docs
zen knowledge search "升级与回退" --backend workspace-docs
```

ZenKB 要单独运行和授权，按接入文档配置实例、知识库范围与消费密钥。[文件知识源配置](2026-07-27-zen-agent-v0.16.0-knowledge-operator-guide.md#2-配置位置与优先级) · [ZenKB 接入](../zenkb-integration.md) · [ZenKB 配置示例](../../examples/knowledge/zenkb.toml)

## 6. 团队版部署和登录

1. 在 Linux 上运行 `bash packaging/editions/build-zen-team.sh --profile release`，构建 `zen-team` 和三个容器辅助程序。准备 Docker、固定摘要的 Session 镜像、独立数据和工作区卷、服务账号、TLS 反代与无头凭据后端。按团队模板写入 `service.json`。服务在环回地址监听，成员经配置的 HTTPS origin 访问。[团队部署套件](../../packaging/team/README.md)
2. 以实际服务账号运行以下预检和首次初始化命令。预检输出须显示 `ready` 为 `true`。用第一条 `team-admin` 命令返回的 ID 替换 `<admin-user-id>`，自定义部署需调整目录和数据库 URL。

   ```bash
   zen-team check-team-deployment --profile-dir /var/lib/zen-agent/team
   team_db_url='sqlite:///var/lib/zen-agent/team/runtime-v0200.sqlite3'
   zen-team team-admin --database-url "$team_db_url" create-user --display-name "团队管理员" --org-role admin
   zen-team team-admin --database-url "$team_db_url" issue-pairing-code --user-id '<admin-user-id>' --device-kind web
   zen-team check-team-open-gate --database-url "$team_db_url"
   ```

3. 运行 `zen-team serve --profile-dir /var/lib/zen-agent/team`，或使用部署套件的 systemd unit。检查 `/health/live`、`/health/ready` 和 `/health/execution`，分别确认进程、数据和执行后端。
4. 管理员通过 HTTPS 入口 `/team/` 使用配对码登录，并在 Web 后台管理成员。已开通设备登录的 CLI 用户以 `zen --endpoint <team-endpoint> auth login` 发起登录，按命令输出打开浏览器完成确认，再执行 `zen --endpoint <team-endpoint> auth status`。飞书渠道按需部署。[团队维护手册](../../packaging/team/maintenance.md)

## 7. IDE、排障与升级

- **ACP / Zed**。先启动服务并验证状态，确保 Zed 能找到同版本的 `zen-agent-acp`。复制示例中的 `agent_servers.zen-agent`，显式指定 `--endpoint http://127.0.0.1:50051`，关闭 Zed 对该 Agent 的 MCP forwarding。[Zed 示例与设置](../../integrations/acp/README.md)
- **连不上服务或连到旧实例**。先用 `Get-Command zen -All`（Windows）或 `command -v zen`（macOS / Linux）确认 CLI 路径，再核对监听进程、`--profile-dir` 和端点。出现 `credential.setup_needed` 时，检查启动用户是否能访问系统保护的凭据存储。诊断用 `zen ops doctor --continue --output json`，就绪情况用 `zen ops readiness`。
- **纯文本对话重复显示**。先确认终端正在使用预期的 `zen` 二进制，再用 `zen session transcript <session-id>` 检查服务保存的消息。记录 CLI 路径、会话 ID 和重复发生在哪一轮，以便区分终端渲染问题和重复提交。
- **模型、MCP 或知识源不可用**。先查看各自的 `status` 或 `inspect`，核对服务进程的凭据引用、端点和信任配置，再运行对应的主动 `check`。调度问题可先查 `zen scheduler status` 和 `zen scheduler queue`。
- **需要升级或回退**。从同一源码版本构建各组件。停写后备份个人 profile、SQLite 状态根及其 epoch 文件、工作区和本机集成数据，并记录外部凭据的恢复方式。先在独立副本运行新版本，再核对启动、会话和依赖。团队环境依部署手册建立一致恢复点并演练切换。[Team 备份、升级与回退](../../packaging/team/maintenance.md)

## 8. 专题与历史版本

历史指南中的命令和默认值对应其标注版本。日常操作以本页和当前二进制的 `--help` 为准。

| 主题 | 参考 |
| --- | --- |
| 历史命令、TUI、上下文 | [命令迁移表](2026-08-11-zen-agent-v0.18.4-command-migration-guide.md) · [v0.19.2 操作手册](2026-09-06-zen-agent-v0.19.2-operator-guide.md) · [Context Evidence V2](2026-09-02-zen-agent-v0.19.2-context-evidence-v2-reference.md) · [Semantic fold](2026-09-03-zen-agent-v0.19.2-semantic-fold-canary-guide.md) |
| 技能 | [v0.26 设计](../superpowers/specs/2026-11-29-v0.26.0-skill-architecture-convergence-design.md) · [v0.21 日常使用](2026-10-05-zen-agent-v0.21.0-skill-daily-use-guide.md) |
| 内置工具、Web、文档交付和检索 | [内置工具](2026-10-09-zen-agent-v0.22.0-builtin-tools-guide.md) · [Web 与知识](2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md) · [文档交付](2026-10-28-zen-agent-v0.22.2-document-delivery-guide.md) · [记忆检索与反馈](2026-10-29-zen-agent-v0.22.3-retrieval-guide.md) |
| 渠道、调度和终端 | [channeld](2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md) · [调度](2026-07-15-zen-agent-v0.14.0-scheduler-operator-guide.md) · [WezTerm](2026-06-22-zen-agent-wezterm-split-pane-tui-guide.md) |
| 架构和发布 | [双发行版构建](../../packaging/editions/README.md) · [v0.24 阶段验收](../plans/v0.24.0/README.md) · [项目首页](../../README.md) |
