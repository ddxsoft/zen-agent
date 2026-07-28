# Tech Briefing Lite Skill Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add profile skill `tech-briefing-lite`: stdlib HN Top fetch script + SKILL.md rules for low-approval Chinese briefings with optional `output/` save.

**Architecture:** New filesystem skill package under `.zen-agent/skills/tech-briefing-lite/`. One Python script prints JSON to stdout; SKILL.md constrains the model to a single fetch shell and optional file write. Leave `daily-tech-briefing` untouched.

**Tech Stack:** Python 3 stdlib (`urllib`, `json`, `argparse`); Zen Agent filesystem skills (`SKILL.md` frontmatter).

## Global Constraints

- Spec: `docs/superpowers/specs/2026-07-26-tech-briefing-lite-skill-design.md` (Approved)
- Skill id/dir: `tech-briefing-lite`
- Stdlib only; no `requirements.txt` / pip
- Do not modify `.zen-agent/skills/daily-tech-briefing/`
- Shell-friendly: HTTP timeout ~5–6s so fetch fits under ~8s shell timeout

## File map

| File | Responsibility |
| --- | --- |
| `.zen-agent/skills/tech-briefing-lite/SKILL.md` | Attachable instructions + workflow |
| `.zen-agent/skills/tech-briefing-lite/scripts/fetch_hn.py` | HN Top → JSON stdout |
| `.zen-agent/skills/tech-briefing-lite/output/.gitkeep` | Output directory placeholder |
| `docs/superpowers/specs/2026-07-26-tech-briefing-lite-skill-design.md` | Already written (no change unless gap) |

---

### Task 1: `fetch_hn.py` (TDD via CLI smoke)

**Files:**
- Create: `.zen-agent/skills/tech-briefing-lite/scripts/fetch_hn.py`
- Create: `.zen-agent/skills/tech-briefing-lite/output/.gitkeep`

**Interfaces:**
- Produces: CLI `python scripts/fetch_hn.py [--top N]` → JSON with `fetched_at`, `source`, `items[]`

- [ ] **Step 1: Implement script** with self-located package root, `--top` default 15 max 30, urllib timeout 5s, HN Firebase topstories + item endpoints (limit concurrent simplicity: sequential fetch of top N ids is fine for N≤15).

- [ ] **Step 2: Manual verify**

```powershell
cd E:\taiyi-soft\zen-agent\.zen-agent\skills\tech-briefing-lite
python scripts/fetch_hn.py --top 3
```

Expect JSON with 3 items and non-empty titles (needs network).

- [ ] **Step 3: Commit** (if user asked for commits; otherwise leave uncommitted until asked)

```text
feat(skills): add tech-briefing-lite HN fetch script
```

---

### Task 2: `SKILL.md`

**Files:**
- Create: `.zen-agent/skills/tech-briefing-lite/SKILL.md`

**Interfaces:**
- Consumes: script contract from Task 1
- Produces: attachable skill package for `/skill tech-briefing-lite`

- [ ] **Step 1: Write SKILL.md** with frontmatter (`name: tech-briefing-lite`, description, category `content`) and body covering: single allowed shell, forbidden probing/pip/email, Markdown structure, optional `output/briefing-YYYY-MM-DD.md`, Windows `py -3` fallback note.

- [ ] **Step 2: Smoke attach** (optional if service running)

```text
zen chat
/skill tech-briefing-lite
```

Expect skills list includes `tech-briefing-lite` (Warn OK if scripts present).

- [ ] **Step 3: Commit**

```text
feat(skills): add tech-briefing-lite SKILL.md workflow
```

---

### Task 3: Spec/docs pointer (optional one-liner)

**Files:**
- Optionally append one sentence to an existing ops note, or skip if SKILL.md is enough per spec §10.

- [ ] **Step 1:** Skip unless operator guide already indexes skills; prefer no extra doc churn.

---

## Spec coverage

| Spec item | Task |
| --- | --- |
| Package layout | 1–2 |
| Script contract | 1 |
| SKILL rules | 2 |
| Keep old skill | (no edits) |
| Optional output dir | 1 (`output/.gitkeep`) |

## Execution handoff

Plan saved to `docs/superpowers/plans/2026-07-26-tech-briefing-lite-skill.md`.

**Two execution options:**

1. **Subagent-Driven** — fresh subagent per task
2. **Inline Execution** — `executing-plans` in this session

Which approach?
