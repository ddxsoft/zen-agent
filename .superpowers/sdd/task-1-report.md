# Task 1 Report: Freeze v0.11.1 Release Closure Smoke

## What changed
- Added the two requested v0.11.1 release-closure smoke tests to `bins/zen-agent-service/tests/release_closure_smoke.rs`.
- The new tests assert the exact M5 v0.11.1 doc/link and boundary phrases from the brief.

## TDD RED evidence
Commands run:
```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Relevant output from `-- --list`:
```text
v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted: test
v0_11_1_release_closure_links_channeld_operator_limits_and_rollback: test
61 tests, 0 benchmarks
```

Relevant output from the filtered red run:
```text
running 2 tests
v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted --- FAILED
v0_11_1_release_closure_links_channeld_operator_limits_and_rollback --- FAILED

thread 'v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted' panicked at bins\zen-agent-service\tests\release_closure_smoke.rs:22:62:
docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md: Os { code: 2, kind: NotFound, message: "系统找不到指定的文件。" }

thread 'v0_11_1_release_closure_links_channeld_operator_limits_and_rollback' panicked at bins\zen-agent-service\tests\release_closure_smoke.rs:22:62:
docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md: Os { code: 2, kind: NotFound, message: "系统找不到指定的文件。" }

test result: FAILED. 0 passed; 2 failed; 0 ignored; 0 measured; 59 filtered out; finished in 0.00s
```

The failure is the expected missing M5 release-doc class of failure, not a typo or zero-test issue.

## Files changed
- `bins/zen-agent-service/tests/release_closure_smoke.rs`
- `.superpowers/sdd/task-1-report.md`

## Self-review notes
- The new tests are placed next to the existing v0.11.0 release-closure checks, matching the file’s current structure.
- The list command confirms the new test names are registered.
- The filtered red run confirms the tests fail immediately on missing v0.11.1 release documentation, which is the intended pre-doc state for this task.

## Concerns
- The red run fails on the first missing release-closure document path, so it surfaces the absence of the v0.11.1 doc set before it reaches the later evidence file. That is still the expected missing-doc failure mode for this task.
