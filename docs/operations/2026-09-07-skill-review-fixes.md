# Skill review repair notes — 2026-09-07

## Changes

- Directory packages validate `SKILL.md` using non-following metadata before parsing. Symlinks and non-regular main files are blocked. The 65,536-byte limit applies to the main file, including frontmatter. The read is capped at limit + 1 to detect growth after the metadata check. Invalid UTF-8 is represented as a blocked package instead of aborting the entire catalog listing.
- The existing injection-pattern scanner now checks the loaded main file too. Blocked main instructions are not retained as context blocks. `SKILL.md` is still not duplicated into the linked-file manifest.
- Local skill executables drain stdout and stderr concurrently. Each pipe retains at most `max_result_bytes`; excess bytes are discarded while being counted. Final projection keeps the existing stdout-first policy, preserves process exit status and reports truncation. Lossy UTF-8 conversion cannot increase returned stdout + stderr beyond the byte budget.
- A continuous writer remains subject to the existing process timeout and kill-on-drop behavior. This change limits output buffering; it does not introduce new operating-system process-tree isolation.

## Corrected review finding: configuration readiness

`configured_config_keys` being empty is an explicit existing contract, not a missing lookup into an implemented store. See `docs/plans/v0.5.4/2026-05-18-zen-agent-v0.5.4-m2-conditional-runtime-attachment-implementation-plan.md`, which specifies that this collection remains empty until a config store exists.

The attachment evaluator accepts configuration names only from its environment snapshot. Added characterization tests prove that a declared but absent key blocks attachment, and an explicitly present key satisfies the evaluator. Production configuration wiring is unchanged: no store or mapping from environment variables to arbitrary config names has been invented.

## Validation and limits

Main-file injection and oversize tests failed against the old implementation with `Allow` instead of `Block`. The UTF-8 budget regression also failed before the repair. Temporarily removing the new capture bound made the capture regression fail; restoring the bound made it pass.

The tests cover the exact main-file size boundary, malformed UTF-8, non-regular files, bounded capture with a zero-byte budget, simultaneous large pipe output, byte counts, nonzero exit status and timeout. File-symlink integration coverage is conditional on Windows symlink privilege; the current machine lacks that privilege, so that case cannot be claimed as dynamically verified here.

Final validation on the current main checkout:

| Check | Result |
|---|---|
| Adapter library + filesystem catalog + skill executor + SQLite session-skill store | 75 reported passed, 0 failed; file-symlink tests have the privilege condition described above |
| Application gateway/runtime, session attachment, authoring create/check, authoring dry-run, catalog projection, discovery, package management and preview suites | 85 passed, 0 failed |
| Application required-config-key unit tests | 2 passed, 0 failed |
| `cargo clippy -p zen-agent-adapters -p zen-agent-app --lib --no-deps -- -D warnings` | Passed |
| `rustfmt --edition 2021 --check` on the five changed Rust files | Passed |
| `git diff --check` | Passed |

No full-workspace test claim is made. Work remains uncommitted on `master` for review; no subagents were used.

The scanner remains a conservative heuristic, not a proof that arbitrary skill instructions are trusted. Cross-request incremental catalog scanning and a real configuration-readiness source remain subsequent design work.

## Runtime consistency implementation (M1–M3)

The follow-up implementation introduces identity version 2 for new previews, proposals and direct attachments. Missing identity versions decode as V1, whose byte-for-byte binding digest remains unchanged. V2 binds the configured source root and package-relative path separately from a typed package content digest; catalog observation revisions no longer invalidate a V2 binding. Unknown persisted identity versions fail closed. The protocol adds an optional numeric version field, and the client maps an absent wire value to V1.

Filesystem catalogs now build a request evaluation snapshot in one blocking load. The snapshot reuses discovered candidates, selected packages, diagnostics, source identities and observation revisions. Its revision also covers invalid directories that produce diagnostics without package descriptors. Turn resolution loads package state and tool visibility once and does not query executable metadata for ordinary context-only attachment. A counted regression shows that catalog revision work is the same for one and eight requested skills.

Lifecycle versions now pass explicit registry/version state checks, context validation, the existing conservative injection phrase scan and the package context budget projection before attachment. Their existing global activation scope is preserved. Exact stable-name precedence remains session-confirmed, then request-explicit, then lifecycle; a rejected higher-priority candidate still occupies the name and cannot fall through to lifecycle content.

V2 content identity covers metadata, ordered context blocks, typed condition/readiness sets and linked-file content facts. Scan state and current admission are represented by the decision digest, keeping package content separate from observations and policy outcomes. Dynamic turn budget remains a final per-turn check and does not stale a persisted attachment.

Compatibility limits remain explicit: historical V1 attachments retain whole-catalog invalidation until the operator reconfirms them; no background migration rewrites session state. Request snapshots remove work multiplied by the number of requested skills, but they are not an operating-system atomic filesystem snapshot and do not eliminate per-request directory I/O. Configuration readiness still has no general configuration store.

Focused validation covers V1 JSON decoding and digest behavior, V2 unrelated/target edits, metadata and condition changes, scan/content separation, unknown-version persistence rejection, snapshot diagnostics and revisions, 1/8-skill loading, lifecycle scan/state/budget, protocol mapping, client V1 fallback and gRPC projection. Strict library linting passed for domain, ports, adapters, app, proto, client and service. Strict linting also passed for the changed domain, adapter, app and proto test targets. Whole-target strict linting remains blocked by unrelated pre-existing lints in `calibration_domain_smoke.rs` and several earlier sections of `grpc_smoke.rs`; those files were not changed for this work.
