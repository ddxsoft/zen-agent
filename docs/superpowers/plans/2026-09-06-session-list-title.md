# Session List Title Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** `ListSessions.title_summary` 显示 `{首条用户提问或「新会话」} · {session_id 前 8 位}`。

**Architecture:** 在 `zen-agent-app` 增加纯函数 `format_session_list_title`。`SessionService::list_sessions` 用已有 `list_session_events_by_kinds` 取最早 `UserPromptSubmitted`，再填 `title_summary`。TUI 继续画该字段。不改 proto、不改会话表。

**Tech Stack:** Rust, SQLite runtime events, existing `sanitize_prompt_text`, `UserPromptSubmittedPayload`.

## Global Constraints

- Cargo 必须先设 `$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'`。
- 标签无提问时固定为 `新会话`（中文）。
- 提问正文最多 40 个 Unicode 字符，超出追加 `…`。
- session 编码取 `session_id` 前 8 个字符。
- 连接符为 ` · `（空格、中圆点、空格）。
- 先 `sanitize_prompt_text`，再压空白、再截断。
- `last_event_type` 仍为最后一条事件类型。
- 不改 proto / 会话表 / TUI 渲染逻辑。

---

## File map

- Create: `crates/zen-agent-app/src/session/list_title.rs` — 纯函数与单元测试
- Modify: `crates/zen-agent-app/src/session/mod.rs` — 声明模块
- Modify: `crates/zen-agent-app/src/app/services/session.rs` — `list_sessions` 填标题
- Modify: `crates/zen-agent-app/tests/session_list_smoke.rs` — 集成断言

### Task 1: Title formatter

**Files:**
- Create: `crates/zen-agent-app/src/session/list_title.rs`
- Modify: `crates/zen-agent-app/src/session/mod.rs`

**Interfaces:**
- Consumes: `crate::session::workflow::prompt_sanitization::sanitize_prompt_text`
- Produces: `pub(crate) fn format_session_list_title(session_id: &str, first_prompt: Option<&str>) -> String`

- [ ] **Step 1: Write the failing tests**

Create `crates/zen-agent-app/src/session/list_title.rs` with tests first (function can be a stub that `panic!` or returns `String::new()` so tests compile and fail assertions):

```rust
pub(crate) fn format_session_list_title(_session_id: &str, _first_prompt: Option<&str>) -> String {
    String::new()
}

#[cfg(test)]
mod tests {
    use super::format_session_list_title;

    #[test]
    fn empty_prompt_uses_new_session_and_first_eight_id_chars() {
        assert_eq!(
            format_session_list_title("44447af5-6003-4480-9ee6-e86b5204c373", None),
            "新会话 · 44447af5"
        );
    }

    #[test]
    fn blank_prompt_uses_new_session_label() {
        assert_eq!(
            format_session_list_title("44447af5-6003-4480-9ee6-e86b5204c373", Some("   \n\t")),
            "新会话 · 44447af5"
        );
    }

    #[test]
    fn first_prompt_is_collapsed_and_joined_with_short_id() {
        assert_eq!(
            format_session_list_title("44447af5-6003-4480-9ee6-e86b5204c373", Some("  你好\n世界  ")),
            "你好 世界 · 44447af5"
        );
    }

    #[test]
    fn long_prompt_is_truncated_to_40_chars() {
        let prompt = "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十x";
        assert_eq!(prompt.chars().count(), 41);
        let title = format_session_list_title("abcdefgh-rest", Some(prompt));
        assert_eq!(
            title,
            "一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十一二三四五六七八九十… · abcdefgh"
        );
    }

    #[test]
    fn secret_tokens_are_redacted_before_truncation() {
        assert_eq!(
            format_session_list_title("44447af5-xxxx", Some("key sk-secret123")),
            "key [REDACTED] · 44447af5"
        );
    }

    #[test]
    fn short_session_id_is_used_in_full() {
        assert_eq!(format_session_list_title("abc", Some("hi")), "hi · abc");
    }
}
```

Add `pub(crate) mod list_title;` to `crates/zen-agent-app/src/session/mod.rs`.

- [ ] **Step 2: Run tests to verify they fail**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app --lib session::list_title -- --nocapture
```

Expected: FAIL — empty string vs `新会话 · 44447af5`.

- [ ] **Step 3: Write minimal implementation**

Replace the stub with:

```rust
use crate::session::workflow::prompt_sanitization::sanitize_prompt_text;

const TITLE_PROMPT_CHAR_LIMIT: usize = 40;

pub(crate) fn format_session_list_title(session_id: &str, first_prompt: Option<&str>) -> String {
    let session_code: String = session_id.chars().take(8).collect();
    let label = first_prompt
        .map(sanitize_prompt_text)
        .map(|text| text.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|text| !text.is_empty())
        .map(truncate_title_prompt)
        .unwrap_or_else(|| "新会话".to_owned());
    format!("{label} · {session_code}")
}

