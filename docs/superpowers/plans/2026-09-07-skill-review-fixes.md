# Skill review fixes implementation plan

> Execution: implement inline on the current main branch, without subagents, as explicitly requested by the user.

**Goal:** Close the confirmed skill file scanning and executable output memory gaps without changing attachment authorization.

**Architecture:** Keep the existing catalog and executor interfaces. Validate SKILL.md before parsing, scan the exact bounded bytes loaded, and preserve the linked-file manifest contract. Drain child stdout/stderr concurrently into bounded buffers and preserve stdout-first output projection.

**Tech Stack:** Rust, Tokio, existing filesystem catalog and integration tests.

## Constraints

- Work on the current main branch; no subagents, worktrees, automatic commits or unrelated edits.
- Keep the 65,536-byte skill file limit and existing output evidence fields.
- Do not follow a SKILL.md symlink or inject its contents. Rejected main files remain visible as blocked diagnostics.
- Keep output truncation compatible: drain/discard excess output, preserve exit status, count original bytes, and retain bounded data.
- No new configuration store: the original v0.5.4 M2 design explicitly leaves configured_config_keys empty until one exists. Preserve fail-closed configuration requirements and document this corrected review finding.

## Task 1: Main-file scanning

Files: `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs`, `crates/zen-agent-adapters/tests/filesystem_skill_catalog_smoke.rs`.

- [x] Add regressions for main-body injection, oversized main file, symlink main file and valid content at the byte limit. Assert blocked packages do not expose untrusted main contents, while SKILL.md remains excluded from linked_files.
- [x] Run `cargo test -p zen-agent-adapters --test filesystem_skill_catalog_smoke main_file` and confirm existing behavior fails.
- [x] Before reading, use symlink_metadata, require a regular file, check metadata length, and read with `take(MAX_SKILL_FILE_BYTES + 1)` to detect growth. Convert rejected main files to invalid_package. Scan bounded raw text and combine its verdict with linked-file results.
- [x] Run the catalog suite and authoring regressions.

## Task 2: Bounded executable capture

Files: `crates/zen-agent-adapters/src/tools/local_skill_executable_tool_executor.rs`, `crates/zen-agent-adapters/tests/local_skill_executable_tool_executor_smoke.rs`.

- [x] Add a regression proving lossy UTF-8 decoding cannot expand returned content beyond max_result_bytes; run it against existing bounded_streams.
- [x] Replace wait_with_output with concurrently awaited stdout/stderr draining and child.wait, under the existing timeout. Each drain keeps at most max_result_bytes and counts all bytes with saturation. Bound decoded UTF-8 text as well as input bytes.
- [x] Test zero-byte retention, output larger than pipe capacity on both streams, original byte counting, nonzero exit and timeout behavior. A unit drain test must assert retained length stays at the configured bound while total count reflects the complete input.
- [x] Run executor suite and related runtime integration tests.

## Task 3: Configuration boundary and completion

Files: existing attachment evaluator unit tests; `docs/operations/2026-09-07-skill-review-fixes.md`.

- [x] Test that required configuration blocks when absent, attaches when explicitly present in the evaluator snapshot, and never projects configuration values.
- [x] Record that no authoritative configuration store exists and that config readiness wiring belongs to the subsequent design work.
- [x] Run affected adapter suites plus application skill preview, session attachment, authoring and gateway/runtime regressions; inspect diff and formatting; report exact evidence and remaining scope.

Validation details and the Windows file-symlink privilege limitation are recorded in `docs/operations/2026-09-07-skill-review-fixes.md`.
