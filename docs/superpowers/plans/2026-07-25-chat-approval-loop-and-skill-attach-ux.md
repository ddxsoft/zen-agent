# Chat Approval Loop And Skill Attach UX Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Make multi-step chat approvals operable (REPL cursor + CLI next-id + turn_busy clarity/cleanup) and make Warn skill packages honestly attachable with safe `/skill` parsing and documented `skill-assets/<name>/` layout.

**Architecture:** Keep approval policy fail-closed. After `respond_approval`, refresh session projection for the next PENDING id in CLI and REPL. Classify `prompt.turn_busy` as `category: turn` and prove interrupt clears `active_by_session`. For skills, stop deriving inspect `attach_decision` solely from `reason_code == Ready` (Warn/script_warning must remain attachable when `is_attachable`); reject whitespace skill names in REPL `/skill`; document profile `skill-assets/<name>/` (scanner already only walks the package dir).

**Tech Stack:** Rust workspace — `zen-agent-cli` (`chat_repl.rs`, `lib.rs`), `zen-agent-client` (`chat_session.rs`), `zen-agent-app` (extensions workflow/catalog, session cancellation), existing CLI/app/adapters smokes; Cargo target on E:.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-07-25-chat-approval-loop-and-skill-attach-ux-design.md` (Approved)
- No global auto-approve; no raise of `MAX_SKILL_FILE_BYTES` (65536)
- External assets canonical path: `skills/<name>/` ↔ `skill-assets/<name>/` under profile
- Prefer additive CLI output fields; keep existing `task_id:` / `approval_request_id:` keys for parsers
- Every cargo invocation:

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
```

---

## File map

| File | Responsibility |
| --- | --- |
| `bins/zen-agent-cli/src/lib.rs` | `format_operator_error`; `run_approval_command` next-id formatting |
| `bins/zen-agent-cli/src/chat_repl.rs` | REPL `/approve` cursor refresh; OneShot approval hints; `/skill` misuse errors |
| `crates/zen-agent-client/src/chat_session.rs` | `parse_skill_directive` single-token names (if shared with REPL) |
| `crates/zen-agent-app/src/extensions/workflow.rs` | `attach_decision` for Warn/script_warning |
| `crates/zen-agent-app/src/extensions/catalog_projection.rs` | Explain summaries already Block-only for “blocked by scan”; add Warn-friendly wording if needed |
| `crates/zen-agent-app/src/session/cancellation.rs` + interrupt workflow | Ensure interrupt clears busy; regression |
| `bins/zen-agent-cli/tests/cli_smoke.rs` | Operator error + approve format + skill slash tests |
| `crates/zen-agent-app/tests/*` / adapters skill catalog smoke | Attach decision + external assets documentation smoke |
| `docs/operations/…` | Short operator note |

---

### Task 1: Classify `prompt.turn_busy` as `category: turn`

**Files:**
- Modify: `bins/zen-agent-cli/src/lib.rs` (`format_operator_error`)
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs` (near existing `format_operator_error` tests ~2757)

**Interfaces:**
- Consumes: `format_operator_error(message: &str) -> String`
- Produces: when message contains `prompt.turn_busy`, output starts with `category: turn` and includes hint text `zen interrupt-session`

- [ ] **Step 1: Write the failing test**

In `cli_smoke.rs`, add:

```rust
#[test]
fn format_operator_error_maps_turn_busy() {
    let rendered = zen_agent_cli::format_operator_error(
        "RPC failed (Internal error): prompt.turn_busy",
    );
    assert!(rendered.contains("category: turn"), "{rendered}");
    assert!(rendered.contains("prompt.turn_busy"), "{rendered}");
    assert!(rendered.contains("zen interrupt-session"), "{rendered}");
}
```

- [ ] **Step 2: Run test to verify it fails**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-cli --test cli_smoke format_operator_error_maps_turn_busy -q
```

Expected: FAIL (category still `unknown` or `runtime`; no interrupt hint).

- [ ] **Step 3: Minimal implementation**

In `format_operator_error`, **before** the `approval` / generic branches, add:

```rust
} else if message.contains("prompt.turn_busy") {
    "turn"
```

Then append the hint into the returned string when category is `turn`, e.g.:

```rust
if category == "turn" {
    format!(
        "category: {category}\nerror: {message}\nhint: zen interrupt-session <session_id>\n"
    )
} else {
    format!("category: {category}\nerror: {message}\n")
}
```

