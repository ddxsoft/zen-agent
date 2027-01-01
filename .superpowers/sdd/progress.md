# v0.12.0-M2 subagent-driven progress

Plan: docs/plans/v0.12.0/2026-07-07-zen-agent-v0.12.0-m2-cli-client-migration-implementation-plan.md
Branch: v0.12.0-m2-cli-client-migration (from master @ 07eddc0)

Task 1 (connect helper): complete (3cd2466..e7613d5, review clean)
Task 2 (shared snapshots): complete (07eddc0, snapshots + mapping.rs + client_mapping_smoke)
Task 3 (health/runtime RPC): complete (73cf33b, rg gate clean)
Task 4 (session RPC): complete (19df27b, rg gate: only watch_session_events_until connect remains)
Task 5 (events watch): complete (4d5b0c5, rg gate: no SessionControlClient::connect in CLI)
Task 6 (task RPC): complete (e9a4bf9)
Task 7 (approval RPC): complete

---

# v0.11.2-M4 subagent-driven progress

Plan: docs/plans/v0.11.2/2026-07-07-zen-agent-v0.11.2-m4-stream-supervisor-atomic-fallback-implementation-plan.md
Branch: v0.11.2-m4-stream-supervisor (from master @ 2438a98)

Task 1: complete (commits 1a8f366..328d7ea, review clean)
Task 2: complete (commits 295d00c..4bf8e89, worker implementation + local post-review fix clean)
Task 3: complete (commit 1e48582, local batch review clean)
Task 4: complete (commit e681756, local batch review clean)
Task 5: complete (commit 97e6b9c, M4 evidence and carry-forward gates clean)

# v0.23-m0 closure (2026-11-12)
Base: d55d30da, branch v0.23-m0. User authorized existing plan closure in order.
- [in progress] T3: scheduled scoped Once, readonly history dependency injection, default authority convergence; implementer t3_close.
- [pending] T3 independent review.
- [pending] T4: move count helper to test support, semantic constructor aliases, regression.
- [in progress] Acceptance investigation: stale presentation limit fixture; deadline/cancellation/diagnostic failures.
- [pending] Offline gates and final review.
- [blocked environment] Docker live: docker version reports Server=null and missing dockerDesktopLinuxEngine pipe; no live PASS claimed.
- [pending] m0-implementation-evidence and plan status synchronization (preserve existing user changes).

2026-11-12 steering: user prohibits subagents; both stopped. Root continues all work and review alone. Schedule RED reproduced (missing scoped projection), first GREEN passed. Readonly/default authority closure in validation.

2026-11-12 closure update: T3 schedule/read-only/default authority implemented; shared policy/process routing regression reproduced orphaned continuation and fixed. App lib: 276 passed, 2 Docker-live ignored, 0 failed. Adapter integration: 54 passed. T4 implementation complete; count target verification in progress. User requires no redundant/excessive tests: broad pending integration queue stopped; only new memory case and directly changed count target retained. No new M0 hard-exit or Docker-live PASS claim.

Final focused checks: default memory runtime 1 passed; T4 count parser 4 passed. Broad pending tests remain unexecuted by user direction; M0 hard exit remains pending.

---

# v0.28.1 书稿注释助手 (2026-12-12)

