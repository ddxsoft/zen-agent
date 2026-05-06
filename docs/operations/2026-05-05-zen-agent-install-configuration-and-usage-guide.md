# Zen Agent Installation Configuration And Usage Guide

## Purpose

本文档提供 `zen-agent v0.2` 当前阶段的安装、配置和日常使用说明。当前支持的部署方式是 workspace-local 的单用户 self-host。

See also:

- [2026-05-05-zen-agent-local-self-host-quickstart.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md)
- [2026-05-05-zen-agent-v0.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md)
- [2026-05-05-zen-agent-v0.1-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md)

## 1. Prerequisites

- 已安装 Rust toolchain
- 在项目 workspace 根目录执行命令
- 本版本不提供 Docker、systemd、Windows Service 或多租户部署方式

## 2. Build

Windows PowerShell:

```powershell
cargo build --release
```

POSIX shell:

```bash
cargo build --release
```

构建完成后，核心二进制位于：

- `target/release/zen-agent-service`
- `target/release/zen-agent-cli`
- `target/release/zen-agent-tui`

Windows 上对应 `.exe` 文件。

## 3. Initialize Profile

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe init-profile
```

POSIX shell:

```bash
./target/release/zen-agent-service init-profile
```

默认会在当前 workspace 根目录下创建 `.zen-agent/`：

- `.zen-agent/service.json`
- `.zen-agent/client.json`
- `.zen-agent/state.sqlite3`
- `.zen-agent/skills/`

如果需要在别的目录初始化：

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe init-profile --root-dir E:\my-workspace
```

POSIX shell:

```bash
./target/release/zen-agent-service init-profile --root-dir /path/to/workspace
```

## 4. Configuration Model

### Profile layout

默认 profile layout 是：

- `.zen-agent/service.json`
- `.zen-agent/client.json`
- `.zen-agent/state.sqlite3`
- `.zen-agent/skills/`

本地 skill discovery 额外读取 `<workspace>/skills/`。如果同名 skill 同时出现在 `.zen-agent/skills/` 和 `<workspace>/skills/`，workspace 版本覆盖 profile 版本。

### `service.json`

默认内容等价于：

```json
{
  "bind_address": "127.0.0.1:50051",
  "database_url": null,
  "chat_model": {
    "provider": "stub",
    "base_url": null,
    "model": null,
    "api_key_env": "OPENAI_API_KEY",
    "timeout_secs": 30
  },
  "background_scheduler": {
    "enabled": true,
    "tick_interval_ms": 100
  }
}
```

说明：

- `bind_address` 是 gRPC service 监听地址
- `database_url: null` 表示从 profile layout 自动推导 `sqlite://.../.zen-agent/state.sqlite3`
- `chat_model.provider` 当前支持 `stub` 和 `openai-compatible`
- `chat_model.base_url` / `model` / `api_key_env` 只在 `openai-compatible` 下必填
- API key 值本身不写入 `service.json`，只通过环境变量读取
- `background_scheduler.enabled` 控制 service 常驻 loop 是否自动执行 due background jobs
- `background_scheduler.tick_interval_ms` 控制 scheduler 轮询间隔，必须大于 `0`

### `client.json`

默认内容等价于：

```json
{
  "service_endpoint": "http://127.0.0.1:50051"
}
```

说明：

- CLI 和 TUI 默认从这里读取 service endpoint

### Configuration precedence

Service 侧优先级：

1. 显式命令行参数
2. 环境变量
3. `.zen-agent/service.json`
4. 默认值

支持的环境变量：

