# Approval and history recovery implementation plan

> **For agentic workers:** Use superpowers:executing-plans to implement this plan task by task.

**Goal:** Make the approved history query finish and make the owner's legacy conversations searchable.

**Architecture:** Preserve the synchronous approval API while running its operation in a server-owned task, so dropping an RPC cannot drop an accepted continuation. Publish the memory recall scope enum and bounds in its JSON schema. Import legacy sessions only through an explicit local operator repair, with a database backup and an audit manifest; never change default ingress classification or promote known remote sessions automatically.

**Tech Stack:** Rust, Tokio, tonic, SQLite; Python standard library for offline profile repair.

## Global constraints

- Preserve existing uncommitted ZenKB and web fixes.
- Keep normal history authorization fail closed; imported sessions require explicit operator confirmation and the same canonical workspace root.
- Keep existing approval response semantics for connected callers.
- Do not send paid web requests for this repair.

### Task 1: Correct memory recall contract

- [x] Add a test asserting the advertised scopes are USER, WORKSPACE and SESSION with array items, limits and optional min_score/char_budget.
- [x] Observe the contract test fail, then replace the underspecified schema with a bounded JSON schema and useful description.
- [x] Return actionable validation details instead of an unexplained validation_failed result; cover the reported lowercase/unsupported scopes.

### Task 2: Keep accepted approvals alive after RPC cancellation

- [x] Add a real gRPC regression: approve a tool, let the client deadline expire while a delayed model is running, then verify the task finishes and records an assistant answer.
- [x] Observe the stranded EXECUTING state before the fix.
- [x] Move approval and initial prompt operations into Tokio tasks owned by the service; await its handle for compatibility, log detached operation errors and map join failures explicitly.
- [x] Verify normal approvals, cancelled clients and model failure convergence.

### Task 3: Explicit legacy profile import

- [x] Write standard-library tests for preview, same-root filtering, known remote source exclusions, backup and idempotence.
- [x] Add scripts/repair-local-history.py with preview by default and an explicit --confirm-local-owner flag for apply. Back up SQLite via its backup API and write the imported session ids and original values to an audit manifest.
- [x] Run the script against the authorized local profile, verify original prompt counts become eligible for history search, preserve restricted sessions.

### Task 4: Build and verify

- [x] Run focused release tests using the existing C: build directory and verify formatting.
- [x] Build the workspace release binaries, stop only the old Zen service, deploy binaries and restart with the existing ZenKB launcher.
- [x] Verify service health and live ZenKB readiness after deployment.
- [ ] Verify the original history question through the external configured model, with bounded polling and event evidence of a final answer (not completed; the user chose to retain local verification results and declined further external verification).
- [x] Review the diff for accidental changes and document validation and remaining limitations.

## Verified regression evidence

- Original approval deadline regressions: two expected failures before the fix; the connected-caller control passed.
- Initial prompt deadline regression: expected stranded-task failure before its fix.
- Final lifecycle suite: 4/4 passing.
- Memory contract and context: 45/45 passing after two observed expected failures.
- Offline history repair: 14/14 passing; independent review approved after fixing unsupported binding-schema handling.
- Changed Rust files pass direct rustfmt checks. Whole-workspace cargo fmt exceeded the Windows command-line limit; the changed files were checked explicitly.
- Release build completed successfully; deployed service SHA-256 matches the build output. The restarted service reports SERVING with its session store ready.
- Offline import committed 151 eligible legacy sessions after a SQLite backup and prepared audit; six already classified sessions were unchanged. Backup and completed audit are recorded in target/run-logs/history-repair-result.json.
- Live ZenKB check at 2026-11-06T01:05:43Z reports two readable resources and zero failures.
- The original task was explicitly canceled before restart. A single retry of the original question was started after the user explicitly authorized sending its context and relevant history to the configured SiliconFlow model. Local history tools returned legacy sessions, then the model changed limit from 15 to 20 while reusing a bound cursor, causing history.reference_unavailable and a terminal FAILED task rather than a stranded task.

### Live-discovered pagination recovery