Plan: docs/superpowers/plans/2026-12-12-book-annotation-assistant.md
Branch: master
Base: 68b9d231
Task 1: complete (01ae936c..2c3af1cd, review clean).
Task 2: complete (bb04977d..1f86a858, review clean).
Task 3: complete (5db0ad80..6039efcb, review clean).
Task 4: complete (7bb40266, review clean; dogfooding BLOCKED, no fabricated data).
Task 5: complete (7fc4d5c2, review clean; PARTIAL, dogfooding BLOCKED).
Final review: With fixes. Important: guide format vs checker; needs-check vs length; skill missing note-file contract; non-UTF-8 traceback; honesty rules untested. One fixer dispatched -> b2f7c55c (35 tests).
Final re-review: Ready to merge YES. Deferred Minors: created-field policy inconsistent; guide needs-check row wording; empty status message; checked self-certification sentence; source-level comment and non-UTF-8 draft tests; 40_notes nested invisible; fence-blind draft scan; no CI; dogfooding.md missing newline. v0.28.1 remains PARTIAL; dogfooding and zen skill catalog BLOCKED. Minors: needs-check marker not in guide; source-file coverage only direct; no service precondition in usage; validation lacks delivered commit SHA; no trailing newline. Minors: knowledge-backend wording; fixture commands lack raw transcript; missing trailing newline; stale task-4 report overwritten. Minors: 10_sources/txt unguarded; status enum unvalidated; no positive paraphrase test; hardcoded nonexistent-root path; missing-dir diagnostic cascade; dead except ValueError; filename/id unchecked; fence-blind draft scan; paraphrase undocumented in skill; scripts/tests not in CI. Minors: cannot-read-reference branch untested; heading tests read_text unguarded; one assert uses assertNotEqual; heading regex duplicated; missing-file assertion ambiguous; plan/brief record still shows substring check; style-template not linked from SKILL.md. Minors for final review: TODO/TBD scan includes fenced text; sources parser drops column-0 block and dash-only entries; two tests only assert 0/1; test copy boilerplate; main validates skill unconditionally for future subparsers; headings must start at column 0; unclosed fence cascade; report stale HEAD claims.

---

# v0.28.2 书稿导出 (2026-12-12)

Plan: docs/superpowers/plans/2026-12-13-book-export-docx.md
Branch: master
Base: f26bea24
Task 1: complete (9557f4ae, review clean; PROBE_OK). Minors: explicit ZEN_DOCX_MODULE accepts any package.json; probe ref-id equality not asserted; dead temp write; missing args raw TypeError; probe.md no newline; bytes nondeterministic.
Task 2: implementer DONE 894ac843; review found 1 Critical (invalid footnote id silent) + 5 Important (pipe false positive, definition body unchecked, thematic break, file:line test, new behavior tests); fix dispatched.
Task 2: fix 50ebcc86 re-review still Needs fixes: Critical refs inside emphasis swallowed; Important thematic break only ---; residual tests. Second fix dispatched.
Task 2: complete (894ac843..3149e277, review clean; 17 tests). Minors: unreachable nested-emphasis branch; parseEmphasisBody drops warnings; unlisted constructs literal; some probe-only tests.
Task 3: complete (005d12a4..18b7262d, review clean; 31 tests). Minors: multi-paragraph/soft-wrap untested; inline rejection path untested; readFile seam untested; merge throws ExportError without location; order may contain absent ids; sparse-array hole; bodyStartLine past EOF; duplicated constants; sidecar id/filename mismatch unvalidated.
Task 4: implementer DONE 8ab03c30 (34 tests); review found 1 Important (docx option italic vs italics drops all italics) + minors; fix dispatched.
Task 4: complete (8ab03c30..5ad6b873, review clean; 35 tests). Minors: blockquote indent 0-3 undocumented; count refs not distinct ids; missing-ref test hits count path; heading presence text-only; italics test body-only.
Task 5: complete (fe1a127f, review clean; 7 fixture files). Minors: brief stale 13-test count; CRLF re-checkout risk; EOF newline convention.
Task 6: complete (5f1a3ed3..3b079d88, review clean; 46 tests). Minors: mkdir message names outPath; only mkdir branch tested; empty --config; verbose output_write; per-stage error short-circuit; duplicate location suffix; localeCompare; symlink .md skipped; entrypoint symlink; temp cleanup; warnings fixture-coupled.
Task 7: complete (bfa27fae..33ddfd5e, review clean; 5 docs). Minors: guide output-exists row lacks exit code; nested-emphasis row lacks location note; validation wording vs byte drift; unsupported_heading_level tiering; pre-existing wrong paths remain in spec lines ~298 and plan lines ~1311/1413.
Task 8: implementer DONE b3c0b719; review found 3 Important (byte-drift mechanism unsupported; <skill> form unresolved from repo root; line-number citation unstable); fix dispatched.
Task 8: complete (b3c0b719..8f15a593, review Approved; verdict PARTIAL). Deferred: validation.md:165 granularity sentence (byte drift also from ZIP compression); portable <skill> wording; stale round-1 report body. All 8 tasks complete; final whole-branch review next.
Final review: NOT READY. Critical: list lines silently welded; emphasis/inline-code/strikethrough/ref-link silently literal; heading validator no-ops on emphasized titles. Important: output_write path, empty chapter warning missing, note bodies accept mid-line headings/lists, validator counts refs not ids, order/notes consistency. One fixer dispatched.
Final review fixes: acc98950 (unsupported inventory, headings, empty chapter, distinct ids, output_write, docs), b031fd29 validation, a144208b false-positive narrowing, b2df2107 validation. 63/63 tests; fixture 2 chapters/4 footnotes/1 warning. v0.28.2 PARTIAL; dogfooding and zen skill catalog BLOCKED. Pre-existing unrelated worktree changes untouched.

