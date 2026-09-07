# Skill runtime consistency implementation plan

Approved design: `docs/superpowers/specs/2026-09-07-skill-runtime-consistency-design.md`.
Execute inline on master, no subagents, no automatic commits. Preserve unrelated TUI changes and the previous skill fixes.

- [x] M1: add failing preview binding/content regressions; introduce default-V1 versioned identity, V2 matching and digest; preserve legacy revalidation; root identity from catalog port; append protocol/client fields. Run domain/preview/SQLite/session/proto/client tests.
- [x] M2: add counted batch-load regression; implement adapter-owned batch package snapshot and app request evaluation snapshot; reuse package states/tools/catalog per turn and separate turn resolution from preview/executable presentation. Keep fresh confirmation and legacy APIs. Test 1/8 skills, filesystem edit and unavailable paths.
- [x] M3: add lifecycle scan/budget/state regressions; adapt lifecycle candidates to common final checks without changing global activation; retain exact-name precedence and prevent blocked fallback. Run integration suites and strict checks on changed crates.
- [x] Record evidence, compatibility constraints, current performance guarantees and remaining work in operations notes; self-review diff; leave changes uncommitted.
