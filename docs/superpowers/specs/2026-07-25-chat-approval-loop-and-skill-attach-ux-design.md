# Chat Approval Loop And Skill Attach UX Design

> Date: 2026-07-25  
> Status: **Approved** (2026-07-25; scope P0 + P1)  
> Implementation plan: `docs/superpowers/plans/2026-07-25-chat-approval-loop-and-skill-attach-ux.md`  
> Inputs: operator field session converting markdown→docx via `zen chat --skill docx`; scan Block on oversized OOXML XSDs; REPL `/approve` vs multi-step shell approvals; `prompt.turn_busy` after external approve  
> Non-scope (deferred P2): session-level shell auto-approve / global auto-approve

## 1. Goal

Close two operator gaps without weakening fail-closed approval or the 64 KiB skill linked-file scan limit:

1. **P0 — Chat / approval loop:** Multi-step `native.shell.run` approvals are operable in REPL and CLI without losing the next pending id, confusing `task_id` with `approval_request_id`, or leaving a stale turn lock (`prompt.turn_busy`).
2. **P1 — Skill attach UX:** Packages like `docx` that ship large read-only OOXML schemas can attach as prompt context via a **profile-scoped external assets** convention; slash `/skill` misuse and catalog Warn vs Block messaging stop misleading operators.

Success criteria:

1. REPL: after `/approve`, if the session still has a PENDING approval, the next id (and command/tool preview) is printed and stored as `latest_approval_request_id`; `no pending approval` only when the service has none.
2. CLI `zen approve`: when the approved request succeeds but the task remains `WAITING_APPROVAL`, output includes `next_approval_request_id` + preview; `task_id` is labeled as not valid for `zen approve`.
3. OneShot `zen chat …` on approval prints actionable next steps (`zen approve <id>` and optional `zen chat --session-id <sid>`).
4. `prompt.turn_busy` surfaces as a typed operator category with an `interrupt-session` hint; interrupt / approval-continuation paths clear `active_by_session` so a later `SubmitPrompt` works.
5. With schemas under `<profile>/skill-assets/<skill-name>/`, `docx`-class packages reach `scan_verdict: Warn` (not Block) and `--skill docx` emits `SkillContextAttached`.
6. `/skill docx "…prompt…"` errors instead of registering a bogus skill name; catalog/inspect copy distinguishes Warn (attachable) from Block (not attachable).

## 2. Motivation (field evidence)

- `--skill docx` produced `SkillContextSkipped` / `scan_verdict: Block` because five ISO OOXML XSDs exceed `MAX_SKILL_FILE_BYTES` (65536) under `scripts/office/schemas/`.
- Manual relocation to `.zen-agent/skill-assets/docx-schemas` + validator path fix yielded `Warn`, `SkillContextAttached`, `skill context: OK`.
- OneShot chat printed `approval_request_id` and exited; each new shell command needed a new approval.
- `zen approve` returned `APPROVED` with `task_state: WAITING_APPROVAL` (next pending already exists). Operators then approved `task_id` → `approval request not found`.
- REPL `/approve` cleared local id → second `/approve` printed `no pending approval` while `inspect-session` still showed PENDING.
- Re-prompt on the same session after external approve → `prompt.turn_busy` with `category: unknown`.
- `/skill docx "把 … 转成 Word"` was parsed as Add with the entire remainder as the skill name; no prompt was submitted (looked “stuck”).

## 3. Non-Goals

- No global “auto-approve all tools” switch.
- No session-wide shell auto-approve or remembered-by-tool-name-only policy (P2).
- No raise of global `MAX_SKILL_FILE_BYTES`.
- No change to autonomy levels as a substitute for chat tool approval.
- No TUI dashboard redesign in this slice (CLI + `zen chat` REPL only unless a shared formatter is trivial to reuse).
- No requirement to vendor Anthropic/Codex docx packages into the repo; document the profile layout operators must use.

## 4. Design

### 4.1 P0 — REPL approval cursor sync

In `bins/zen-agent-cli/src/chat_repl.rs` (and any shared approve helper used by slash commands):

After a successful `respond_approval`:

1. Fetch session snapshot (or lightweight “latest approval for session” API already used by inspect).
2. If `latest_approval_state == PENDING` and `latest_approval_id` is non-empty:
   - set `state.latest_approval_request_id = Some(id)`;
   - print `next_approval_request_id`, `command` / tool summary when present.
3. Else clear `latest_approval_request_id` and only then allow `no pending approval` on a bare `/approve`.

`/approve <explicit-id>` remains supported and still refreshes the cursor from the session after completion.

### 4.2 P0 — CLI approve / OneShot messaging

**`zen approve` output** (`run_approve_command*` / format helpers in CLI lib):

- Keep existing `approval_request_id`, `approval_state`, `task_id`, `task_state`.
- If approved and task still waiting approval, append:
  - `next_approval_request_id: …`
  - `next_command:` or equivalent preview from session projection when available
  - one-line hint: `task_id is not an approval id; use next_approval_request_id with zen approve`