## v0.34.1 context correctness

M1 Task 1: complete (commits 9dadc3c..ac8b302, review clean). 319 targeted tests passed. Follow-up covered stale turns, post-assembly revocation and vector denials. T02 retains the planning and replay work.
M1 Task 2 complete (680eb17f..ef0d6284). Approval, answer, restart, source permissions, copy checks and read budgets reviewed. 698 unit tests passed with 2 ignored before last identifier fix, then 39 targeted unit and 46 integration checks passed. No version or packaging change.
M1 Task 3 complete (e98dc946..29a04864). Mandatory retrieval, source selection and deadline handling reviewed. Final runs passed 75 units, 102 integration, 83 knowledge and cancellation, then 63 Team and approval checks with overlapping coverage. Windows default stack regression passed. M1 approved, continue with T04.
M1 follow-ups 16bfcb6a..95871470 and 4c7a3ea2 isolate local readiness, memory and tool rules. M2 Task 4 complete (232fcf8b..3a3647df). Protected rules, active tool pairs and genuine exhaustion verified. Review clean. Reuse passing results for unchanged paths.
M2 Task 5 complete (76973d82, 5378526e, bc454485, 018800c6). Read-only diagnostics, frozen previews, actorless access and redacted copies reviewed. Verified projection and conversation fixes with focused regressions. M2 approved.
M3 Task 6 complete (44e7ab63, fc113385, 915de434, 13050094, 32f3ac30). Measured reduction, retry safeguards and auxiliary accounting approved. Focused verification only.
M3 Task 7 complete (2086c734, 3101797d, 89b900c0). Whole attachments, quota and routing admission, and recovery reviewed. Corrected the Windows default stack fixture. M3 approved.
Integration complete through 99d8042d. Answer repairs preserve the live exchange, client rebuilds use the original binding, and recall diagnostics hide titles and prompt terms. See docs/operations/v0.34.1-context-acceptance.md. No release, tag, package or push.

# v0.35.0 context management

Plan: docs/superpowers/plans/2027-01-01-v0.35.0-context-attempt-budget.md
Branch: master, continuing in place.
M1 Task 1 complete (7b991fa3..6fda4d0d). Frozen route limits, Team and delegated reservations, summaries and dispatch verified. Review approved after direct-provider validation. Keep scope-specific tool reprojection for Task 3.
M1 Task 2 complete (52618da9..2fe2251f). The planner, guard and usage all use one measurement. Rebinding checks protected section caps. Review approved. Five synthetic groups, no real usage, unchanged rollout.
M2 Task 3 complete (8f73f38e..6895ce83). Tool execution follows the final wire snapshot. Reprojection after fallback, stream recovery and history collisions verified. Review approved.
M2 Task 4 complete (afbd3c8d, 16cfb895). Bound local replans and retain guard measurements and stage counts by attempt. Confirmed one final dispatch. Incremental review approved.
M2 Task 5 complete (cee32c64, 47fa753b). Reauthorize at dispatch, bind retry evidence to the measured request, preserve Shadow and fail closed if evidence is lost. Incremental review approved.
M3 Task 6 complete (c84ca6e6). Borrow slices at complete boundaries. All 414 comparisons and 14 planner tests passed. Peak temporary heap growth was 1.991x from 5k to 10k lines. Review approved.
Integration complete (fb50d997, 24d0e798). Recorded the effective output reserve source for each attempt. Fixed route changes, resumed workspace budgets and preservation of terminal errors after review. Seven focused checks and both edition builds passed. Calibration rollout and v0.34.0 release metadata remain unchanged.