fn truncate_title_prompt(text: String) -> String {
    let count = text.chars().count();
    if count <= TITLE_PROMPT_CHAR_LIMIT {
        return text;
    }
    let mut truncated: String = text.chars().take(TITLE_PROMPT_CHAR_LIMIT).collect();
    truncated.push('…');
    truncated
}
```

- [ ] **Step 4: Run tests to verify they pass**

Same cargo command as Step 2. Expected: PASS.

- [ ] **Step 5: Commit formatter only if the working tree is otherwise clean for this slice**

Do not mix unrelated TUI connect/submit/omitted fixes into this commit.

### Task 2: Wire list_sessions

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/session.rs`
- Modify: `crates/zen-agent-app/tests/session_list_smoke.rs`

**Interfaces:**
- Consumes: `format_session_list_title`, `RuntimeEventStorePort::list_session_events_by_kinds`, `UserPromptSubmittedPayload`
- Produces: `SessionListItemSnapshot.title_summary` matching the display format

- [ ] **Step 1: Update failing integration assertions and add prompt coverage**

In `crates/zen-agent-app/tests/session_list_smoke.rs`:

Replace the two `title_summary` assertions:

```rust
assert_eq!(
    listed.items[0].title_summary,
    format!("新会话 · {}", &second.session_id.chars().take(8).collect::<String>())
);
```

and

```rust
assert_eq!(
    listed.items[0].title_summary,
    format!("新会话 · {}", &started.session_id.chars().take(8).collect::<String>())
);
```

Keep `last_event_type` assertions (`SessionStarted` / `AssistantDelta`).

Add:

```rust
#[tokio::test]
async fn app_session_list_title_uses_first_user_prompt() -> Result<()> {
    let database_url = temp_sqlite_database_url("app-session-list-prompt");
    let app = zen_agent_app::RuntimeBuilder::sqlite_defaults()
        .with_database_url(&database_url)
        .build()
        .await?;
    let started = app.session().start_session().await?;
    let session_id = SessionId(Uuid::parse_str(&started.session_id)?);
    let store = SqliteRuntimeStateStore::connect(&database_url).await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id: session_id.clone(),
            sequence_no: 2,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: r#"{"prompt_text":"你好"}"#.to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;
    store
        .append_event(RuntimeEventRecord {
            event_id: RuntimeEventId(Uuid::new_v4()),
            session_id,
            sequence_no: 3,
            event_kind: RuntimeEventKind::UserPromptSubmitted,
            payload_json: r#"{"prompt_text":"后来的提问"}"#.to_owned(),
            recorded_at: OffsetDateTime::now_utc(),
        })
        .await?;

    let listed = app.session().list_sessions(10, None).await?;
    let prefix: String = started.session_id.chars().take(8).collect();
    assert_eq!(listed.items[0].title_summary, format!("你好 · {prefix}"));
    Ok(())
}
```

- [ ] **Step 2: Run tests to verify they fail**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app --test session_list_smoke -- --nocapture
```

Expected: FAIL — `SessionStarted` / `AssistantDelta` vs `新会话 · …`.

- [ ] **Step 3: Wire list_sessions**

In `crates/zen-agent-app/src/app/services/session.rs`, import `UserPromptSubmittedPayload` and `crate::session::list_title::format_session_list_title`.

Replace `title_summary: last_event_type.clone().unwrap_or_else(|| "new session".to_owned())` with a lookup + format:

```rust
let first_prompt = first_user_prompt_text(&*self.deps.runtime_events, &session.session_id).await?;
title_summary: format_session_list_title(
    &session.session_id.0.to_string(),
    first_prompt.as_deref(),
),
```

Add:

```rust
async fn first_user_prompt_text(
    events: &dyn RuntimeEventStorePort,
    session_id: &SessionId,
) -> Result<Option<String>> {
    let listed = events
        .list_session_events_by_kinds(session_id, &[RuntimeEventKind::UserPromptSubmitted.as_str()])
        .await?;
    let Some(event) = listed.into_iter().next() else {
        return Ok(None);
    };
    match serde_json::from_str::<UserPromptSubmittedPayload>(&event.payload_json) {
        Ok(payload) => Ok(Some(payload.prompt_text)),
        Err(_) => Ok(None),
    }
}
```

- [ ] **Step 4: Run tests to verify they pass**

Same session_list_smoke command plus:

```powershell
cargo test -p zen-agent-app --lib session::list_title -- --nocapture
```

Expected: PASS.

- [ ] **Step 5: Commit this slice only**

Do not include unrelated TUI files.
