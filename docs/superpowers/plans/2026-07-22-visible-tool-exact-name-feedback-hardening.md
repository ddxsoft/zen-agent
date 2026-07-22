# Visible Tool Exact-Name Feedback Hardening Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Strengthen request-scoped exact-name prevention and recoverable reject feedback (`suggested_exact_names` / optional `did_you_mean`) so models that call prefixes like `native` can self-correct—without auto-rename and without changing retry budget (stays 2).

**Architecture:** Keep the v0.15.4 Option-scoped visible-tool gate and provider-id reject path. Add a pure domain helper that derives prefix-scoped suggestions from the same visible snapshot. Upgrade `TOOL_USE_EXACT_NAME_NOTE` text and extend `build_unknown_or_invisible_tool_result_json` fields/message. Never rewrite `ModelToolCall.tool_name`.

**Tech Stack:** Rust workspace; `zen-agent-domain` constants/helpers; `zen-agent-app` model completion request builder + tool reject JSON; focused smokes under `visible_tool_contract_smoke` / `tool_approval_domain_smoke`.

## Global Constraints

- Parent spec: `docs/superpowers/specs/2026-07-22-visible-tool-contract-recoverable-invalid-tool-call-design.md`
- This hardening spec: `docs/superpowers/specs/2026-07-22-visible-tool-exact-name-feedback-hardening-design.md` (Approved)
- `UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET = 2` (unchanged)
- `VISIBLE_TOOL_NAME_LIST_CAP = 64` (unchanged)
- `SUGGESTED_EXACT_NAME_LIST_CAP = 16` (new)
- No silent auto-rename / fuzzy execution / flat renaming
- `did_you_mean` is guidance only—never applied to execution
- Suggestions use the gate’s visible snapshot only (no registry re-resolve)
- Cargo target dir on every cargo command:

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
```

---

## File map

| File | Responsibility |
| --- | --- |
| `crates/zen-agent-domain/src/tool_call.rs` | `SUGGESTED_EXACT_NAME_LIST_CAP`; pure `suggested_exact_tool_names` |
| `crates/zen-agent-domain/src/lib.rs` | Re-export constant + helper |
| `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs` | Cap + helper unit assertions |
| `crates/zen-agent-app/src/app/services/model_completion_retry.rs` | Stronger `TOOL_USE_EXACT_NAME_NOTE` |
| `crates/zen-agent-app/src/app/services/tool.rs` | Extend reject JSON builder using domain helper |
| `crates/zen-agent-app/tests/visible_tool_contract_smoke.rs` | Prevention + suggestions + did_you_mean smokes |
| `docs/operations/README.md` | One-line fault note that reject JSON may include suggestions |
| `docs/plans/v0.15.4/...-implementation-evidence.md` or new evidence snippet | Record focused gate after implementation |

---

### Task 1: Domain suggestion helper + cap

**Files:**
- Modify: `crates/zen-agent-domain/src/tool_call.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs`

**Interfaces:**
- Consumes: existing `VISIBLE_TOOL_NAME_LIST_CAP` adjacency
- Produces:

```rust
pub const SUGGESTED_EXACT_NAME_LIST_CAP: usize = 16;

/// Returns (capped_names, remainder, did_you_mean).
/// `did_you_mean` is Some only when the uncapped filtered list has exactly one entry.
pub fn suggested_exact_tool_names(
    requested_name: &str,
    visible_tool_names: &[String],
) -> (Vec<String>, u32, Option<String>);
```

- [ ] **Step 1: Write failing domain tests**

In `tool_approval_domain_smoke.rs` (near existing budget/cap asserts):

```rust
use zen_agent_domain::{suggested_exact_tool_names, SUGGESTED_EXACT_NAME_LIST_CAP};

assert_eq!(SUGGESTED_EXACT_NAME_LIST_CAP, 16);

