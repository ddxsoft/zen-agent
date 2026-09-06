# TUI P1/P2 Remediation Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Close every approved P1/P2 TUI gap: first-message session creation, bounded recovery, sequence-safe projection, live titles, visible selection, long-line editing, and constant-query session listing.

**Architecture:** Preserve the typed `AppState / Action / Effect` model and service-owned truth. Add focused effect-lifecycle, session-lifecycle, recovery, projection, viewport, and display-column helpers; keep reducers deterministic and keep all network/database work behind existing typed client and port boundaries.

**Tech Stack:** Rust 2021, Tokio, Tonic gRPC, Ratatui/Crossterm, SQLx SQLite, `unicode-width`, `unicode-segmentation`, Cargo integration tests.

## Global Constraints

- Do not redesign the visual theme, persist session titles, replace gRPC, or rewrite the entire TUI core.
- Every production behavior change must have a failing test observed before implementation.
- The service remains the sole owner of sessions, runtime truth, and session-title formatting.
- TUI notices expose typed safe codes only; raw service errors never enter render state.
- Automatic reconnect attempts are exactly 1 through 5.
- A non-empty session list uses one session query, one batch-summary query, and one batch-first-prompt query.
- Mismatched, retired, or superseded effect completions are exact no-ops.

## File Structure

- Create `crates/zen-agent-tui-app/src/app/effect_lifecycle.rs`: root/session effect issuance and completion eligibility.
- Create `crates/zen-agent-tui-app/src/app/session_lifecycle.rs`: lazy creation, `/new`, retained first submit, and restoration.
- Create `crates/zen-agent-tui-app/src/app/recovery.rs`: bounded reconnect transitions.
- Create `crates/zen-agent-tui-app/src/app/projection.rs`: authoritative replacement and revision-aware merge.
- Create `crates/zen-agent-tui-app/src/viewport.rs`: pure selection-following viewport calculations.
- Create `crates/zen-agent-tui-app/src/widgets/display_window.rs`: Unicode display-column slicing for Composer.
- Modify `crates/zen-agent-tui-app/src/app/{mod.rs,action.rs,state.rs,reducer.rs}` to route actions through the focused modules.
- Modify `crates/zen-agent-tui-app/src/effect/{mod.rs,executor.rs}` for create-session and typed recovery results.
- Modify `crates/zen-agent-tui-app/src/input/action_registry.rs` for `/new` and `/reconnect`.
- Modify session and operator renderers to consume viewport windows.
- Modify `crates/zen-agent-ports/src/runtime_event_store.rs`, SQLite adapter, app session service, and their tests for batch projections.

---

### Task 1: Strict Root Effect Identity and Live Session-Title Refresh

**Files:**
- Create: `crates/zen-agent-tui-app/src/app/effect_lifecycle.rs`
- Modify: `crates/zen-agent-tui-app/src/app/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/app/state.rs:60-70,604-629`
- Modify: `crates/zen-agent-tui-app/src/app/reducer.rs:74-90,274-396,606-638`
- Modify: `crates/zen-agent-tui-app/src/effect/mod.rs:27-60`
- Test: `crates/zen-agent-tui-app/tests/reducer_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/event_loop_fairness_smoke.rs`

**Interfaces:**
- Consumes: existing `Effect`, `EffectId`, `EffectKind`, `EffectScope::root()`, and `ConversationBlock::User`.
- Produces: `EffectLifecycle`, `AppState::issue_root_effect`, strict `accepts_completion`, and `PendingUserProjection::refresh_sessions_on_success`.

- [ ] **Step 1: Add failing reducer tests for root identity and title refresh**

Append tests that establish these exact assertions:

```rust
#[test]
fn superseded_root_session_list_cannot_overwrite_newer_summaries() {
    let mut state = AppState::default();
    let first = reduce(&mut state, Action::Bootstrap { watch_mode: WatchMode::Stream })
        .effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::ListSessions)).unwrap();
    state.session.selected_session_id = Some("session-1".into());
    state.session.loading = SessionLoading::Idle;
    state.composer.buffer = "first prompt".into();
    state.composer.cursor = state.composer.buffer.len();
    let submit = reduce(&mut state, Action::Composer(ComposerAction::Submit { skills: Vec::new() })).effects.remove(0);
    let second = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: submit.id, scope: submit.scope,
        result: EffectResult::SubmitReconciled {
            session_id: "session-1".into(),
            blocks: vec![ConversationBlock::User(user_block("u1", 1, "first prompt"))],
            applied_sequence: 1,
            disposition: SubmitDisposition::Completed,
        },
    })).effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::ListSessions)).unwrap();
    reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: second.id, scope: second.scope.clone(),
        result: EffectResult::SessionsListed(vec![SessionSummary { session_id: "new".into(), title: "new".into() }]),
    }));
    reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: first.id, scope: first.scope,
        result: EffectResult::SessionsListed(vec![SessionSummary { session_id: "old".into(), title: "old".into() }]),
    }));
    assert_eq!(state.session.summaries[0].session_id, "new");
}

#[test]
fn first_confirmed_user_submit_issues_one_root_list_refresh() {
    let (mut state, submit) = pending_submit_state();
    let reduction = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: submit.id, scope: submit.scope,
        result: EffectResult::SubmitReconciled {
            session_id: "session-1".into(), blocks: vec![ConversationBlock::User(user_block("u1", 1, "hello"))],
            applied_sequence: 1, disposition: SubmitDisposition::Completed,
        },
    }));
    assert_eq!(reduction.effects.iter().filter(|effect| matches!(effect.kind, EffectKind::ListSessions)).count(), 1);
    assert_eq!(reduction.effects.iter().find(|effect| matches!(effect.kind, EffectKind::ListSessions)).unwrap().scope, EffectScope::root());
}
```

- [ ] **Step 2: Run the two tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke superseded_root_session_list_cannot_overwrite_newer_summaries -- --exact`

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke first_confirmed_user_submit_issues_one_root_list_refresh -- --exact`

Expected: compilation or assertion failure because root list identity and refresh-on-first-user do not exist.

- [ ] **Step 3: Implement root effect lifecycle**

Create the focused state object and route bootstrap/list completions through it:

```rust
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct EffectLifecycle {
    pub active_session: BTreeSet<EffectId>,
    pub active_root: BTreeSet<EffectId>,
    pub latest_sessions: Option<EffectId>,
}

impl EffectLifecycle {
    pub fn register_root(&mut self, id: EffectId, kind: &EffectKind) {
        self.active_root.insert(id);
        if matches!(kind, EffectKind::ListSessions) {
            if let Some(previous) = self.latest_sessions.replace(id) {
                self.active_root.remove(&previous);
            }
        }
    }

    pub fn accepts_root(&self, id: EffectId, kind_is_sessions: bool) -> bool {
        self.active_root.contains(&id)
            && (!kind_is_sessions || self.latest_sessions == Some(id))
    }
}
```

Move effect bookkeeping out of `SessionState`, add `AppState::issue_root_effect`, issue bootstrap Connect/ListSessions with root scope, and delete `reduce_stale_completion`. A rejected completion returns `Reduction::unchanged()`.

Add `refresh_sessions_on_success: bool` to `PendingUserProjection`; set it when the pre-submit service projection contains no `ConversationBlock::User`. When the reconciled projection first confirms a User block, issue one root `ListSessions` and clear the flag.

- [ ] **Step 4: Run focused root/refresh regression GREEN**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke --test event_loop_fairness_smoke`

Expected: all tests pass; update old stale-connect/list tests to assert root-scoped identity rather than result-type exceptions.

- [ ] **Step 5: Commit Task 1**

```powershell
git add crates/zen-agent-tui-app/src/app crates/zen-agent-tui-app/src/effect/mod.rs crates/zen-agent-tui-app/tests/reducer_smoke.rs crates/zen-agent-tui-app/tests/event_loop_fairness_smoke.rs
git commit -m "fix(tui): isolate root effects and refresh first prompt titles"
```

### Task 2: Lazy Session Creation and `/new`

**Files:**
- Create: `crates/zen-agent-tui-app/src/app/session_lifecycle.rs`
- Modify: `crates/zen-agent-tui-app/src/app/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/app/action.rs:48-60,225-262`
- Modify: `crates/zen-agent-tui-app/src/app/state.rs:60-119,282-359`
- Modify: `crates/zen-agent-tui-app/src/app/reducer.rs:983-1020,1410-1447,2462-2473`
- Modify: `crates/zen-agent-tui-app/src/effect/mod.rs:27-60,130-160`
- Modify: `crates/zen-agent-tui-app/src/effect/executor.rs:339-360,450-575`
- Modify: `crates/zen-agent-tui-app/src/input/action_registry.rs`
- Test: `crates/zen-agent-tui-app/tests/reducer_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/effect_handler_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/action_registry_smoke.rs`

**Interfaces:**
- Consumes: `zen_agent_client::start_session(String)`, existing LoadSession/WatchEvents/SubmitPrompt effects, and abandon confirmation overlay.
- Produces: `EffectKind::CreateSession`, `EffectResult::SessionCreated`, `EffectFailureCode::CreateSessionFailed`, `SessionCreationState`, `LocalSlashCommand::NewSession`.

- [ ] **Step 1: Add RED tests for first submit, restoration, and `/new`**

```rust
#[test]
fn submit_without_session_retains_message_and_creates_session() {
    let mut state = AppState::default();
    state.composer.buffer = "hello".into();
    state.composer.cursor = 5;
    let reduction = reduce(&mut state, Action::Composer(ComposerAction::Submit { skills: vec!["skill-a".into()] }));
    assert!(matches!(reduction.effects.as_slice(), [Effect { kind: EffectKind::CreateSession, .. }]));
    assert!(matches!(
        &state.session.creation,
        SessionCreationState::Creating { pending: Some(PendingFirstSubmit { text, .. }) } if text == "hello"
    ));
    assert!(state.composer.buffer.is_empty());
}

