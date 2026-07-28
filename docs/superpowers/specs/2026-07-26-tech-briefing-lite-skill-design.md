# Tech Briefing Lite Skill Design

> Date: 2026-07-26
> Status: **Approved** (2026-07-26; approach A; name `tech-briefing-lite`)
> Related field issues: multi-step shell approvals, session tool budget exhaustion, `pip install` 8s timeout, and `os error 2` when running the heavy `daily-tech-briefing` pipeline under `zen chat`

## 1. Goal

Ship a **simplified** Zen Agent filesystem skill that produces a daily tech briefing with:

1. One lightweight Python fetch of **Hacker News Top** stories (stdlib only).
2. Model-authored Chinese Markdown briefing from that JSON.
3. Optional write of `output/briefing-YYYY-MM-DD.md` when the user asks to save.

Success criteria:

1. `/skill tech-briefing-lite` then a short prompt yields a usable briefing without scanning the skill tree.
2. Typical path needs **at most one** `native.shell.run` (fetch) plus **optional** one file write.
3. No `pip install`, no email, no RSS multi-source pipeline.
4. Existing `daily-tech-briefing` package remains unchanged.

## 2. Motivation

The current `daily-tech-briefing` skill is a full local pipeline (`run.py`, many scripts, RSS, email). Under `zen chat` this causes:

- Many shell approvals and tool-budget burn
- Shell hard timeout (~8s) on installs / long commands
- Path / interpreter `os error 2` when cwd or `python` is wrong

Operators need a **lite** path that still uses a real fetch script (user choice: approach “lightweight script”) without the old package’s surface area.

## 3. Decisions (locked)

| Topic | Choice |
| --- | --- |
| Runtime shape | Lightweight script + model writing (approach A) |
| Data source | HN Top only |
| Coexistence | New skill name; keep `daily-tech-briefing` |
| Output | Chat Markdown + optional file under skill `output/` |
| Skill id / dir | `tech-briefing-lite` |

## 4. Non-Goals

- Replacing or deleting `daily-tech-briefing`
- Email / SMTP / schedule
- Multiple RSS sources in v1
- Raising global shell timeout or session tool budget as part of this skill
- MCP-only fetch (may be a later option; not v1)

## 5. Package layout

Profile path:

```text
.zen-agent/skills/tech-briefing-lite/
  SKILL.md
  scripts/fetch_hn.py
  output/.gitkeep
```

No `requirements.txt`, no OOXML/schemas, no email config.

## 6. Script contract

Command (run with skill package root as cwd, or script self-locates via `__file__`):

```text
python scripts/fetch_hn.py [--top N]
```

Rules:

- Default `--top 10`; clamp to a small max (e.g. 30).
- Stdlib only (`urllib`, `json`, `argparse`, `concurrent.futures`); no third-party imports.
- Parallel item fetch; per-request timeout ~4s so wall time fits under shell ~8s when network is healthy.
- stdout: a single JSON document with at least:
  - `fetched_at` (ISO-8601 UTC or local with offset)
  - `source`: `"hacker_news"`
  - `items`: array of `{rank, title, url, score, by, hn_url}`
- On failure: non-zero exit, short stderr message, no partial output file required.
- Prefer resolving paths from `Path(__file__).resolve().parent.parent` so wrong cwd is less fatal.

## 7. SKILL.md operator / model rules

SKILL frontmatter: `name: tech-briefing-lite`, clear `description` for attach/discovery, `category` e.g. `content`.

Body must instruct:

1. After attach, user asks to generate today’s briefing.
2. **Allowed shell:** only `python scripts/fetch_hn.py` (or `py -3 scripts/fetch_hn.py` on Windows if needed), from the skill package root when possible.
3. **Forbidden:** `pip install`, walking/listing the skill package for discovery, email, open-ended environment probing.
4. Transform JSON into Chinese Markdown:
   - Title with date
   - HN TOP N list (title + link + one-line commentary)
   - Optional short themed groupings
   - Footer: source HN + `fetched_at`
5. Persist only if user asks: write `output/briefing-YYYY-MM-DD.md` relative to the skill package (prefer filesystem write tool over another shell).
6. Default: chat-only output.

## 8. Approval / budget expectations

| Step | Tool | Notes |
| --- | --- | --- |
| Fetch | `native.shell.run` | One approval typical |
| Optional save | fs write (or equivalent) | One approval if gated |
| Model writing | none | Uses attached skill context + JSON |

If fetch fails (network, missing `python`, timeout), report clearly; do not fall back to installing packages.

## 9. Testing / verification (manual)

1. `cd .zen-agent/skills/tech-briefing-lite && python scripts/fetch_hn.py` prints valid JSON.
2. `zen chat` → `/skill tech-briefing-lite` → “生成今日科技简报” → approve one fetch → Markdown briefing in chat.
3. “保存到文件” → file appears under `output/briefing-*.md`.
4. Confirm old `daily-tech-briefing` still present and untouched.

## 10. Rollout

- Create package under the operator profile skills dir (repo `.zen-agent/skills/` when that is the active profile root).
- Optional one-line note in ops docs pointing lite vs full briefing skills (not required for v1 if SKILL.md is sufficient).

## 11. Open points

None for v1. Later: MCP search instead of shell fetch; configurable top N in SKILL examples only.