let visible = vec![
    "native.echo".to_owned(),
    "native.fs.list".to_owned(),
    "memory.recall_on_demand".to_owned(),
];
let (names, rem, did) = suggested_exact_tool_names("native", &visible);
assert_eq!(names, vec!["native.echo".to_owned(), "native.fs.list".to_owned()]);
assert_eq!(rem, 0);
assert!(did.is_none());

let single = vec!["native.fs.list".to_owned()];
let (names, rem, did) = suggested_exact_tool_names("native", &single);
assert_eq!(names, vec!["native.fs.list".to_owned()]);
assert_eq!(rem, 0);
assert_eq!(did.as_deref(), Some("native.fs.list"));

let (names, _, did) = suggested_exact_tool_names("foo", &visible);
assert!(names.is_empty());
assert!(did.is_none());

// Exact self-match excluded; underscore prefix also matches.
let mixed = vec![
    "native".to_owned(),
    "native_fs_list".to_owned(),
    "native.fs.read".to_owned(),
];
let (names, _, _) = suggested_exact_tool_names("native", &mixed);
assert_eq!(
    names,
    vec!["native_fs_list".to_owned(), "native.fs.read".to_owned()]
);
```

- [ ] **Step 2: Run red**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-domain --test tool_approval_domain_smoke suggested_exact -q
```

Expected: FAIL (missing symbol / assert).

- [ ] **Step 3: Implement**

In `tool_call.rs` next to existing caps:

```rust
pub const SUGGESTED_EXACT_NAME_LIST_CAP: usize = 16;

pub fn suggested_exact_tool_names(
    requested_name: &str,
    visible_tool_names: &[String],
) -> (Vec<String>, u32, Option<String>) {
    let dotted = format!("{requested_name}.");
    let underscored = format!("{requested_name}_");
    let filtered: Vec<String> = visible_tool_names
        .iter()
        .filter(|name| {
            name.as_str() != requested_name
                && (name.starts_with(&dotted) || name.starts_with(&underscored))
        })
        .cloned()
        .collect();
    let did_you_mean = if filtered.len() == 1 {
        filtered.first().cloned()
    } else {
        None
    };
    let remainder = filtered
        .len()
        .saturating_sub(SUGGESTED_EXACT_NAME_LIST_CAP) as u32;
    let capped = filtered
        .into_iter()
        .take(SUGGESTED_EXACT_NAME_LIST_CAP)
        .collect::<Vec<_>>();
    (capped, remainder, did_you_mean)
}
```

Export from `lib.rs` alongside `VISIBLE_TOOL_NAME_LIST_CAP`.

- [ ] **Step 4: Run green**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
```

Expected: PASS (including new asserts).

- [ ] **Step 5: Commit**

```powershell
git add -- crates/zen-agent-domain/src/tool_call.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/tool_approval_domain_smoke.rs
git commit -m "feat(domain): suggest exact tool names from visible prefix"
```

---

### Task 2: Stronger prevention note + reject JSON fields

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/model_completion_retry.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool.rs` (`build_unknown_or_invisible_tool_result_json`)
- Modify: `crates/zen-agent-app/tests/visible_tool_contract_smoke.rs`

**Interfaces:**
- Consumes: `suggested_exact_tool_names`, `SUGGESTED_EXACT_NAME_LIST_CAP`
- Produces: upgraded `TOOL_USE_EXACT_NAME_NOTE`; reject JSON with `suggested_exact_names`, `suggested_exact_names_remainder`, optional `did_you_mean`

- [ ] **Step 1: Write failing smoke asserts**

Extend / add tests in `visible_tool_contract_smoke.rs`:

**A) Prevention** — in `exact_name_hardening_is_request_scoped` (or sibling), on first request:

```rust
let note_needle = "Do not call toolset or namespace prefixes";
assert!(
    first.messages.iter().any(|m| m.content.contains(note_needle)),
    "strengthened TOOL_USE_EXACT_NAME_NOTE missing"
);
assert!(
    first.messages.iter().any(|m| m.content.contains("native") && m.content.contains("exact")),
    "note should mention native as a forbidden prefix example"
);
```

(Use the exact final constant substrings once the constant is written—assert against the constant’s public wording.)