#[test]
fn create_failure_restores_exact_first_message() {
    let mut state = AppState::default();
    state.composer.buffer = "你好".into();
    state.composer.cursor = "你好".len();
    let create = reduce(&mut state, Action::Composer(ComposerAction::Submit { skills: Vec::new() })).effects.remove(0);
    reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: create.id, scope: create.scope,
        result: EffectResult::Failed(EffectFailureCode::CreateSessionFailed),
    }));
    assert_eq!(state.composer.buffer, "你好");
    assert_eq!(state.composer.cursor, "你好".len());
}
```

Add registry assertions that `/new` resolves to `LocalSlashCommand::NewSession`, and an executor test whose fake typed client returns `SessionCreated { session_id: "session-new" }`.

- [ ] **Step 2: Run new tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke submit_without_session_retains_message_and_creates_session -- --exact`

Run: `cargo test -p zen-agent-tui-app --test action_registry_smoke`

Expected: failure because CreateSession and NewSession are absent.

- [ ] **Step 3: Implement typed create-session effect and lifecycle**

Use these state shapes:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingFirstSubmit {
    pub text: String,
    pub skills: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum SessionCreationState {
    #[default]
    Idle,
    Creating { pending: Option<PendingFirstSubmit> },
    LoadingCreated { session_id: String, pending: Option<PendingFirstSubmit> },
}
```

`CreateSession` calls `zen_agent_client::start_session(self.endpoint.clone())`. `SessionCreated` selects the returned ID, increments generation, and issues LoadSession. The created-session LoadSession completion issues WatchEvents and, when a pending message exists, SubmitPrompt in the same reduction; executor watch readiness gates the submit. A pre-submit WatchFailed leaves `PendingFirstSubmit` intact while Task 3 recovery runs. Recovery success continues the gated SubmitPrompt; reconnect exhaustion restores the retained message.

Extend confirmation with `Confirmation::AbandonAndCreateSession`. `/new` calls the same lifecycle with `pending: None`. On CreateSessionFailed or created-session LoadSessionFailed, call one `restore_pending_first_submit` helper and leave no creation posture behind. Do not restore on the first WatchFailed.

- [ ] **Step 4: Run lifecycle and effect tests GREEN**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke --test effect_handler_smoke --test action_registry_smoke`

Expected: all tests pass, including the former submit-without-session test updated to the new behavior.

- [ ] **Step 5: Commit Task 2**

```powershell
git add crates/zen-agent-tui-app/src/app crates/zen-agent-tui-app/src/effect crates/zen-agent-tui-app/src/input crates/zen-agent-tui-app/tests
git commit -m "feat(tui): create a session from the first message"
```

### Task 3: Bounded Watch Recovery and `/reconnect`

**Files:**
- Create: `crates/zen-agent-tui-app/src/app/recovery.rs`
- Modify: `crates/zen-agent-tui-app/src/app/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/app/action.rs:48-60`
- Modify: `crates/zen-agent-tui-app/src/app/state.rs:48-85`
- Modify: `crates/zen-agent-tui-app/src/app/reducer.rs:214-269,429-472,728-737`
- Modify: `crates/zen-agent-tui-app/src/effect/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/effect/executor.rs:503-533`
- Modify: `crates/zen-agent-tui-app/src/input/action_registry.rs`
- Modify: `crates/zen-agent-tui-app/src/widgets/status_bar.rs`
- Test: `crates/zen-agent-tui-app/tests/reducer_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/effect_handler_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/event_loop_fairness_smoke.rs`

**Interfaces:**
- Consumes: reconnect backoff, selected session ID, applied sequence, ResyncSession.
- Produces: `RecoveryState::{Watching,Reconnecting{attempt},Resyncing,Exhausted}`, `EffectResult::WatchFailed`, `EffectResult::ReconnectFailed`, and `LocalSlashCommand::Reconnect`.

- [ ] **Step 1: Add RED recovery-state tests**

```rust
fn loaded_state_and_watch_effect() -> (AppState, Effect) {
    let mut state = AppState::default();
    let load = reduce(&mut state, Action::Session(SessionAction::Select("session-1".into())))
        .effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::LoadSession { .. })).unwrap();
    let watch = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: load.id,
        scope: load.scope,
        result: EffectResult::SessionLoaded {
            session_id: "session-1".into(),
            blocks: Vec::new(),
            applied_sequence: 0,
            pending_approval: None,
        },
    })).effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::WatchEvents { .. })).unwrap();
    (state, watch)
}

#[test]
fn watch_failure_enters_degraded_and_starts_attempt_one() {
    let (mut state, watch) = loaded_state_and_watch_effect();
    let reduction = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: watch.id, scope: watch.scope,
        result: EffectResult::WatchFailed { session_id: "session-1".into() },
    }));
    assert_eq!(state.connection, ConnectionState::Reconnecting { attempt: 1 });
    assert!(matches!(reduction.effects.as_slice(), [Effect { kind: EffectKind::Reconnect { attempt: 1, .. }, .. }]));
}

#[test]
fn fifth_reconnect_failure_exhausts_without_sixth_effect() {
    let (mut state, watch) = loaded_state_and_watch_effect();
    let mut reduction = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: watch.id, scope: watch.scope,
        result: EffectResult::WatchFailed { session_id: "session-1".into() },
    }));
    for attempt in 1..=5 {
        let reconnect = reduction.effects.into_iter()
            .find(|effect| matches!(effect.kind, EffectKind::Reconnect { .. }))
            .unwrap();
        reduction = reduce(&mut state, Action::EffectCompleted(EffectCompletion {
            id: reconnect.id, scope: reconnect.scope,
            result: EffectResult::ReconnectFailed { session_id: "session-1".into(), attempt },
        }));
    }
    assert_eq!(state.session.recovery, RecoveryState::Exhausted);
    assert!(reduction.effects.is_empty());
    assert_eq!(state.notifications.back().unwrap().code, AppNoticeCode::ReconnectExhausted);
}
```

Also test that Reconnected emits ResyncSession only, resync success emits WatchEvents, and `/reconnect` from Exhausted restarts attempt 1.

- [ ] **Step 2: Run recovery tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke watch_failure_enters_degraded_and_starts_attempt_one -- --exact`

Expected: failure because watch/reconnect failures are generic and no bounded state exists.

- [ ] **Step 3: Implement recovery transitions**

Create pure transition constants and helper:

```rust
pub const MAX_RECONNECT_ATTEMPTS: u32 = 5;

pub fn next_reconnect_attempt(current: u32) -> Option<u32> {
    let next = current.checked_add(1)?;
    (next <= MAX_RECONNECT_ATTEMPTS).then_some(next)
}
```

Map watch errors to `WatchFailed { session_id }` and reconnect errors to `ReconnectFailed { session_id, attempt }`. The reducer retires the failed identity, marks connection Reconnecting, and issues the next attempt. Reconnected transitions to Resyncing and emits ResyncSession. Only SessionResynced returns to Watching and emits WatchEvents.

Add `/reconnect` to the registry and typed status label `reconnect_exhausted`.

- [ ] **Step 4: Run recovery regression GREEN**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke --test effect_handler_smoke --test event_loop_fairness_smoke`

Expected: all tests pass and watch failure no longer leaves later submit as the only visible symptom.

- [ ] **Step 5: Commit Task 3**

```powershell
git add crates/zen-agent-tui-app/src/app crates/zen-agent-tui-app/src/effect crates/zen-agent-tui-app/src/input crates/zen-agent-tui-app/src/widgets/status_bar.rs crates/zen-agent-tui-app/tests
git commit -m "fix(tui): recover failed watches with bounded retries"
```

### Task 4: Sequence-safe Projection Reconciliation

**Files:**
- Create: `crates/zen-agent-tui-app/src/app/projection.rs`
- Modify: `crates/zen-agent-tui-app/src/app/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/app/reducer.rs:434-459,606-638,743-780`
- Test: `crates/zen-agent-tui-app/tests/reducer_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/scrollback_store_smoke.rs`

**Interfaces:**
- Consumes: `ConversationBlock::{block_id,revision}`, existing scrollback store replacement/upsert APIs.
- Produces: `merge_reconciled_blocks` and `replace_authoritative_projection`.

- [ ] **Step 1: Add RED projection tests**

```rust
fn tool_result_block(id: &str, revision: u64, text: &str) -> ToolResultBlock {
    ToolResultBlock {
        meta: BlockMeta {
            id: BlockId(id.to_owned()),
            revision,
            stream_key: None,
            sequence_no: Some(revision),
            occurred_at: None,
            sensitivity: Sensitivity::OperatorSafe,
            collapse: CollapsePosture::Collapsed,
        },
        text: text.to_owned(),
        truncated: false,
        original_bytes: text.len(),
    }
}

#[test]
fn reconcile_with_equal_message_counts_keeps_newer_tool_block() {
    let current = vec![ConversationBlock::User(user_block("u1", 1, "q")), ConversationBlock::ToolResult(tool_result_block("t1", 4, "done"))];
    let incoming = vec![ConversationBlock::User(user_block("u1", 1, "q")), ConversationBlock::ToolResult(tool_result_block("t1", 3, "running"))];
    let merged = merge_reconciled_blocks(&current, incoming);
    assert_eq!(merged.iter().find(|block| block.block_id().0 == "t1").unwrap().revision(), 4);
}

#[test]
fn authoritative_resync_replaces_service_blocks_and_advances_exact_sequence() {
    let (mut state, scope) = selected_state_at_sequence(7);
    state.conversation.scrollback.replace_all(vec![ConversationBlock::Assistant(assistant_block("stale", 7, "stale"))]);
    let resync = reduce(&mut state, Action::Service(ServiceAction::SequenceGap {
        scope,
        session_id: "session-1".into(),
        expected: 8,
        observed: 9,
    })).effects.into_iter().find(|effect| matches!(effect.kind, EffectKind::ResyncSession { .. })).unwrap();
    reduce(&mut state, Action::EffectCompleted(EffectCompletion {
        id: resync.id, scope: resync.scope,
        result: EffectResult::SessionResynced {
            session_id: "session-1".into(),
            blocks: vec![ConversationBlock::ToolResult(tool_result_block("tool", 8, "done"))],
            applied_sequence: 8,
        },
    }));
    assert_eq!(state.conversation.applied_sequence, 8);
    assert_eq!(state.conversation.scrollback.store.blocks()[0].block_id().0, "tool");
}
```

Cover User, Assistant, Tool, Approval, Error, and Reasoning variants using shared block factories.

- [ ] **Step 2: Run projection tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke reconcile_with_equal_message_counts_keeps_newer_tool_block -- --exact`

Expected: failure under the message-count heuristic.

- [ ] **Step 3: Implement block-identity merge and authoritative replacement**

```rust
pub fn merge_reconciled_blocks(
    current: &[ConversationBlock],
    incoming: Vec<ConversationBlock>,
) -> Vec<ConversationBlock> {
    let mut merged = current.to_vec();
    for block in incoming {
        match merged.iter().position(|item| item.block_id() == block.block_id()) {
            Some(index) if block.revision() > merged[index].revision() => merged[index] = block,
            Some(_) => {}
            None => merged.push(block),
        }
    }
    merged
}
```

Delete `projection_is_at_least_as_rich` and `conversation_message_counts`. SessionResynced performs authoritative replace and preserves only the explicitly tracked pending-user projection. SubmitReconciled installs the merged vector. Update `applied_sequence` only after the store mutation succeeds in the same branch.

- [ ] **Step 4: Run projection and scrollback tests GREEN**

Run: `cargo test -p zen-agent-tui-app --test reducer_smoke --test scrollback_store_smoke --test event_loop_fairness_smoke`

Expected: all tests pass; update the former omission tests to assert identity/revision semantics.

- [ ] **Step 5: Commit Task 4**

```powershell
git add crates/zen-agent-tui-app/src/app crates/zen-agent-tui-app/tests
git commit -m "fix(tui): reconcile conversation blocks by identity"
```

### Task 5: Selection-following List Viewports

**Files:**
- Create: `crates/zen-agent-tui-app/src/viewport.rs`
- Modify: `crates/zen-agent-tui-app/src/lib.rs`
- Modify: `crates/zen-agent-tui-app/src/app/state.rs:60-70,394-398`
- Modify: `crates/zen-agent-tui-app/src/app/reducer.rs:1023-1105,1450-2130,2543-2560`
- Modify: `crates/zen-agent-tui-app/src/widgets/sessions.rs`
- Modify: `crates/zen-agent-tui-app/src/views/{tasks.rs,skills.rs,mcp.rs,channels.rs,diagnostics.rs}`
- Test: `crates/zen-agent-tui-app/tests/viewport_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/operator_views_snapshot.rs`
- Test: `crates/zen-agent-tui-app/tests/shell_widget_smoke.rs`

**Interfaces:**
- Consumes: item count, selected index, and visible row capacity from each renderer.
- Produces: `ListViewport` and `ensure_selected_visible`.

- [ ] **Step 1: Add RED pure viewport and renderer tests**

```rust
#[test]
fn selection_below_window_moves_viewport_to_keep_it_visible() {
    let viewport = ensure_selected_visible(50, Some(20), 0, 5);
    assert_eq!(viewport.start, 16);
    assert_eq!(viewport.end, 21);
}

#[test]
fn zero_height_and_empty_lists_saturate_to_empty_window() {
    assert_eq!(ensure_selected_visible(0, None, 9, 5), ListViewport { start: 0, end: 0 });
    assert_eq!(ensure_selected_visible(10, Some(4), 2, 0), ListViewport { start: 0, end: 0 });
}
```

Add a Sessions buffer snapshot with 50 summaries, height 7, and highlighted index 20; assert the rendered buffer contains item 20 and not item 0. Add the same behavioral assertion for Tasks.

- [ ] **Step 2: Run viewport tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test viewport_smoke`

Expected: compilation failure because the viewport module is absent.

- [ ] **Step 3: Implement shared viewport state and visible slicing**

```rust
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ListViewport {
    pub start: usize,
    pub end: usize,
}

pub fn ensure_selected_visible(
    len: usize,
    selected: Option<usize>,
    current_start: usize,
    capacity: usize,
) -> ListViewport {
    if len == 0 || capacity == 0 { return ListViewport::default(); }
    let selected = selected.unwrap_or(0).min(len - 1);
    let max_start = len.saturating_sub(capacity);
    let start = if selected < current_start {
        selected
    } else if selected >= current_start.saturating_add(capacity) {
        selected.saturating_add(1).saturating_sub(capacity)
    } else {
        current_start
    }.min(max_start);
    ListViewport { start, end: start.saturating_add(capacity).min(len) }
}
```

Add `viewport_start: usize` to SessionState and `WorkViewState<T>`. Clamp after navigation, refresh, filter, and resize. Render `items[window.start..window.end]` only; subtract fixed loading/header/detail rows from capacity before calculating the window.

- [ ] **Step 4: Run all list renderer tests GREEN**

Run: `cargo test -p zen-agent-tui-app --test viewport_smoke --test operator_views_snapshot --test shell_widget_smoke --test operator_navigation_smoke`

Expected: all tests pass and selected rows remain visible in short layouts.

- [ ] **Step 5: Commit Task 5**

```powershell
git add crates/zen-agent-tui-app/src/viewport.rs crates/zen-agent-tui-app/src/lib.rs crates/zen-agent-tui-app/src/app crates/zen-agent-tui-app/src/widgets crates/zen-agent-tui-app/src/views crates/zen-agent-tui-app/tests
git commit -m "fix(tui): keep selected list rows visible"
```

### Task 6: Unicode-safe Composer Horizontal Viewport

**Files:**
- Modify: `Cargo.toml`
- Modify: `Cargo.lock`
- Modify: `crates/zen-agent-tui-app/Cargo.toml`
- Create: `crates/zen-agent-tui-app/src/widgets/display_window.rs`
- Modify: `crates/zen-agent-tui-app/src/widgets/mod.rs`
- Modify: `crates/zen-agent-tui-app/src/widgets/composer.rs:38-93`
- Test: `crates/zen-agent-tui-app/tests/composer_interaction_smoke.rs`
- Test: `crates/zen-agent-tui-app/tests/chat_preview_interaction_smoke.rs`

**Interfaces:**
- Consumes: sanitized logical line, byte cursor within the line, and terminal column capacity.
- Produces: `DisplayWindow { text, cursor_column, start_column }`.

- [ ] **Step 1: Add RED display-window tests**

```rust
#[test]
fn long_ascii_window_contains_cursor_neighborhood() {
    let window = display_window("0123456789abcdef", 16, 8);
    assert_eq!(window.text, "9abcdef");
    assert_eq!(window.cursor_column, 7);
}

#[test]
fn cjk_window_uses_display_columns() {
    let text = "甲乙丙丁戊己";
    let window = display_window(text, text.len(), 6);
    assert!(UnicodeWidthStr::width(window.text.as_str()) <= 4);
    assert!(window.text.ends_with('己'));
    assert!(window.cursor_column < 6);
}
```

Add zero-width, emoji, cursor-in-middle, and resize cases. Add a Ratatui buffer test proving the suffix near the cursor is visible.

- [ ] **Step 2: Run Composer tests and observe RED**

Run: `cargo test -p zen-agent-tui-app --test composer_interaction_smoke`

Expected: failure because long lines still render from column zero.

- [ ] **Step 3: Implement one shared display-column slice**

```rust
pub struct DisplayWindow {
    pub text: String,
    pub cursor_column: u16,
    pub start_column: usize,
}

pub fn display_window(line: &str, cursor_byte: usize, width: usize) -> DisplayWindow {
    let cursor_byte = preceding_grapheme_boundary(line, cursor_byte.min(line.len()));
    let cursor_columns = UnicodeWidthStr::width(&line[..cursor_byte]);
    let start_column = cursor_columns.saturating_add(1).saturating_sub(width);
    let text = slice_grapheme_columns(line, start_column, width.saturating_sub(1));
    let cursor_column = cursor_columns.saturating_sub(start_column).min(width.saturating_sub(1)) as u16;
    DisplayWindow { text, cursor_column, start_column }
}
```

Implement `preceding_grapheme_boundary` and `slice_grapheme_columns` with `UnicodeSegmentation::grapheme_indices` and `UnicodeWidthStr::width`, never splitting UTF-8 or a grapheme cluster. Add `unicode-segmentation = "1.12"` to workspace dependencies and consume it from the TUI crate. Composer must render `DisplayWindow::text` and place the terminal cursor from `DisplayWindow::cursor_column`; remove the independent clamp based on the unsliced line.

- [ ] **Step 4: Run Composer and interaction tests GREEN**

Run: `cargo test -p zen-agent-tui-app --test composer_interaction_smoke --test chat_preview_interaction_smoke --test chat_preview_snapshot`

Expected: all tests pass for ASCII, CJK, emoji, and narrow/zero layouts.

- [ ] **Step 5: Commit Task 6**

```powershell
git add Cargo.toml Cargo.lock crates/zen-agent-tui-app/Cargo.toml crates/zen-agent-tui-app/src/widgets crates/zen-agent-tui-app/tests
git commit -m "fix(tui): follow the cursor across long composer lines"
```

### Task 7: Constant-query Session-list Runtime Projection

**Files:**
- Modify: `crates/zen-agent-ports/src/runtime_event_store.rs`
- Modify: `crates/zen-agent-ports/tests/runtime_state_ports_smoke.rs`
- Modify: `crates/zen-agent-app/src/app/test_support/fault_stores.rs`
- Modify: `crates/zen-agent-app/tests/bounded_replay_loader_smoke.rs`
- Modify: `crates/zen-agent-app/tests/session_skill_cleanup_smoke.rs`
- Modify: `crates/zen-agent-app/tests/v0191_m4_submit_prompt_e2e.rs`
- Modify: `crates/zen-agent-app/tests/v0191_m5_support/frontier_endurance.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/runtime_event_store.rs:75-110,155-180`
- Modify: `crates/zen-agent-app/src/app/services/session.rs:469-513,698-714`
- Test: `crates/zen-agent-ports/tests/runtime_state_ports_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_runtime_event_store_smoke.rs`
- Test: `crates/zen-agent-app/tests/session_list_smoke.rs`

**Interfaces:**
- Consumes: ordered session IDs and `RuntimeEventKind::UserPromptSubmitted`.
- Produces: `summarize_sessions` and `first_session_events_by_kind` batch port methods.

- [ ] **Step 1: Add RED port and service tests**

Add these trait signatures and compile-contract assertions:

```rust
async fn summarize_sessions(
    &self,
    session_ids: &[SessionId],
) -> Result<HashMap<SessionId, SessionRuntimeEventSummary>>;

async fn first_session_events_by_kind(
    &self,
    session_ids: &[SessionId],
    event_kind: &str,
) -> Result<HashMap<SessionId, RuntimeEventRecord>>;
```

In `session_list_smoke.rs`, make the recording runtime-event store count calls and assert:

```rust
assert_eq!(store.summarize_sessions_calls.load(Ordering::SeqCst), 1);
assert_eq!(store.first_events_calls.load(Ordering::SeqCst), 1);
assert_eq!(store.summarize_session_events_calls.load(Ordering::SeqCst), 0);
assert_eq!(store.list_session_events_by_kinds_calls.load(Ordering::SeqCst), 0);
```

Add a SQLite test with two sessions and three UserPromptSubmitted events per session; assert the returned map contains only each session's lowest-sequence matching record.

- [ ] **Step 2: Run port/app/adapter tests and observe RED**

Run: `cargo test -p zen-agent-ports --test runtime_state_ports_smoke`

Run: `cargo test -p zen-agent-app --test session_list_smoke`

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke`

Expected: compilation or assertion failure because list_sessions still calls scalar port methods.

- [ ] **Step 3: Implement default-safe batch port methods and SQLite set queries**

Provide default trait implementations that loop over scalar methods so non-SQLite adapters remain source-compatible, then override both methods in SQLite.

Use a `QueryBuilder<Sqlite>` `IN` query grouped by session ID for summaries. Build the first-event query with `QueryBuilder::separated` so every requested session ID is bound:

```rust
let mut query = QueryBuilder::<Sqlite>::new(
    "WITH first_match AS (SELECT session_id, MIN(sequence_no) AS sequence_no \
     FROM runtime_events WHERE event_kind = ",
);
query.push_bind(event_kind);
query.push(" AND session_id IN (");
{
    let mut ids = query.separated(", ");
    for session_id in session_ids {
        ids.push_bind(session_id.0.to_string());
    }
}
query.push(
    ") GROUP BY session_id) \
     SELECT e.event_id, e.session_id, e.sequence_no, e.event_kind, e.payload_json, e.recorded_at \
     FROM runtime_events e JOIN first_match f \
     ON f.session_id = e.session_id AND f.sequence_no = e.sequence_no \
     ORDER BY e.session_id ASC",
);
```

Change `SessionService::list_sessions` to build the ordered ID vector, await the two batch calls once each, and assemble items in session-store order. Missing summary entries use an empty summary; missing/invalid first prompt uses `新会话` through the existing formatter. Delete `first_user_prompt_text` after all call sites move.

- [ ] **Step 4: Run batch-query regression GREEN**

Run: `cargo test -p zen-agent-ports --test runtime_state_ports_smoke`

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke`

Run: `cargo test -p zen-agent-app --test session_list_smoke`

Expected: all tests pass; recording doubles observe exactly one call to each batch operation.

- [ ] **Step 5: Commit Task 7**

```powershell
git add crates/zen-agent-ports crates/zen-agent-adapters crates/zen-agent-app
git commit -m "perf(session): batch runtime projections for session lists"
```

### Task 8: Full Regression, Formatting, and Acceptance Evidence

**Files:**
- Update: `docs/superpowers/specs/2026-09-07-tui-p1-p2-remediation-design.md` status to `Implemented` after all checks pass.

**Interfaces:**
- Consumes: completed outputs of Tasks 1-7.
- Produces: formatted code, full test evidence, clean worktree, and implemented design status.

- [ ] **Step 1: Format and reject formatting drift**

Run: `cargo fmt --all -- --check`

If it reports differences, run `cargo fmt --all`, inspect `git diff`, then rerun `cargo fmt --all -- --check`.

Expected: exit code 0 with no output.

- [ ] **Step 2: Run focused TUI acceptance suite**

Run: `cargo test -p zen-agent-tui-app`

Expected: every unit, smoke, snapshot, property, and runtime fairness test passes.

- [ ] **Step 3: Run affected boundary suites**

Run: `cargo test -p zen-agent-ports --test runtime_state_ports_smoke`

Run: `cargo test -p zen-agent-adapters --test sqlite_runtime_event_store_smoke`

Run: `cargo test -p zen-agent-app --test session_list_smoke`

Run: `cargo test -p zen-agent-client --test session_list_smoke --test tui_compat_smoke`

Expected: every command exits 0 with no failed tests.

- [ ] **Step 4: Run static checks for affected crates**

Run: `cargo clippy -p zen-agent-tui-app -p zen-agent-ports -p zen-agent-adapters -p zen-agent-app -p zen-agent-client --all-targets -- -D warnings`

Expected: exit code 0 with no warnings.

- [ ] **Step 5: Update design status and commit verification evidence**

Change the design header from `**Status:** Approved for implementation planning` to `**Status:** Implemented`, then run `git diff --check` and `git status --short`.

```powershell
git add docs/superpowers/specs/2026-09-07-tui-p1-p2-remediation-design.md
git commit -m "docs: mark tui p1 p2 remediation implemented"
```

- [ ] **Step 6: Review final history and worktree**

Run: `git log --oneline -8`

Run: `git status --short`

Expected: one focused commit per task, the design status commit, and no uncommitted files.