Keep other categories unchanged. Order matters: check `prompt.turn_busy` before `message.contains("approval")` is irrelevant; check before `"task" || "session"` so busy is not swallowed as `runtime` only if those substrings appear—prefer an early dedicated `prompt.turn_busy` arm at the top of the if-chain.

- [ ] **Step 4: Run test to verify it passes**

Same cargo command as Step 2. Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "fix(cli): classify prompt.turn_busy as category turn"
```

---

### Task 2: CLI `zen approve` prints `next_approval_request_id` when still waiting

**Files:**
- Modify: `bins/zen-agent-cli/src/lib.rs` (`run_approval_command`)
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs` and/or a pure formatter unit test in `lib.rs` tests module if fetching session is hard to unit-test

**Interfaces:**
- Consumes: `client::respond_approval` → `ApprovalResponseSnapshot` (has `session_id`, `task_lifecycle_state`)
- Produces: formatted string may include `next_approval_request_id:` and `hint: task_id is not an approval id...` when lifecycle is still waiting approval

- [ ] **Step 1: Extract a pure formatter (TDD)**

Add a testable helper:

```rust
pub fn format_approval_command_output(
    snapshot: &client::ApprovalResponseSnapshot,
    next_pending: Option<(&str, Option<&str>)>,
) -> String
```

where `next_pending` is `(approval_id, optional command preview)`.

Failing test:

```rust
#[test]
fn format_approval_output_includes_next_pending_when_waiting() {
    let snapshot = client::ApprovalResponseSnapshot {
        approval_request_id: "a1".into(),
        approval_state: "APPROVED".into(),
        task_id: "t1".into(),
        task_lifecycle_state: "WAITING_APPROVAL".into(),
        session_id: "s1".into(),
        turn_id: "u1".into(),
        tool_call_id: "c1".into(),
        request_id: "r1".into(),
    };
    let out = zen_agent_cli::format_approval_command_output(
        &snapshot,
        Some(("a2", Some("where pandoc"))),
    );
    assert!(out.contains("approval_request_id: a1"));
    assert!(out.contains("task_id: t1"));
    assert!(out.contains("next_approval_request_id: a2"));
    assert!(out.contains("next_command: where pandoc"));
    assert!(out.contains("task_id is not an approval id"));
}
```

(Adjust struct path/fields to match current `zen_agent_cli::client` re-exports.)

- [ ] **Step 2: Run test — expect FAIL** (helper missing).

- [ ] **Step 3: Implement formatter + wire `run_approval_command`**

After `respond_approval`, if `task_lifecycle_state` indicates waiting approval (match case-insensitive `WAITING_APPROVAL`):

```rust
let next = client::fetch_session_snapshot(endpoint.clone(), snapshot.session_id.clone())
    .await
    .ok()
    .and_then(|session| {
        let id = session.latest_approval_request_id; // use actual field names from SessionDiagnostics/GetSession mapping used by inspect
        let state = session.latest_approval_request_state;
        if state.eq_ignore_ascii_case("PENDING") && !id.is_empty() {
            Some((id, session.command_preview_or_equivalent))
        } else {
            None
        }
    });
```

Use the real session snapshot field names already used by `format_diagnostics` / inspect (`latest_approval_id` vs `latest_approval_request_id` — read current client mapping and match). Pass into `format_approval_command_output`.

Always keep lines:

```text
approval_request_id: …
approval_state: …
task_id: …
task_state: …
```

- [ ] **Step 4: Run focused CLI tests — PASS**

```powershell
cargo test -p zen-agent-cli --test cli_smoke format_approval_output_includes_next_pending -q
```

- [ ] **Step 5: Commit**

```powershell
git commit -m "feat(cli): surface next pending approval after approve"
```

---

### Task 3: REPL `/approve` refreshes pending cursor

**Files:**
- Modify: `bins/zen-agent-cli/src/chat_repl.rs` (`respond_to_latest_approval`)
- Test: unit test in `chat_repl` module or CLI smoke that drives approve helper with a fake session fetch — prefer extracting `fn refresh_approval_cursor_from_session(...)` for pure testing

**Interfaces:**
- Consumes: session snapshot latest PENDING id + command
- Produces: updates `ChatRuntimeState.latest_approval_request_id`; stderr lines `next_approval_request_id:` / never `no pending approval` while PENDING exists