**B) Suggestions on multi-match** — after existing `model_path_recovers_literal_native...` recovery (or dedicated test), parse tool output / second-request tool message:

```rust
let payload: serde_json::Value = serde_json::from_str(output)?;
let suggested = payload["suggested_exact_names"].as_array().expect("suggested_exact_names");
let suggested_names: Vec<&str> = suggested.iter().filter_map(|v| v.as_str()).collect();
assert!(suggested_names.iter().any(|n| *n == "native.echo" || n.starts_with("native.")));
assert!(payload.get("did_you_mean").and_then(|v| v.as_str()).is_none()
    || suggested_names.len() == 1);
// When default registry has many native.* tools, did_you_mean must be absent:
assert!(payload.get("did_you_mean").is_none() || payload["did_you_mean"].is_null());
```

Prefer asserting `did_you_mean` is absent for the default multi-tool registry path.

**C) did_you_mean unique** — unit-level already in Task 1. For app path, add a focused test that only needs the JSON builder behavior via the recovery path **or** call a `#[cfg(test)]` / pub(crate) wrapper if needed. Preferred: keep unique-case coverage in domain (Task 1) and assert app multi-match + message mentions “will not auto-rename” / “suggested_exact_names” in content:

```rust
assert!(last.content.contains("suggested_exact_names") || last.content.contains("native."));
assert!(
    last.content.contains("will not auto-rename")
        || last.content.contains("Do not use toolset")
);
```

After implementation, message string must include a stable phrase from the builder, e.g. `will not auto-rename`.

- [ ] **Step 2: Run red**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app --test visible_tool_contract_smoke exact_name -q
cargo test -p zen-agent-app --test visible_tool_contract_smoke model_path_recovers -q
```

Expected: FAIL on new substrings / missing JSON fields.

- [ ] **Step 3: Implement prevention note**

Replace constant in `model_completion_retry.rs`:

```rust
pub(crate) const TOOL_USE_EXACT_NAME_NOTE: &str =
    "Tool function names must match the provided tools list exactly. \
Do not call toolset or namespace prefixes as tool names (example: do not call `native`; \
call a full name such as `native.fs.list` if listed). Do not invent names. \
The runtime will not auto-rename tool calls.";
```

Keep `contains(TOOL_USE_EXACT_NAME_NOTE)` dedupe as-is (full-string match on the new constant).

- [ ] **Step 4: Implement reject JSON**

In `tool.rs`, update `build_unknown_or_invisible_tool_result_json`:

```rust
use zen_agent_domain::suggested_exact_tool_names;

fn build_unknown_or_invisible_tool_result_json(
    requested_name: &str,
    visible_tool_names: &[String],
) -> String {
    let (names, remainder) = /* existing visible cap logic */;
    let (suggested, suggested_remainder, did_you_mean) =
        suggested_exact_tool_names(requested_name, visible_tool_names);

    let mut message = format!(
        "`{requested_name}` is not a visible tool for this turn. \
Call a tool using an exact name from visible_tool_names. \
Do not use toolset labels or prefixes as tool names."
    );
    if !suggested.is_empty() {
        message.push_str(" Prefer one of suggested_exact_names.");
    }
    if did_you_mean.is_some() {
        message.push_str(
            " If did_you_mean is set, emit that exact name on the next tool call; \
the runtime will not auto-rename.",
        );
    }

    let mut body = serde_json::json!({
        "error": "unknown_or_invisible_tool",
        "message": message,
        "requested_tool_name": requested_name,
        "visible_tool_names": names,
        "visible_tool_names_remainder": remainder,
        "suggested_exact_names": suggested,
        "suggested_exact_names_remainder": suggested_remainder,
        "contract_kind": "unknown_or_invisible_tool"
    });
    if let Some(name) = did_you_mean {
        body["did_you_mean"] = serde_json::Value::String(name);
    }
    body.to_string()
}
```

Do **not** change `persist_unknown_or_invisible_tool_reject` control flow; it already merges this JSON.

- [ ] **Step 5: Run green focused**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app --test visible_tool_contract_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke invalid_model_tool_call -q
```

