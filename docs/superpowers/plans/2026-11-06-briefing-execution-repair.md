# Briefing execution repair

> Execute the authorized repair in this session with superpowers:subagent-driven-development and test-driven-development.

**Goal:** A technology briefing uses the configured, approved web runtime and always produces a visible answer or failure explanation.

**Architecture:** Preserve the typed process authority boundary. Native shell is unavailable without a ready bridge and approval handoff; do not create legacy approvals that cannot execute. The local briefing skill uses one basic news search with a day filter instead of Python (the current process backend has no Python or network). Persist a safe assistant failure event when a foreground tool fails, including after approval. Refresh TUI conversation after a failed approval continuation without claiming an approval succeeded on a transport failure.

**Constraints:** Preserve all earlier uncommitted fixes. No external model calls or paid search verification. No host shell bypass, weakened execution controls, or invented current news. Search continues to require the existing Zen approval and credit limit. Work in the current deployed checkout so prior repairs remain included; no commits or branch integration requested.

## Tasks

- [x] Runtime regression tests: shell omitted from model tools when backend absent; direct shell rejected before approval with no execution; approved filesystem failure emits one AssistantTurnFailed and permits next turn. Run new tests and observe failures before implementation.
- [x] Runtime fix: set shell availability from bridge plus authority readiness; reject unready direct requests with a nonexecuted receipt; persist one safe assistant failure after task/tool transitions. Run affected visibility, approval, cancellation and retrieval suites.
- [x] TUI regression and fix: after approval RPC failure, retrieve and display the latest persisted terminal failure, retain truthful approval/error semantics and never display raw RPC text. Verify approval tests.
- [x] Briefing workflow: update local skill to one basic native.web.search (news/day, at most 10 results), citations and date checks, no shell, no retries, explicit refusal/failure text. Verify approval -> local web fixture -> Chinese final response using a scripted model without external traffic.
- [x] Compile service/TUI/CLI, deploy required binaries with backups, restart the service preserving credentials and knowledge configuration. Verify readiness and targeted local regression results; record limits. No additional review or broad repeated tests, per the user's follow-up instruction.

## Evidence so far

- Initial briefing integration fails because the unavailable shell is still advertised.
- All three runtime regressions fail before implementation: shell exposed, impossible approval created, missing assistant failure terminal.
- Local skill updated to version 1.2.0, a single basic news/day search, with a recent-24-hours fallback when no reliable date exists. The native provider approval and credit limit remain required.
- Existing affected session c8b51465-8019-42c6-814a-51db9a629347 reattached through the normal session skills API; revision 2, content identity sha256:a9fe14a8aadf88f24622016f973252bad47b3ab32b626bc4b6cf2a317276ec38. No database edits or external model/search calls.
- Updated legacy shell tests to expect pre-approval rejection when no verified process backend exists. The legacy redaction control now uses filesystem write, which still supports that approval flow.


## Final verification and deployment

- Optimized service and CLI/TUI binaries compiled successfully. Changed Rust files pass direct rustfmt checks.
- Exactly 11 targeted checks passed: runtime failure visibility (3), attached-skill Chinese briefing/approval/local HTTP/final reply (1), unconfigured shell/remembered approval protections (4), legacy write approval redaction (1), TUI failed approval refresh (1), TUI approval/denial success control (1). No broad rerun or additional review per user instruction.
- Test log: `target/run-logs/briefing-repair-tests.log`. No external model or paid search was called.
- Deployed service SHA-256: `0780150459F7FF859751582A9128C12BA031289E92476DB2075C07031F055392`.
- Deployed CLI/TUI SHA-256: `AA268BC93E1ADB7D51F10289FA21D5972B2F58D0E7151B05F6A1F3BF4C461EFE`.
- Deployment backup paths are recorded in `target/run-logs/briefing-repair-result.json`; prior service logs were retained. The old service required waiting for executable file release before copying; deployment then completed with matching hashes.
- Restarted service PID 5052 reports SERVING and session_store_ready. ZenKB live check at 2026-11-06T07:22:28Z: ready, 2 inspected/readable, zero failures.
- Readiness confirms requested tech-briefing-lite attaches, tools visibility ready, native web search available with existing approval. Process backend remains unconfigured and is intentionally unavailable, preserving typed authority enforcement.
- Existing TUI process continues running its old image. Reopen it to use the new failure refresh; the service and on-disk CLI/TUI are updated. The original failed task is preserved; generating a fresh briefing requires a new user request and the existing Zen search approval.
- Real external model completion remains unverified by choice. Other unrelated blocked local skill packages were not changed.
- For limited disk space, obsolete project build caches were removed. The build cache directory `C:/Users/ddxso/.codex/visualizations/2026/11/05/01a1abd7-af5a-7a51-8f02-677b15e234c2/zen-build/release/build` is now a junction to `D:/zen-agent-build-cache-20261106/build`; compilation temporary files used its sibling `temp`. Runtime files and knowledge data remain in the original workspace.
