# Zen Skill Creator (Lite) Design

> Date: 2026-08-06
> Status: **Approved in conversation** (2026-08-06; same-name replace; lite / no EXECUTABLES)
> Related: profile skills under `.zen-agent/skills/`, authoring create/check/dry-run, tech-briefing-lite budget patterns

## 1. Goal

Replace the Anthropic/Claude-oriented `skill-creator` package with a **new** zen-agent-native skill that helps operators and models author **lightweight prompt/context skill packages** that work under `zen chat` / TUI `/skill` attachment.

Success criteria:

1. Profile path `.zen-agent/skills/skill-creator/` is discoverable and attachable via `/skill skill-creator`.
2. Following the skill produces a valid lite package (`SKILL.md` + optional `scripts/` / `references/` / `assets|output/`) with no `EXECUTABLES.json`.
3. Validation uses zen authoring surfaces: `zen skills create|check|dry-run`.
4. No dependency on Anthropic eval-viewer, Claude graders, or Claude-only frontmatter rules.

## 2. Motivation

The existing `.zen-agent/skills/skill-creator` package is built for Claude Code / Anthropic skill workflows:

- Frontmatter validation rejects zen fields (`version`, `category`, `tags`, `platforms`).
- Eval loop (`run_eval`, agents/grader, eval-viewer) does not map to zen session tools or budgets.
- Guidance references Claude tools and packaging flows, not zen profile discovery or authoring reason codes.

zen-agent already has filesystem skill packages, authoring create/check/dry-run, and budget-sensitive patterns (e.g. `tech-briefing-lite`). Operators need a creator skill aligned with that contract.

## 3. Decisions (locked)

| Topic | Choice |
| --- | --- |
| Strategy | **New package**, do not adapt Anthropic sources in place |
| Name / path | Same name replace: `.zen-agent/skills/skill-creator/` |
| Old package | Move out of `skills/` scan roots → `.zen-agent/_archive/skill-creator-anthropic/` |
| Scope v1 | **Lite**: prompt/context packages only |
| Executables | **Out of scope** for v1 (no `EXECUTABLES.json` wizard) |
| Validation source of truth | `zen skills check` / `dry-run`; optional local frontmatter script aligned to zen (stdlib-only parser; no PyYAML) |
| Runtime / CLI code | **No** changes to app/adapters/CLI business logic in this work |

## 4. Non-Goals (v1)

- `EXECUTABLES.json` / executable skill authoring
- Anthropic eval-viewer, `run_loop`, grader/comparator agents
- Marketplace, remote templates, `--force` / `--overwrite` create flags
- Deep integration with skill feedback / recommend beyond mentioning them as optional next steps
- Changing skill catalog, authoring service, or CLI parsers

## 5. Package layout (this skill)

```text
.zen-agent/skills/skill-creator/
  SKILL.md
  references/
    zen-skill-package.md      # discovery paths, frontmatter, authoring CLI
    writing-guide.md          # description triggering, budget-friendly body
  scripts/
    validate_frontmatter.py   # offline fast check; zen-aligned fields
```

Must **not** include: `EXECUTABLES.json`, eval-viewer, agents/, Anthropic `package_skill` / `run_eval` pipelines.

## 6. Generated skill shape (lite)

Default install root: `.zen-agent/skills/<name>/` (profile).  
Optional: `<workspace>/skills/<name>/` when the user chooses workspace (workspace overrides profile on name collision).

```text
<name>/
  SKILL.md                 # required
  scripts/                 # optional deterministic helpers (shell-invoked; not executable manifest)
  references/              # optional progressive disclosure
  assets/ or output/       # optional templates or outputs
```

### Frontmatter contract

| Field | Rule |
| --- | --- |
| `name` | Required; kebab-case `[a-z0-9-]+`; ≤64 bytes; matches directory name |
| `description` | Required; what + when; slightly “pushy” for attach/discovery; ≤512 bytes (authoring max) |
| `version` | Default `0.1.0` |
| `category` | Optional; lowercase; ≤64 |
| `tags` | Optional; ≤16 tags; each ≤32 |
| `platforms` | Optional; `windows` / `linux` / `macos` |
| `license` | Optional |

Do **not** default-generate: Claude `allowed-tools`, `EXECUTABLES.json`, secret/env literal values.

Align scaffold text with `skill_authoring_template` sections: Purpose, When to use, Instructions, Examples; extend with Failure handling and budget STOP rules when tools/scripts are involved.

## 7. Model workflow

Entry routing (do not restart from scratch if mid-flow):

1. Intent only → interview
2. Existing draft/dir → complete + validate
3. Description/trigger tuning only → description optimize
4. Explicit “no eval, vibe” → interview → write → at least one `check`

Standard path:

1. **Interview** (one question at a time; prefer multiple choice): name, install root, outcome, triggers, output shape, scripts vs prompt-only, budget constraints.
2. **Scaffold**: prefer `zen skills create <name> --description "..." [--category ...] [--tag ...]`; if CLI unavailable, write `SKILL.md` by hand to the agreed path using the same template shape. Never invent unsupported create flags.
3. **Author body**: verifiable steps; workspace-relative fixed script paths when needed; progressive disclosure via `references/`; forbid directory discovery / tool-budget burn patterns unless the skill’s job requires them (and then document the only allowed commands).
4. **Validate**:
   - `zen skills check <name> [--json]` (authoritative)
   - optional `python .zen-agent/skills/skill-creator/scripts/validate_frontmatter.py <skill-dir>`
   - optional `zen skills dry-run <name> --prompt "..."` (no side effects)
5. **Human acceptance**: 2–3 fixture prompts; `/skill <name>` trial; tune `description` and STOP/allow lists from observed misfires or excess tool use.

## 8. Validation source of truth

Priority order:

1. `zen skills check` — authoring diagnostics / reason codes
2. `zen skills dry-run` — attachment/budget posture simulation
3. `scripts/validate_frontmatter.py` — must accept all zen-legal frontmatter fields; must not be stricter than check in ways that reject valid packages
4. Anthropic `quick_validate` / eval grading — **not** gates

## 9. Migration

1. Move existing Anthropic tree to `.zen-agent/_archive/skill-creator-anthropic/` (outside `skills/` so catalog does not discover it).
2. Write the new lite package at `.zen-agent/skills/skill-creator/`.
3. New `SKILL.md` notes that the Anthropic eval pipeline is archived at the path above.
4. Only one `skill-creator` remains under profile skills.

## 10. Testing / verification (manual)

1. After migration, `zen skills list` shows a single `skill-creator` (not the archived copy).
2. `/skill skill-creator` → create a sample lite skill (e.g. `demo-lite`).
3. `zen skills check demo-lite` is clean or warnings-only acceptable (e.g. script_present if scripts exist).
4. `zen skills dry-run demo-lite --prompt "..."` returns a coherent posture.
5. Generated package has no `EXECUTABLES.json`.

## 11. Follow-ups (explicitly deferred)

- Executable skill creator (EXECUTABLES.json, sandbox/approval/trust metadata)
- Automated multi-run eval harness for zen sessions
- Tighter coupling to `skills feedback` / `skills recommend`

## 12. Implementation notes

- Work product is filesystem skill content under `.zen-agent/` (+ this spec). No crate changes required for v1.
- Prefer Chinese operator-facing copy in `SKILL.md` where it helps local operators; keep stable identifiers and CLI examples exact.
- Mirror budget-friendly patterns from `tech-briefing-lite` when teaching scripted skills (fixed workspace-relative commands, no package tree walks).