Expected: all visible_tool_contract tests PASS; empty-name fail-closed still PASS.

- [ ] **Step 6: Commit**

```powershell
git add -- crates/zen-agent-app/src/app/services/model_completion_retry.rs crates/zen-agent-app/src/app/services/tool.rs crates/zen-agent-app/tests/visible_tool_contract_smoke.rs
git commit -m "feat(app): harden exact-name note and suggestion feedback"
```

---

### Task 3: Evidence + ops note + budget regression lock

**Files:**
- Modify: `docs/operations/README.md` (fault section for `native`)
- Modify or append: `docs/plans/v0.15.4/2026-07-22-zen-agent-v0.15.4-implementation-evidence.md` **or** create `docs/plans/v0.15.4/2026-07-22-zen-agent-exact-name-feedback-hardening-evidence.md`
- Modify: `docs/quality/test-coverage-matrix.md` (one follow-up row or extend v0.15.4 row)
- Modify: `docs/superpowers/specs/2026-07-22-visible-tool-exact-name-feedback-hardening-design.md` (Status → Approved / Implemented)

**Interfaces:**
- Consumes: Tasks 1–2 green
- Produces: operator-visible docs + evidence counts

- [ ] **Step 1: Run full focused gate and record counts**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-domain --test tool_approval_domain_smoke -q
cargo test -p zen-agent-app --test visible_tool_contract_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q -- --test-threads=1
cargo test -p zen-agent-app --test tool_approval_runtime_smoke policy_rejected_tool_records -q
cargo fmt --all -- --check
git diff --check
```

Record `ok. N passed; 0 failed` lines. Assert budget tests still fail-closed at 3rd reject (existing smoke names containing `budget`).

- [ ] **Step 2: Docs**

Ops fault section add 1–2 bullets:

- Reject tool_result may include `suggested_exact_names` / optional `did_you_mean` (guidance only; no auto-rename).
- Budget still 2 per turn.

Evidence file: list commits, gate table, Non-Goals restated, workspace gates NOT RUN.

- [ ] **Step 3: Commit**

```powershell
git add -- docs/operations/README.md docs/plans/v0.15.4 docs/quality/test-coverage-matrix.md docs/superpowers/specs/2026-07-22-visible-tool-exact-name-feedback-hardening-design.md
git commit -m "docs: record exact-name feedback hardening evidence"
```

---

## Spec coverage checklist

| Spec requirement | Task |
| --- | --- |
| Stronger request-scoped note (forbid `native` prefix) | Task 2 |
| Description suffix retained | Task 2 (no change / preserve) |
| `suggested_exact_names` + remainder cap 16 | Task 1 + 2 |
| `did_you_mean` only when unique; never execute rename | Task 1 + 2 |
| Budget stays 2 | Task 3 regression + Global Constraints |
| No flat naming / no fuzzy rename | Global Constraints |
| Operator `tool:` / empty name / policy deny unchanged | Task 2–3 regressions |
| Ops + evidence | Task 3 |

## Placeholder scan

No TBD steps. Helper signature, note string, JSON fields, and commands are explicit.

## Type consistency

- Helper: `suggested_exact_tool_names(requested, visible) -> (Vec<String>, u32, Option<String>)`
- Cap: `SUGGESTED_EXACT_NAME_LIST_CAP = 16`
- Fields: `suggested_exact_names`, `suggested_exact_names_remainder`, `did_you_mean`
- Budget constant remains `UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET = 2`

---

## Execution handoff

Plan saved to:

- `docs/superpowers/plans/2026-07-22-visible-tool-exact-name-feedback-hardening.md`
- mirror: `docs/plans/v0.15.4/2026-07-22-visible-tool-exact-name-feedback-hardening.md`

**Two execution options:**

1. **Subagent-Driven (recommended)** — fresh subagent per task + review between tasks  
2. **Inline Execution** — this session with `executing-plans`

Which approach?
