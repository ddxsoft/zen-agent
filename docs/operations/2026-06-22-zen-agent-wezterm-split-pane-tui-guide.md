# WezTerm 分屏运行 Zen Agent TUI 指南

## Purpose

本文说明如何在 [WezTerm](https://wezfurlong.org/wezterm/) 中用**分屏（split pane）**同时运行 `zen-agent-tui` 与配套 CLI 监控命令。

适用场景：在单个终端窗口里一边交互聊天，一边刷新任务列表或事件流，而 **service 只需启动一份**。

See also:

- [local-self-host-quickstart](2026-05-05-zen-agent-local-self-host-quickstart.md)
- [install-configuration-and-usage-guide](2026-05-05-zen-agent-install-configuration-and-usage-guide.md)
- [operations README](README.md)

## 架构

```mermaid
flowchart LR
  subgraph wezterm [WezTerm 窗口]
    P1[Pane 1: zen-agent-tui chat]
    P2[Pane 2: zen tasks 循环]
    P3[Pane 3: zen watch-events 循环]
  end
  SVC[zen-agent-service gRPC]
  P1 --> SVC
  P2 --> SVC
  P3 --> SVC
```

- `zen-agent-service` 是**唯一运行时真相源**；各 pane 均为 thin client，通过 gRPC 连接同一 endpoint。
- 默认 endpoint：`http://127.0.0.1:50051`（可由 `--endpoint`、`ZEN_AGENT_ENDPOINT` 或 `.zen-agent/client.json` 覆盖）。
- 下文命令均假定在 **workspace 根目录**执行，并共用 `--profile-dir .zen-agent`。

## 1. 前置条件

### 1.1 构建二进制

```powershell
cargo build --release
```

产物路径（Windows 带 `.exe`）：

| 二进制 | 用途 |
| --- | --- |
| `target/release/zen-agent-service` | gRPC 服务 |
| `target/release/zen` | CLI（推荐） |
| `target/release/zen-agent-tui` | 交互 TUI |

### 1.2 初始化 profile 并启动 service

```powershell
.\target\release\zen-agent-service.exe init-profile
.\target\release\zen-agent-service.exe serve
```

在**另一个**终端或 WezTerm 新 tab 中继续后续步骤（service 需保持运行）。

### 1.3 创建会话

```powershell
.\target\release\zen.exe --profile-dir .zen-agent start-session
```

输出中的 `session_id:` 即后续 TUI 与监控 pane 所需的 `<session-id>`。

验证连通：

```powershell
.\target\release\zen.exe --profile-dir .zen-agent status
```

## 2. TUI 视图说明

`zen-agent-tui` 支持 `--view`：

| 视图 | 命令示例 | 分屏适用性 |
| --- | --- | --- |
| `chat` | `--view chat --session-id <id>` | **推荐主 pane**；持续交互，订阅事件流 |
| `status` | `--view status` | 一次性快照，渲染后退出 |
| `tasks` | `--view tasks` | 一次性快照，渲染后退出 |
| `session` | `--view session --session-id <id>` | 一次性快照 |
| `task` | `--view task --task-id <id>` | 一次性快照 |
| `aggregated-diagnostics` | `--view aggregated-diagnostics` | 一次性快照 |

**分屏建议：**

- **主 pane**：`--view chat`（不加 `--once`）——唯一适合长期占用的 TUI 视图。
- **监控 pane**：用 `zen tasks`、`zen inspect-session`、`zen watch-events` 包在 shell 循环里刷新；TUI 的 `status`/`tasks` 视图不适合做常驻监控。

## 3. 手动分屏（不修改 WezTerm 配置）

1. 打开 WezTerm，进入 workspace 根目录。
2. 用 WezTerm 默认分屏快捷键创建 pane（常见为 `Ctrl+Shift+%` 垂直、`Ctrl+Shift+"` 水平，以你的 keymap 为准）。
3. 在各 pane 分别运行：

**Pane 1 — 交互聊天（主）：**

```powershell
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view chat --session-id <session-id>
```

**Pane 2 — 任务列表（每 2 秒刷新）：**

```powershell
while ($true) {
  Clear-Host
  .\target\release\zen.exe --profile-dir .zen-agent tasks
  Start-Sleep -Seconds 2
}
```

**Pane 3 — 会话事件（循环拉取）：**

```powershell
while ($true) {
  .\target\release\zen.exe --profile-dir .zen-agent watch-events <session-id> --limit 16
  Start-Sleep -Seconds 1
}
```

POSIX shell 等价写法：

```bash
./target/release/zen-agent-tui --profile-dir .zen-agent --view chat --session-id <session-id>
```

```bash
while true; do clear; ./target/release/zen --profile-dir .zen-agent tasks; sleep 2; done
```

```bash
while true; do ./target/release/zen --profile-dir .zen-agent watch-events <session-id> --limit 16; sleep 1; done
```

### 3.1 Chat TUI 快捷键

焦点在 chat pane 时：

| 按键 | 作用 |
| --- | --- |
| 输入文字 + Enter | 发送 prompt |
| Ctrl+S | 发送 composer 内容 |
| Ctrl+A / Ctrl+D | 批准 / 拒绝审批 |
| Ctrl+I / Ctrl+R | 中断 / 恢复会话 |
| Ctrl+X | 取消最新任务 |
| ↑ / ↓ / PgUp / PgDn | 滚动 transcript |
| Home / End | transcript 顶 / 底 |
| Esc | 退出 TUI |

### 3.2 Pane 焦点切换

TUI 进入 alternate screen 后会捕获键盘。切换到其他 pane 时使用 WezTerm 的 pane 导航（默认如 `Ctrl+Shift+方向键`），避免快捷键被 chat TUI 吞掉。

## 4. WezTerm 自动分屏配置

将下列片段合并到 WezTerm 配置文件：

- Windows：`%USERPROFILE%\.wezterm.lua`
- macOS / Linux：`~/.wezterm.lua`

### 4.1 可调变量

在配置顶部定义路径与会话 ID（按本机修改）：

```lua
-- zen-agent workspace 根目录（含 .zen-agent/ 与 target/release/）
local zen_workspace = "E:/taiyi-soft/zen-agent"
local zen_bin = zen_workspace .. "/target/release"
local zen_profile = ".zen-agent"
-- 由 `zen start-session` 输出填写；留空则只打开 service 验证 pane
local zen_session = ""  -- 例如 "550e8400-e29b-41d4-a716-446655440000"
```

Windows 路径在 Lua 字符串中使用正斜杠 `/` 即可。

### 4.2 启动时三分屏布局

```lua
wezterm.on("gui-startup", function(cmd)
  local tab, pane, window = wezterm.mux.spawn_window(cmd or {})

  if zen_session == "" then
    pane:send_text(string.format(
      'cd /d %s && "%s/zen.exe" --profile-dir %s status\r',
      zen_workspace:gsub("/", "\\"), zen_bin:gsub("/", "\\"), zen_profile
    ))
    return
  end

  -- 左：chat TUI（约 55% 宽）
  local monitor = pane:split({ direction = "Right", size = 0.45 })
  -- 右上：tasks；右下：events
  local events = monitor:split({ direction = "Bottom", size = 0.5 })

  local win_cd = string.format('cd /d %s && ', zen_workspace:gsub("/", "\\"))
  local zen = zen_bin:gsub("/", "\\")

  pane:send_text(string.format(
    '%s"%s/zen-agent-tui.exe" --profile-dir %s --view chat --session-id %s\r',
    win_cd, zen, zen_profile, zen_session
  ))

  monitor:send_text(string.format(
    '%swhile ($true) { Clear-Host; & "%s/zen.exe" --profile-dir %s tasks; Start-Sleep 2 }\r',
    win_cd, zen, zen_profile
  ))

  events:send_text(string.format(
    '%swhile ($true) { & "%s/zen.exe" --profile-dir %s watch-events %s --limit 16; Start-Sleep 1 }\r',
    win_cd, zen, zen_profile, zen_session
  ))
end)
```

若默认 shell 为 **bash/zsh**（WSL 或 macOS/Linux），将 `send_text` 中的 PowerShell 循环替换为第 3 节的 POSIX `while true` 命令，并将 `cd /d` 改为 `cd`。

### 4.3 自定义快捷键启动布局（可选）

用 `key_tables` 绑定快捷键，在**当前 pane** 上分出监控 pane 并启动 chat（需先 `cd` 到 workspace）：

```lua
local zen_session = "your-session-id-here"

config.keys = config.keys or {}
table.insert(config.keys, {
  key = "Z",
  mods = "CTRL|SHIFT",
  action = wezterm.action_callback(function(win, pane)
    local zen = zen_bin:gsub("/", "\\")
    local chat = pane:split({ direction = "Right", size = 0.45 })
    local events = chat:split({ direction = "Bottom", size = 0.5 })
    pane:send_text(string.format(
      '"%s/zen-agent-tui.exe" --profile-dir .zen-agent --view chat --session-id %s\r',
      zen, zen_session
    ))
    chat:send_text(string.format(
      'while ($true) { Clear-Host; & "%s/zen.exe" --profile-dir .zen-agent tasks; Start-Sleep 2 }\r',
      zen
    ))
    events:send_text(string.format(
      'while ($true) { & "%s/zen.exe" --profile-dir .zen-agent watch-events %s --limit 16; Start-Sleep 1 }\r',
      zen, zen_session
    ))
  end),
})
```

按键与 `zen_session` 按本机习惯修改。配置语法以 [WezTerm 官方文档](https://wezfurlong.org/wezterm/config/files.html) 为准。

## 5. 推荐布局变体

### 5.1 双 pane（聊天 + 任务）

适合屏幕较窄或只需任务总览：

- 左：`zen-agent-tui --view chat --session-id <id>`
- 右：`while` 循环 `zen tasks`

### 5.2 双 pane（聊天 + 会话诊断）

- 左：chat TUI
- 右：循环 `zen inspect-session <session-id>`

### 5.3 单次快照 TUI（非 chat）

需要快速看一眼 status/tasks 且不占长期 pane：

```powershell
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view status
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view tasks
```

Chat 单次快照（不进入交互模式）：

```powershell
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view chat --session-id <id> --once
```

## 6. 故障排查

| 现象 | 可能原因 | 处理 |
| --- | --- | --- |
| `connection refused` / TUI 报错 | service 未启动 | 先运行 `zen-agent-service serve` |
| 各 pane 状态不一致 | endpoint 或 profile 不同 | 统一 `--profile-dir` 与 `--endpoint` |
| Chat pane 无流式更新 | 会话 ID 错误或 service 异常 | `zen status`、`zen inspect-session <id>` |
| 监控 pane 闪屏过快 | 循环 sleep 过短 | 增大 `Start-Sleep` / `sleep` 间隔 |
| 快捷键无响应 | 焦点不在 chat pane | 用 WezTerm 切回对应 pane |
| Tasks/Status TUI 立即退出 | 设计为一次性快照 | 改用 `--view chat` 或 CLI 循环 |

## 7. 限制

- 本文描述 **单用户本地 self-host**；跨机器分屏需改 service `bind_address` 与各 pane 的 `--endpoint`，且无内置 TLS/鉴权。
- WezTerm 只负责终端布局；**不提供** zen-agent 插件或嵌入 API。
- `watch-events` 每次调用拉取一批事件后返回；监控 pane 需 shell 循环，非 TUI 内置长连接。
- CLI/TUI 不直接读 SQLite；所有 pane 必须能访问同一 gRPC service。

## 8. 最小验收清单

1. `zen-agent-service serve` 运行中，`zen status` 显示 `SERVING`。
2. 已执行 `zen start-session` 并取得 `session_id`。
3. 主 pane：`zen-agent-tui --view chat --session-id <id>` 可输入并收到回复。
4. 侧 pane：`zen tasks` 循环可见任务变化。
5. 关闭 chat pane（Esc）后 service 仍存活，`zen status` 正常。