- [ ] **Step 1: Failing test** for cursor refresh helper:

```rust
#[test]
fn refresh_approval_cursor_keeps_next_pending() {
    let mut latest = Some("old".to_owned());
    let message = refresh_approval_cursor(
        &mut latest,
        Some(("new-id", Some("pandoc --version"))),
    );
    assert_eq!(latest.as_deref(), Some("new-id"));
    assert!(message.contains("next_approval_request_id: new-id"));
}
```

```rust
#[test]
fn refresh_approval_cursor_clears_when_none() {
    let mut latest = Some("old".to_owned());
    let message = refresh_approval_cursor(&mut latest, None);
    assert!(latest.is_none());
    assert!(message.is_empty() || !message.contains("next_approval_request_id"));
}
```

- [ ] **Step 2: Run — FAIL**

- [ ] **Step 3: Implement** `refresh_approval_cursor` and call it at end of `respond_to_latest_approval` after successful respond, using `fetch_session_snapshot(state.endpoint, state.session_id)`. Bare `/approve` with `latest_approval_request_id == None` still prints `no pending approval` **only** after refresh confirms no PENDING (optional: if None locally, fetch once before saying no pending).

- [ ] **Step 4: PASS + commit**

```powershell
git commit -m "fix(chat): keep REPL approval cursor on next pending"
```

---

### Task 4: OneShot approval hints

**Files:**
- Modify: `bins/zen-agent-cli/src/chat_repl.rs` (`submit_and_stream_once`)
- Test: prefer a small unit that formats the hint string; or CLI smoke if already streaming-tested

- [ ] **Step 1: Failing test**

```rust
#[test]
fn oneshot_approval_hint_mentions_approve_and_session() {
    let hint = format_oneshot_approval_hint("apr-1", "sess-1");
    assert!(hint.contains("zen approve apr-1"));
    assert!(hint.contains("zen chat --session-id sess-1"));
}
```

- [ ] **Step 2: FAIL → implement → PASS**

When writing `approval_request_id: …` to stderr in `submit_and_stream_once`, also write the hint (session id from `state.session_id`).

- [ ] **Step 3: Commit**

```powershell
git commit -m "feat(chat): print OneShot approve and session follow-up hints"
```

---

### Task 5: Interrupt clears stale turn (regression)

**Files:**
- Modify if needed: `crates/zen-agent-app/src/session/cancellation.rs`, `session/workflow/resume_interrupt.rs`, submit_prompt registration cleanup
- Test: `crates/zen-agent-app/tests/turn_cancellation_smoke.rs` (already asserts `prompt.turn_busy`)

**Interfaces:**
- Consumes: `TurnCancellationRegistry::register` / interrupt path
- Produces: after interrupt, `register` for same session succeeds

- [ ] **Step 1: Read existing `turn_cancellation_smoke.rs` and registry `unregister` / interrupt hooks. Write failing test if gap exists:**

```rust
#[tokio::test]
async fn interrupt_session_clears_turn_busy_for_next_submit() {
    // 1) register active turn for session S
    // 2) second register → prompt.turn_busy
    // 3) interrupt_session(S) (or registry equivalent used by InterruptSession)
    // 4) register again → Ok
}
```

If interrupt already clears and a test exists, extend coverage to the SubmitPrompt app path instead; do not duplicate blindly.

- [ ] **Step 2: FAIL only if product bug remains; then fix minimal cleanup on interrupt / terminal winner paths.**

- [ ] **Step 3: PASS + commit**

```powershell
git commit -m "fix(session): ensure interrupt clears active turn busy state"
```

---

### Task 6: Inspect/summary `attach_decision` honest for Warn

**Files:**
- Modify: `crates/zen-agent-app/src/extensions/workflow.rs` (`build_skill_package_summary_snapshot` and inspect twin ~364)
- Test: `crates/zen-agent-app/tests/skill_package_management_smoke.rs` or `skill_catalog_projection_smoke.rs`

**Interfaces:**
- Consumes: `package.is_attachable`, `runtime_state`, scan verdict
- Produces: `attach_decision == "attachable"` when `is_attachable && runtime_state != "disabled"`, even if `reason_code` is `skill.package.script_warning`

- [ ] **Step 1: Failing test** — construct/load a Warn package with scripts, assert summary/inspect `attach_decision` is `attachable` (or new wording from spec: not implying Block). Prefer asserting:

```rust
assert_eq!(summary.attach_decision, "attachable");
assert_eq!(summary.reason_code, "skill.package.script_warning");
```

- [ ] **Step 2: FAIL** (today `attach_decision` is `skipped` whenever reason ≠ Ready).

- [ ] **Step 3: Change**

```rust
let attach_decision = if state.runtime_state == "disabled" || !package.is_attachable {
    "skipped".to_owned()
} else {
    "attachable".to_owned()
};
```

Apply in both summary and inspect builders that share the bug. Keep `reason_code` classification unchanged so ScriptWarning still surfaces.

- [ ] **Step 4: PASS + commit**

```powershell
git commit -m "fix(skills): mark Warn packages attachable in inspect summaries"
```

---

### Task 7: REPL `/skill` rejects extra tokens

**Files:**
- Modify: `crates/zen-agent-client/src/chat_session.rs` (`parse_skill_directive`) **and/or** `bins/zen-agent-cli/src/chat_repl.rs` slash handler
- Test: `crates/zen-agent-client/tests/chat_session_smoke.rs` and/or CLI chat unit tests

**Interfaces:**
- Consumes: raw `/skill …` line
- Produces: Add only for single-token names; extra tokens → error message (not Add)

- [ ] **Step 1: Failing test**

```rust
#[test]
fn parse_skill_directive_rejects_prompt_tail() {
    assert!(parse_skill_directive("/skill docx \"convert this\"").is_err_or_invalid());
    // Prefer returning Result or a Directive::Invalid { message } — match existing style.
}
```

If today `parse_skill_directive` returns `Option<SkillDirective>` only, extend to return `Result` **or** handle rejection in REPL before `apply_directive`:

```rust
#[test]
fn skill_slash_with_extra_tokens_does_not_add() {
    let mut skills = ActiveSkillSet::default();
    let outcome = apply_skill_slash(&mut skills, "/skill docx convert please");
    assert!(outcome.message.contains("usage:") || outcome.message.contains("extra"));
    assert!(skills.as_slice().is_empty());
}
```

- [ ] **Step 2: FAIL → implement single-token check → PASS**

Rules:
- `/skill` → list
- `/skill name` → Add `name` if no whitespace in name
- `/skill name rest…` → error, no mutate
- `/skill -name` → Remove

- [ ] **Step 3: Commit**

```powershell
git commit -m "fix(chat): reject /skill lines that include a prompt tail"
```

---

### Task 8: Operator docs for approval loop + skill-assets

**Files:**
- Create or update: `docs/operations/2026-07-25-chat-approval-and-skill-assets-notes.md` (or a section in an existing chat/skills operator guide if one already covers REPL)

**Content must include:**
1. Multi-step approve: use `approval_request_id` / `next_approval_request_id`, never `task_id`
2. REPL `/approve` refreshes cursor; OneShot follow-up commands
3. `prompt.turn_busy` → `zen interrupt-session <session_id>`
4. Layout: `skills/<name>/` vs `skill-assets/<name>/`; migrate oversized schemas out of the package; re-`inspect`
5. `/skill name` then separate prompt line

- [ ] **Step 1: Write the doc**
- [ ] **Step 2: Commit**

```powershell
git commit -m "docs(operations): chat approval loop and skill-assets layout"
```

---

## Spec coverage check

| Spec item | Task |
| --- | --- |
| §4.1 REPL cursor | Task 3 |
| §4.2 CLI next id + task_id hint | Task 2 |
| §4.2 OneShot hints | Task 4 |
| §4.3 turn category + interrupt cleanup | Tasks 1, 5 |
| §4.4 skill-assets convention | Task 8 (docs); scanner already package-scoped — no scanner change unless a regression test is added in Task 6/8 |
| §4.5 Warn attach honesty | Task 6 |
| §4.6 `/skill` parsing | Task 7 |

Optional hardening (only if Task 8 review asks): adapters smoke proving a file under `skill-assets/docx/` does not affect package scan — add under Task 6 as extra assert in filesystem catalog smoke with temp dirs.

---

## Execution handoff

Plan complete and saved to `docs/superpowers/plans/2026-07-25-chat-approval-loop-and-skill-attach-ux.md`.

**Two execution options:**

1. **Subagent-Driven (recommended)** — fresh subagent per task, review between tasks  
2. **Inline Execution** — execute in this session with `executing-plans` checkpoints  

Which approach?