# v0.36.0 long-task retention and inspection
Plan: docs/superpowers/plans/2027-01-01-v0.36.0-context-retention-evidence.md
Working in place on master. Base 00f382df. Client T07 approved separately at ../zen-workbench on master, base 10b49d8. Local commits only. Do not publish, push or change public version / package identity.
Checklist: .superpowers/sdd/ctx360/todos.md
M1 T01: in progress.
M1 T01 implementation 1333d480. Review requires fixes for split replay after same-key repetition, independent completion evidence, and ambiguous corrections. Also cover ExecutionTodoChanged in the task state. Investigate explicit long goals in T02.
M1 T01 approved (1333d480, 6ac3898d). Domain 7 and Frontier 45 passed. Same-key split replay, ambiguity and independent status regressions resolved. T02 will verify protected facts plus retained tail on rejection.
M1 T02 implementation 4094fd0b. Review requires a deterministic fallback on the final provider budget boundary and explicit long goal protection when a first fold declines. Actual guard is now the observation point for completed CAS.
M1 T02 approved (4094fd0b, ed61e401, 2339d457). Enforced final guard before CAS and fallback to validated deterministic candidate. Verified ordinary submit authorization, long and multi-line goals, sealed tail, rollback and compatibility. M1 done. M2 T03 starts from this reviewed base.
M2 T03 a2d6303c under review. Resolved suffix remeasurement and legacy hash compatibility. Follow-up on initial checkpoint starts, runtime_history integrity, typed SQL read errors, stale Legacy writes and sparse Legacy range. Previous approval fixtures lacked a checkpoint and failed before exercising the Team authorization path.
M2 T03 approved (a2d6303c, ddaf462e, 757809f4). Verified 14 atomic cases, paired checkpoint on restart, both Team approval fixtures, sparse Legacy retention, stale-writer guard and frozen suffix recomputation. Unverifiable semantic prose is quarantined, not auto-repaired. Proceeding to T04.
M2 T04 c09b1765 under review. Addressing strategy partitioning, consistent route identity, current reassertion after correction, invalid guard attribution and stale or locally blocked attempts before T05.
M2 T04 6dfd20ca fixes all six focused cases and guard-source check. Re-review caught stale Frontier evidence on tool-loop recheck; fresh trace resolution still must be projected independently of earlier submit CAS and semantic results.
M2 T04 approved (c09b1765, 6dfd20ca, 90d3f39b). Evidence target 9 passed. Tool-loop trace refresh verified on emitted events, final group 6 passed. M2 complete. T05 Personal read-only session inspection is next.
M3 T05 approved (94fb5663). Read-only Personal inspection verified on 4 HTTP cases, route parity and Team-only HTTP build passed. bea824ca removes stale count comment and limits formatting repairs to changed Rust lines. Contract 55 paths, 63 operations, version unchanged. T06 next.
M3 T06 version gates in progress. Domain contract 7 + wire 12 passed. Pre-M4 SQLite fixture triggered team.migration_required before reading evidence. Kept unowned Team rejection and ran explicit existing Personal ownership migration on test data only. Legacy payload bytes, missing measurements, workspace isolation and metrics rollups verified (1 + 3).
M3 T06 approved (13d260da, 309cf88a, fdd21615, a9758253). Long-session capture: 320 turns, 326 requests, 302 folds, six rollback/rejection/conflict cases each, zero invariant violations. Personal and Linux Team checks, package identity and targeted prior-stage regression fixes passed. Windows cargo fmt OS 206 documented; no new per-file formatting differences.
M3 T07 approved (zen-workbench 93f6945, 3aad894). Verified contract 55/63, SDK 33, UI 70 and browser 8. Retested 59 UI and 3 web targets on revocation follow-up. Server integration fixes 96ce6853 and 41574ddb preserve sibling facts and rollback framing. Independent re-review approved. Context 93, v0192 attempt evidence 10, v024 capture 21 passed. Personal and Linux Team rechecked. Both repos stay on master with local commits.
Final stage review approved for zen-agent 00f382df..41574ddb with zen-workbench 10b49d8..3aad894. Same OpenAPI Git object and exact eight-field contract. Kept original master branches, all version and package identities, no push or release. Acceptance recorded in docs/operations/v0.36.0-context-acceptance.md.