- `ZEN_AGENT_PROFILE_DIR`
- `ZEN_AGENT_BIND_ADDRESS`
- `ZEN_AGENT_DATABASE_URL`
- `ZEN_AGENT_MODEL_PROVIDER`
- `ZEN_AGENT_MODEL_BASE_URL`
- `ZEN_AGENT_MODEL_NAME`
- `ZEN_AGENT_MODEL_API_KEY_ENV`
- `ZEN_AGENT_MODEL_TIMEOUT_SECS`
- `ZEN_AGENT_BACKGROUND_SCHEDULER_ENABLED`
- `ZEN_AGENT_BACKGROUND_SCHEDULER_TICK_INTERVAL_MS`

### Optional real model configuration

如果要让 service 走真实 OpenAI-compatible provider，可以把 `.zen-agent/service.json` 改成类似：

```json
{
  "bind_address": "127.0.0.1:50051",
  "database_url": null,
  "chat_model": {
    "provider": "openai-compatible",
    "base_url": "http://127.0.0.1:11434/v1",
    "model": "gpt-4.1-mini",
    "api_key_env": "OPENAI_API_KEY",
    "timeout_secs": 30
  }
}
```

然后在启动 service 前设置对应环境变量，例如：

```powershell
$env:OPENAI_API_KEY = "your-api-key"
.\target\release\zen-agent-service.exe serve
```

当前 `M4` 的本地主路径是 service + CLI/TUI direct chat workflow。CLI/TUI 通过 control-plane gRPC 调用 service，不直接读取 SQLite，也不拥有 session/task/runtime truth。

当前 `M5` 的运维加固路径在同一主路径上补齐 approval、interrupt/resume 和 background scheduler diagnostics；它不新增 native tool capability，也不改变 service-owned runtime ownership。

CLI/TUI 侧优先级：

1. `--endpoint`
2. `ZEN_AGENT_ENDPOINT`
3. `.zen-agent/client.json`
4. 默认值 `http://127.0.0.1:50051`

## 5. Start Service

最常见启动方式：

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe serve
```

POSIX shell:

```bash
./target/release/zen-agent-service serve
```

覆盖监听地址：

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe serve --bind-address 127.0.0.1:50052
```

