# Zen Agent Installation Configuration And Usage Guide

## Purpose

本文档提供 `zen-agent v0.3` 当前阶段的安装、配置和日常使用说明。当前支持的部署方式是 workspace-local 的单用户 self-host。

See also:

- [2026-05-05-zen-agent-local-self-host-quickstart.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md)
- [2026-05-07-zen-agent-v0.3-operator-guide.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md)
- [2026-05-07-zen-agent-v0.3-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md)

## 1. Prerequisites

- 已安装 Rust toolchain
- 在项目 workspace 根目录执行命令
- 本版本不提供 Docker、systemd、Windows Service 或多租户部署方式

## 2. Build

```bash
cargo build --release
```

构建完成后，核心二进制位于：

- `target/release/zen-agent-service`
- `target/release/zen-agent-cli`
- `target/release/zen-agent-tui`

Windows 上对应 `.exe` 文件。

## 3. Initialize Profile

```bash
zen-agent-service init-profile
```

默认会在当前 workspace 根目录下创建 `.zen-agent/`：

- `.zen-agent/service.json`
- `.zen-agent/client.json`
- `.zen-agent/state.sqlite3`
- `.zen-agent/skills/`

如果需要在别的目录初始化：

```bash
zen-agent-service init-profile --root-dir /path/to/workspace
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
- `chat_model.capabilities.streaming` 表示当前模型路径是否支持 streaming
- `chat_model.capabilities.tool_calls` 表示是否支持 tool call path
- `chat_model.capabilities.max_context_units` 是 operator-visible context capacity metadata
- `chat_model.capabilities.unsupported_feature_reason` 用于解释被禁用能力
- `chat_model.models[]` 提供 `model`、`display_name`、`max_context_units`、`supports_tools` 和 `supports_streaming`，供 `models` / `switch-model` 使用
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

CLI/TUI 默认从这里读取 service endpoint。

### Configuration precedence

Service 侧优先级：

1. 显式命令行参数
2. 环境变量
3. `.zen-agent/service.json`
4. 默认值

CLI/TUI 侧优先级：

1. `--endpoint`
2. `ZEN_AGENT_ENDPOINT`
3. `.zen-agent/client.json`
4. 默认值 `http://127.0.0.1:50051`

## 5. Start Service

```bash
zen-agent-service serve
```

覆盖监听地址或 profile 目录：

```bash
zen-agent-service serve --bind-address 127.0.0.1:50052
zen-agent-service serve --profile-dir /path/to/workspace/.zen-agent
```

## 6. Basic Verification

```bash
zen-agent-cli status
zen-agent-tui --view status
```

你应能看到：

- `service: zen-agent-service`
- `status: SERVING`
- `phase: p5-m5`
- supported RPCs including `WatchSessionEvents`, `GetProviderStatus`, `SwitchModel`, and `ListRememberedApprovals`

## 7. Daily CLI Usage

### Streaming local chat workflow

```bash
zen-agent-cli start-session
zen-agent-cli prompt <session-id> "hello from cli" --stream
zen-agent-cli watch-events <session-id>
zen-agent-cli transcript <session-id>
```

如果要附加本地 skill context：

```bash
zen-agent-cli prompt <session-id> "summarize the repo state" --skill skill.workspace-research --stream
```

### Provider status and model switching

```bash
zen-agent-cli provider-status
zen-agent-cli models
zen-agent-cli switch-model <model>
```

### Approval safety and remembered approvals

```bash
zen-agent-cli prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"hello"}'
zen-agent-cli inspect-session <session-id>
zen-agent-cli approve <approval-id> --note "local write approved" --remember
zen-agent-cli remembered-approvals
zen-agent-cli revoke-remembered-approval <remembered-approval-id>
zen-agent-cli deny <approval-id> --note "not safe"
```

`inspect-session` 会显示 approval id/state/note、command/path、workspace root、sandbox profile、estimated tool units、risk reason、pattern key、context/memory/compression/recovery diagnostics、provider diagnostics 和近期 runtime events。

### View extension surfaces

```bash
zen-agent-cli extensions
zen-agent-cli compatibility
```

用途：

- `extensions` 查看 gateway / plugin / skill catalog
- `compatibility` 查看兼容矩阵和退休边界
- skills 目录搜索顺序是 `.zen-agent/skills/*.json` 然后 `<workspace>/skills/*.json`

Gateway loopback remains available for compatibility and extension testing, but direct CLI/TUI chat is the primary local workflow.

### Inspect tasks and session control

```bash
zen-agent-cli tasks
zen-agent-cli inspect-session <session-id>
zen-agent-cli inspect-task <task-id>
zen-agent-cli interrupt-session <session-id>
zen-agent-cli resume-session <session-id>
zen-agent-cli cancel-task <task-id> --note "operator canceled"
zen-agent-cli watch-task <task-id>
```

## 8. Daily TUI Usage

TUI 支持以下视图：

- `--view status`
- `--view tasks`
- `--view session --session-id <session-id>`
- `--view task --task-id <task-id>`
- `--view chat --session-id <session-id>`

示例：

```bash
zen-agent-tui --view status
zen-agent-tui --view tasks
zen-agent-tui --view session --session-id <session-id>
zen-agent-tui --view task --task-id <task-id>
zen-agent-tui --view chat --session-id <session-id>
```

其中：

- `status` 显示 service 基本状态和 supported RPCs
- `tasks` 显示任务列表
- `session` 显示 session diagnostics
- `task` 显示 task diagnostics
- `chat` 显示 transcript、latest task、approval state/note、background state、last event、context/recovery/provider diagnostics 和 composer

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

```bash
zen-agent-service serve --bind-address 127.0.0.1:50052
```

然后同步更新 `.zen-agent/client.json` 的 `service_endpoint`。

### 需要切换 profile 目录

可以通过：

- service: `--profile-dir` 或 `ZEN_AGENT_PROFILE_DIR`
- CLI/TUI: `--profile-dir`

让三个二进制共享同一份 `.zen-agent/` profile。

## 11. Scope Reminder

`v0.3` 当前仍是单用户本地 / self-host 阶段。以下内容不在本阶段支持范围内：

- Docker / Kubernetes / system service packaging
- plugin marketplace / skills sync / MCP / WASM / dynamic loading
- 多租户、团队治理、operator cockpit
- 外部 observability sink，如 Prometheus / OpenTelemetry
