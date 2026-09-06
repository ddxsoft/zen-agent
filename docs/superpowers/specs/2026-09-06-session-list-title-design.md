# Session List Title Design

> Date: 2026-09-06
> Status: **Approved**
> Implementation plan: `docs/superpowers/plans/2026-09-06-session-list-title.md`

## 1. Goal

TUI / CLI session 列表的 `title_summary` 从最近一条 runtime 事件类型名，改为**第一条用户提问 + session 编码前 8 位**，让多条会话可以互相辨认。

Success criteria:

1. 刚创建、尚未提问的会话显示 `新会话 · <session_id 前 8 个字符>`。
2. 提交过用户提问后，显示 `{首条提问} · <session_id 前 8 个字符>`。
3. 后续提问不改名字。
4. 提问正文先脱敏再截断；`last_event_type` 仍是事件类型。

## 2. Motivation

当前 `list_sessions` 把 `title_summary` 填成 `last_event_kind`（`SessionStarted`、`AssistantDelta`）。TUI Sessions 面板直接画这个字段，多条会话看起来几乎一样。

`title_summary` 在 v0.12.2 设计里本意就是 redacted short label，字段已存在，不必改 proto。

## 3. Non-Goals

- 不改会话表、不持久化 title。
- 不改 proto / `ListSessions` 字段。
- 不在 TUI 侧自行拉 transcript 算标题。
- 不显示完整 UUID（窄栏会截断）。
- 不按最近一条提问改名。
- 不自动创建会话。

## 4. Display

Format:

```text
{label} · {session_code}
```

- `session_code`：`session_id` 的前 8 个字符（标准 UUID 第一段）。`session_id` 短于 8 则用全文。
- `label`：
  - 存在可解析的首条 `UserPromptSubmitted.prompt_text`，且 trim 后非空：压空白 → `sanitize_prompt_text` → 最多 40 个 Unicode 字符，超出追加 `…`
  - 否则（无事件、payload 损坏、只有空白）：`新会话`

Examples:

- `你好 · 44447af5`
- `新会话 · 44447af5`
- 41 个字的提问：前 40 字 + `…` + ` · 44447af5`

TUI 继续渲染 `SessionSummary.title`（来自 `title_summary`）。侧栏窄时仍按现有宽度再截一层。

`last_event_type` / `last_activity_at` / 排序不变：仍按 `latest_event_at DESC`。

## 5. Computation

在 `SessionService::list_sessions` 填 `title_summary` 时现算：

1. 对该会话取最早一条 `UserPromptSubmitted`（`list_session_events_by_kinds` 后取第一条；kinds 查询按 `sequence_no ASC`）。
2. JSON 反序列化为 `UserPromptSubmittedPayload`；失败当作没有提问。
3. 调用纯函数 `format_session_list_title(session_id, first_prompt)`。

不改 `summarize_session_events`。不改提交路径。名字不缓存，每次列表重算；首条提问不变则结果稳定。

## 6. Testing

- 纯函数：空提问、空白、脱敏、40 字截断、短 id、后续提问不影响（函数本身只吃首条）。
- `session_list_smoke`：
  - 仅 `SessionStarted` → `新会话 · <前8位>`
  - 无用户提问的密集 `AssistantDelta` → 仍为 `新会话 · <前8位>`，`last_event_type` 仍为 `AssistantDelta`
  - 写入首条 `UserPromptSubmitted`「你好」→ `你好 · <前8位>`
  - 再写第二条提问 → 标题仍是第一条

Client / proto fixture 里的 `title_summary: "SessionStarted"` 只测映射，不改。
