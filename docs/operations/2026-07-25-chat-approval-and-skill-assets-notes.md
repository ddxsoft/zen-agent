# Chat Approval Loop And Skill-Assets Notes

## Scope

Operator notes for multi-step chat tool approvals and filesystem skill packages that need large read-only assets (for example OOXML schemas for `docx`). This does **not** add global auto-approve.

## Multi-step approve

Each `native.shell.run` (and similar gated tools) needs its own approval.

1. Always approve with **`approval_request_id`** (or REPL `/approve` / `/approve <id>`).
2. Never pass **`task_id`** to `zen approve` — it is not an approval id.
3. After `zen approve` succeeds, if the task is still `WAITING_APPROVAL`, read **`next_approval_request_id`** (and any command preview) and approve that id next.

Example:

```text
zen approve <approval_request_id>
# if output shows next_approval_request_id: …
zen approve <next_approval_request_id>
```

## REPL and OneShot

- In `zen chat` REPL, `/approve` refreshes the local approval cursor from the session. A bare `/approve` prints `no pending approval` only when the service has none.
- OneShot `zen chat …` that stops on approval prints follow-up hints such as:
  - `zen approve <approval_request_id>`
  - `zen chat --session-id <session_id>` to continue in REPL

## `prompt.turn_busy`

If submit returns `prompt.turn_busy` (category `turn`), clear the in-memory turn lock:

```text
zen interrupt-session <session_id>
```

Then resume or submit again as needed. Prefer interrupt over starting a duplicate session when the busy lock is stale after external approve / reconnect.

**Follow-up (not in this slice):** approval-continuation / terminal turn paths should also clear `TurnCancellationRegistry.active_by_session` so operators are less likely to need an explicit interrupt after multi-step approve.

## Skill packages vs skill-assets

Profile layout:

```text
<profile>/.zen-agent/skills/<name>/          # scanned package (SKILL.md + linked files)
<profile>/.zen-agent/skill-assets/<name>/    # large read-only extras outside the package scan
```

Rules:

1. Keep the attachable package under `skills/<name>/`. Scripts may yield `scan_verdict: Warn` and remain attachable; inspect should show `attach_decision: attachable` with `reason_code: skill.package.script_warning` when appropriate.
2. Move oversized schemas (or other files over the linked-file byte limit) **out of** the package tree into `skill-assets/<name>/`. Do not raise the global scan size limit.
3. After relocating assets, re-run inspect / attach (`zen skill … inspect` or chat with `--skill <name>`) and confirm `Warn` (not `Block`) plus `SkillContextAttached` / skill context OK.

Migrate a field workaround named like `skill-assets/docx-schemas` to the canonical `skill-assets/docx/` when documenting or copying layouts.

## `/skill` usage

In REPL / interactive chat:

1. `/skill <name>` — add the skill to the active set (single token only).
2. `/skill -<name>` — remove.
3. `/skill` — list active skills.
4. Put the **prompt on the next line** (or submit separately). Do **not** write `/skill docx "convert this…"`.

Extra tokens after the skill name are rejected with a usage message and do not mutate the active skill set. Discovery subcommands (`/skill recommend …`, `/skill explain …`, `/skill feedback …`) remain separate.