- Label `task_id` clearly (e.g. `task_id (not for zen approve): …`) without breaking existing field parsers that key on `task_id:` — prefer adding new lines rather than renaming the key if smoke tests depend on exact keys; add the warning line adjacent.

**OneShot** (`ChatIoMode::OneShot` in `submit_and_stream_once`):

When an approval id is emitted, also print stderr hints:

```text
next: zen approve <approval_request_id>
or:  zen chat --session-id <session_id>
```

No behavior change to approval policy.

### 4.3 P0 — `prompt.turn_busy` operator surface and turn cleanup

1. **Error classification:** In `format_operator_error`, map messages containing `prompt.turn_busy` to category `turn`. Message body must include the stable token `prompt.turn_busy` and an operator hint: `zen interrupt-session <session_id>` (session id from context when available; otherwise omit the id placeholder and keep the subcommand name).
2. **Lifecycle:** Add/extend regression coverage that:
   - a session with a stale `active_by_session` entry returns `prompt.turn_busy` on `SubmitPrompt`;
   - `InterruptSession` (and approval-continuation terminal paths that should end the turn) clear the registry entry;
   - a subsequent `SubmitPrompt` succeeds.
3. Do not invent a silent auto-interrupt on every busy error in v1 of this design; explicit interrupt remains the recovery tool, with clearer messaging.

### 4.4 P1 — External skill assets (profile convention)

**Convention (no new frontmatter required for v1):**

| Path | Role |
| --- | --- |
| `<profile>/skills/<name>/` | Skill package root (scanned) |
| `<profile>/skill-assets/<name>/` | Optional external assets for that skill name (not scanned as package linked files) |

Rules:

- Scanner / `collect_linked_files` only walks the package directory; it must not recurse into `skill-assets/`.
- **Canonical layout:** `skills/<name>/` ↔ `skill-assets/<name>/` (same directory name). Example: `skills/docx/` ↔ `skill-assets/docx/` (schemas may live at `skill-assets/docx/schemas/...`).
- Package scripts resolve: `profile_root / "skill-assets" / <name> / …` from the skill package root (walk up to profile). Field workaround that used `skill-assets/docx-schemas/` should be migrated to `skill-assets/docx/` for consistency.
- Reject path escape: resolved external assets must stay under `profile_root / "skill-assets"`.
- Document operator migration: move oversized trees out of `skills/<name>/` into `skill-assets/<name>/`, update script paths, re-run `zen skill-packages inspect <name>`.

Out of v1: `SKILL.md` frontmatter `external_assets` for non-mirrored names.

### 4.5 P1 — Catalog / inspect honesty for Warn

- `evaluate_skill_package_attachment` already attaches on Warn; inspect/list readiness must not present Warn packages as if they were Block.
- Align `attach_decision` / reason messaging so `skill.package.script_warning` means “review scripts; prompt context may still attach”, not “skipped = cannot attach”.
- `zen skills explain`: summary for Warn should not read like scan Block; reserve “blocked by scan” for `SkillPackageScanVerdict::Block`.

### 4.6 P1 — REPL `/skill` parsing

In slash / `parse_skill_directive` path used by REPL:

- `/skill` → list status (unchanged).
- `/skill <name>` → name must be a single token (no whitespace). If extra tokens after name → **error** with hint: enable with `/skill <name>`, then send the prompt as a normal line.
- `/skill -<name>` → remove (name single token).
- Do not Add a skill whose name contains whitespace or embedded quotes from a mistaken prompt.

## 5. Testing

| Area | Evidence |
| --- | --- |
| REPL approve cursor | Unit/integration: after approve, mock session with new PENDING → next id printed and stored |
| CLI approve next id | CLI smoke: format or command output contains `next_approval_request_id` when waiting |
| OneShot hints | Assert stderr contains approve / session-id hints when approval emitted |
| turn_busy category | `format_operator_error("…prompt.turn_busy…")` category assertion |
| turn cleanup | App/service smoke: interrupt clears busy; second submit ok |
| External assets scan | Adapter smoke: oversized file under `skill-assets/docx/` does not Block package; same file under `skills/docx/` still Blocks |
| `/skill` misuse | Chat REPL unit: `/skill docx "hello"` → error, active skills unchanged |
| Catalog Warn copy | Projection/explain smoke: Warn ≠ “blocked by scan” |

## 6. Rollout / docs

- Short operator note under `docs/operations/` (or add a section to an existing chat/skills guide): approval multi-step UX, interrupt recovery, skill-assets layout for docx-like packages.
- Do not commit local `.zen-agent/skill-assets` contents as product source unless the repo already vendors skills; prefer documenting the layout.

## 7. Open points resolved by this approval

| Point | Decision |
| --- | --- |
| Scope | P0 + P1 only |
| Global auto-approve | Out of scope |
| External assets | Profile convention under `skill-assets/`; no required new frontmatter in v1 |
| Raise 64 KiB limit | No |

## 8. Implementation plan

After this spec is reviewed and marked approved, create:

`docs/superpowers/plans/2026-07-25-chat-approval-loop-and-skill-attach-ux.md`

via `writing-plans`, with TDD-sized tasks for P0 then P1.