- Preserve the binding of opaque history cursors to owner, turn and all search arguments.
- [x] Reproduce changed page size at the runtime and real gRPC/model boundaries.
- [x] Distinguish an otherwise valid search cursor's query mismatch from unknown, expired, wrong-kind or unauthorized references.
- [x] Return only that correctable mismatch as a nonterminal unavailable result, without historical evidence or input echoes, and tell the model to preserve query, filters and limit or restart without a cursor.
- [x] Document bound pagination arguments in the model-facing cursor schema.
- [x] Verify existing authorization/audit tests, rebuild and deploy. The once-authorized external retry has been used; further external model calls require renewed authorization.

The runtime, model-facing schema and real gRPC regressions each failed for the expected reason before implementation. Independent review approved the narrow error classification and no-evidence recovery projection. The changed Rust files pass formatting checks and git diff --check passes.

Final pagination/lifecycle run: 47/47 passed (31 history runtime/service tests, four domain contracts, four approval/initial-prompt deadline tests, eight real-gRPC history product tests). This includes model correction followed by AssistantTurnCompleted, plus permission-tightening, cross-owner/turn, unknown-handle and required-audit failure protections. Earlier memory (45) and offline import (14) tests also passed; their code is unchanged by the pagination patch.

The passing optimized test build produced the release service executable. A redundant narrower build was stopped rather than waiting for feature-subset recompilation. The tested service executable was deployed with matching source/destination SHA-256 `152AD7FE416DC3D8C6F3FEABD9E6FF488BA246983E7B704B69B98EAC64A7578F`; service PID 31416 reports SERVING and session_store_ready. The live ZenKB check at 2026-11-06T01:30:42Z returned ready, 2/2 readable and zero failures. The previous service executable/logs were backed up under target/run-logs/service.pre-pagination.*.

### Subsequent stream interruption

The user explicitly authorized one further external retry. Task `2cbf58cb-b428-4da8-ac69-db23604ee729` emitted 675 visible characters across 391 deltas, then failed with a generic provider schema error; usage reported 46,101 input and 2,120 output tokens. The partial answer was preserved in AssistantTurnInterrupted. No further external request was made under that consumed authorization.

The pinned taiyi-llm v0.4.6 adapter limits the cumulative HTTP/SSE wire response to 1 MiB. Its typed local limit error (`NonRetryable`, HTTP 200, io::Error InvalidData) was incorrectly normalized to schema_mismatch. Local tests reproduced partial output followed by exactly this misleading classification using valid SSE exceeding the budget. The original wire response was not retained, so this proves a same-symptom failure path, not that the second live request necessarily exceeded the budget; malformed terminal JSON remains another possibility.

- [x] Observe three expected failing local regressions before changing production code.
- [x] Give only the OpenAI compatible factory a bounded 8 MiB transport budget.
- [x] Identify only the typed local fixed-text limit source and return a fixed, nonretryable size-limit diagnostic; never infer it from provider body text.
- [x] Verify 2 MiB valid SSE completes, 9 MiB still rejects, malformed JSON still rejects without leaking content, and upstream body text cannot impersonate a local limit.
- [x] Run bridge budget/error/factory checks: 12/12 pass. Independent review approved; formatting and diff checks pass.
- [x] Rebuild/deploy the updated service and check health/ZenKB.
- [ ] Complete a renewed explicitly authorized live model verification (not executed; the user declined the proposed final maximum-two-call verification).

After the bridge change, the optimized service build and 12 service product/lifecycle checks passed again (four deadline checks and eight history-product checks). The final executable was deployed with matching SHA-256 `D264D801BCD91A57AC330717A151C965C7EEF2636DD9C297618D45796674F6C1`; PID 35728 reports SERVING and session_store_ready. ZenKB check at 2026-11-06T01:42:32Z reports 2/2 readable, zero failures. The prior executable/logs are backed up under target/run-logs/service.pre-stream-budget.*. Renewed authorization was requested for at most two external verification calls, with no paid web searches; neither call has run yet.

## Final user decision

The user selected "保留本地验证结果" for the final proposed maximum-two-call external verification. No further model request or paid web search was executed. Keep the deployed fixes, backups and passing local regression results. Complete output from the real configured model after the last stream-budget patch remains unverified; the preceding live stream interruption's exact wire-level cause remains unproven.