覆盖 profile 目录：

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe serve --profile-dir E:\my-workspace\.zen-agent
```

POSIX shell:

```bash
./target/release/zen-agent-service serve --profile-dir /path/to/workspace/.zen-agent
```

## 6. Basic Verification

服务启动后，先检查 control-plane 状态。

Windows PowerShell:

```powershell
.\target\release\zen-agent-cli.exe status
```

POSIX shell:

```bash
./target/release/zen-agent-cli status
```

你应能看到：

- `service: zen-agent-service`
- `status: SERVING`
- `phase: p5-m5`

也可以用 TUI 查看状态：

Windows PowerShell:

```powershell
.\target\release\zen-agent-tui.exe --view status
```

POSIX shell:

```bash
./target/release/zen-agent-tui --view status
```

## 7. Daily CLI Usage

### Direct local chat workflow

```powershell
.\target\release\zen-agent-cli.exe start-session
.\target\release\zen-agent-cli.exe prompt <session_id> "hello from cli"
.\target\release\zen-agent-cli.exe transcript <session_id>
```

如果要附加本地 skill context：

```powershell
.\target\release\zen-agent-cli.exe prompt <session_id> "summarize the repo state" --skill skill.workspace-research
```

需要审批的工具调用可以先提交 prompt，再通过 session inspection 找到 approval request：

```powershell
.\target\release\zen-agent-cli.exe prompt <session_id> 'tool:native.fs.write {"path":"note.txt","content":"hello"}'
.\target\release\zen-agent-cli.exe inspect-session <session_id>
.\target\release\zen-agent-cli.exe approve <approval_request_id> --note "local write approved"
.\target\release\zen-agent-cli.exe deny <approval_request_id> --note "not safe"
```

如果未显式提供 `--endpoint`，CLI 默认读取 `.zen-agent/client.json`。

### View extension surfaces

```powershell
.\target\release\zen-agent-cli.exe extensions
.\target\release\zen-agent-cli.exe compatibility
```

用途：

- `extensions` 查看 gateway / plugin / skill catalog
- `compatibility` 查看兼容矩阵和退休边界
- skills 目录搜索顺序是 `.zen-agent/skills/*.json` 然后 `<workspace>/skills/*.json`

### Send a gateway prompt

```powershell
.\target\release\zen-agent-cli.exe gateway-send gateway.loopback thread-1 "hello from gateway" --skill skill.safe-execution
```

Gateway loopback remains available for compatibility and extension testing, but direct CLI/TUI chat is the primary local workflow.

### Inspect tasks and diagnostics

```powershell
.\target\release\zen-agent-cli.exe tasks
.\target\release\zen-agent-cli.exe inspect-session <session_id>
.\target\release\zen-agent-cli.exe inspect-task <task_id>
.\target\release\zen-agent-cli.exe transcript <session_id>
```

### Session control

```powershell
.\target\release\zen-agent-cli.exe interrupt-session <session_id>
.\target\release\zen-agent-cli.exe resume-session <session_id>
.\target\release\zen-agent-cli.exe watch-events <session_id>
.\target\release\zen-agent-cli.exe watch-task <task_id>
```

`inspect-session` 和 `inspect-task` 会显示 approval id/state/note、background job id/state、task lifecycle、budget usage 和近期事件，用于判断等待审批、被拒绝、后台 job 完成或失败等运维状态。

## 8. Daily TUI Usage

TUI 支持以下视图：

- `--view status`
- `--view tasks`
- `--view session --session-id <session_id>`
- `--view task --task-id <task_id>`
- `--view chat --session-id <session_id>`

示例：

```powershell
.\target\release\zen-agent-tui.exe --view tasks
.\target\release\zen-agent-tui.exe --view session --session-id <session_id>
.\target\release\zen-agent-tui.exe --view task --task-id <task_id>
.\target\release\zen-agent-tui.exe --view chat --session-id <session_id>
```

其中：

- `status` 显示 service 基本状态和 supported RPCs
- `tasks` 显示任务列表
- `session` 显示 session diagnostics
- `task` 显示 task diagnostics
- `chat` 显示 transcript、latest task、approval state/note、background state、last event、minimal diagnostics 和 M4 composer placeholder

## 9. Compatibility Notes

- `tool:echo` 已退休
- 正式路径优先使用 `tool:native.echo {"text":"..."}`
- `tool:legacy.echo` 仅作为显式 compatibility bridge 保留

不要再依赖历史 Python 入口，如：

- `cli.py`
- `ui-tui/`
- `tui_gateway/`
- `hermes_state.py`

当前兼容状态以 [2026-05-05-zen-agent-hermes-compatibility-matrix.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md) 为准。

## 10. Troubleshooting

### `status` 连接不到 service

优先检查：

- service 进程是否已启动
- `.zen-agent/client.json` 中的 `service_endpoint` 是否正确
- 是否通过 `--endpoint` 或 `ZEN_AGENT_ENDPOINT` 覆盖到了错误地址

### service 端口冲突

修改 `service.json` 里的 `bind_address`，或者启动时传：

```powershell
.\target\release\zen-agent-service.exe serve --bind-address 127.0.0.1:50052
```

然后同步更新 `.zen-agent/client.json` 的 `service_endpoint`。

### 需要切换 profile 目录

可以通过：

- service: `--profile-dir` 或 `ZEN_AGENT_PROFILE_DIR`
- CLI/TUI: `--profile-dir`

让三个二进制共享同一份 `.zen-agent/` profile。

## 11. Scope Reminder

`v0.2` 当前仍是单用户本地 / self-host 阶段。以下内容不在本阶段支持范围内：

- Docker / Kubernetes / system service packaging
- plugin marketplace / skills sync / MCP / WASM / dynamic loading
- 多租户、团队治理、operator cockpit
- 外部 observability sink，如 Prometheus / OpenTelemetry
