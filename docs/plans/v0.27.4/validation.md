# v0.27.4 validation

Status: implementation in progress; pilot remains disabled. Baseline e1ea7033, master, sequential.

## T01 - contract and configuration

- Baseline: `cargo test --locked -p zen-agent-domain --lib`: 11 passed.
- RED: `cargo test --locked -p zen-agent-domain --test v0274_delegation_contract` failed with missing WebResearch, ResearchBudget and state contracts (E0432/E0599).
- RED: `cargo test --locked -p zen-agent-core --test v0274_subagent_config` failed with missing research_enabled and validate_research (E0609/E0599).
- GREEN: `cargo test --locked -p zen-agent-domain -p zen-agent-core --lib --test v0274_delegation_contract --test v0274_subagent_config`: 20 passed, 0 failed (3+2 new, 11+4 old).
- `cargo check --locked -p zen-agent-app`: exit 0; existing dead-code and Windows incremental hard-link warnings.
- WSL denied by managed environment (Wsl/E_ACCESSDENIED); Windows Cargo usable. Keep pilot off.
- Managed .git is read-only; changes remain in working tree, other personal approval files untouched.

## T02 - durable research root and additive migration

- RED: v0274_research_root failed compilation (missing NewResearchRoot/port methods, E0432/E0599).
- GREEN: `$env:CARGO_TARGET_DIR='.dsh-target'; $env:CARGO_INCREMENTAL='0'; $env:CARGO_PROFILE_TEST_DEBUG='0'; cargo test --locked -p zen-agent-adapters --test v0274_research_root --test v0273_lease_and_failures`: exit 0, 3 research + 5 original tests passed.
- New tests assert legacy readonly migration never grants a research root, valid root creation is idempotent and cannot reopen after sealing/closing, and a directly seeded approved child survives normal parent exit but cannot dispatch after root revocation. Actual W2 creation and credential validation are T03, not covered by the seeded child test.
- Existing readonly claim, migration, quota, recovery, review race regression all pass.
- Existing compiler warnings and test unused-mut warning; no failure.

## T03 - W2 bounded credential issuance and admission gate

- RED: v0274_research_credential failed compile due to missing scope/credential API.
- GREEN: `cargo test --locked -p zen-agent-adapters --test v0274_research_credential --test v0274_research_root --test v0273_lease_and_failures` (.dsh-target, no incremental/test debuginfo): 9 passed, 0 failed.
- Actual W2 transaction issues one credential per approved child, normalized domain binding and digest, two-child seal, replay identity, and zero child records/reservations before approval. Scope, cross-child, expiry, config and root revocation are rejected by the credential check.
- GREEN: `cargo test --locked -p zen-agent-app --test v0274_research_credential` with same env: 1 passed, 0 failed (operator cannot approve when pilot disabled).
- Provider request-count assertions, current config sampling and dispatch-time atomic check are still required in T04/T06/T09. Feature remains disabled.

## T04 - unified root ledger

- Windows environment restored; prior T01–T03 working tree intact.
- RED: v0274_research_budget failed due to missing ResearchChildAuthority and parent attempt API. Follow-up RED: root close left parent allocation RESERVED.
- GREEN: cargo test --locked -p zen-agent-adapters --test v0274_research_budget --test v0274_research_root --test v0273_lease_and_failures, 11 passed (3+3+5). Two independent stores race for final share; parent/resume single budget, repeated attempt/part dispatch, stale lease, release and retained consumed units verified.
- GREEN: cargo test --locked -p zen-agent-app --features web-test-fixture --test v0273_subagent_budget --test v0272_research_run, 7 passed. Parent runtime now commits a bounded attempt at the actual model boundary; ordinary research keeps its original accounting.
- New product-level provider request-count assertions remain T05/T06/T09. No live external qualification; pilot stays off.

## T05 - trusted ingress and parent tool isolation

- The streaming CLI accepts `--parallel-research` and forwards the explicit WebResearch preset. It requires `--stream` and conflicts with `--subagent-preset`. The parser test reproduced the missing flag before the change. All five mode-matrix tests passed.
- Personal gRPC and synchronous Team HTTP apply the trusted opt-in. A qualified server creates one root and gives the parent exactly seven scoped tools. Tests cover plain and forged metadata requests, invalid preset, missing Web setup, unqualified provider, disabled pilot, foreign session owner and revoked project membership. The unqualified Personal request reproduced an Internal response before the fix. The stable reason now maps to gRPC FailedPrecondition and HTTP 409.
- With six existing history turns, the app test reproduced two unmetered model calls from context compression. Parallel research now uses deterministic compression and opens the root before the first charged parent model attempt.
- `cargo test --locked -p zen-agent-app --features web-test-fixture --test v0274_research_tools --test v0273_subagent_tools --test v0272_research_run --test v0272_research_evidence` passed 12 tests. The Web and model fixtures ran locally.
- `cargo test --locked -p zen-agent-adapters --test v0274_research_root --test v0274_research_budget --test v0274_research_credential --test v0273_lease_and_failures` passed 13 tests. Disabling only research closes its roots and revokes queued credentials. Re-enabling research cannot restore those credentials. Readonly and research supervision use separate flags.
- `cargo test --locked -p zen-agent-service -p zen-agent-cli --no-default-features --features zen-agent-service/edition-personal,zen-agent-service/edition-team --test v0274_research_ingress --test v0273_subagent_product --test cli_chat_ask_mode_matrix` passed 9 tests (2 new product, 2 existing product, 5 CLI). The local Tavily fixture received zero requests in the new product tests.
- The expanded legacy CLI help suite reports three fixture failures involving the `team` and `auth` root commands and the removed `session skills status` path. `cargo test --locked -p zen-agent-cli --test cli_help_snapshot ask_help_matches_approved_snapshot -- --exact` passed. The `ask --help` output also matched the updated snapshot in a direct comparison.
- Windows Cargo used `.dsh-target`, disabled incremental compilation and test debug info, and set `TEMP` and `TMP` to the workspace `.dsh-tmp`.

T06 verifies the research child tool catalog. T08 verifies that the restored parent can only read child status and results. Team asynchronous submission still acknowledges receipt before the workflow admission result. The pilot remains off and live qualification is pending.

## T06 - isolated child research execution

- The local fixture reproduced an approved research child entering the worker and ending `FAILED` before it could use the Web executor. The child now starts a research run from its actual lease, task, session and turn. The fixed prompt and exact search/fetch catalog are independent of parent history. Tool calls use the existing policy, hook, network and call-record path.
- Two children use the same scripted provider call IDs independently. Each makes one search, one extraction and two continuation calls, receives four successful tool receipts and spends six bounded model attempts. The final attempt has no tools. The provider-safe tool names in its history remain valid during the single repair. The two children make four total HTTP requests to the local Tavily fixture and create no extra approval requests.
- Failure fixtures cover invalid repair, hidden tools, a blocked hook, an over-budget batch, a credential change during provider preparation, a domain exclusion and an expired lease. Invalid repair publishes no result. The dispatch denials produce zero Tavily fixture requests. Team tests verify that admission runs before the research dispatch guard and that a dropped guard releases an unsent Team reservation.
- The app regression command covered `v0274_research_execution`, `team_token_model`, `v0274_research_tools`, `v0272_research_run`, `v0272_research_evidence`, `v0273_subagent_chain` and `v0273_subagent_tools` with `web-test-fixture`. It passed 28 tests before the result evidence assertion was added.
- The evidence assertion reproduced an empty `subagent_results.evidence_json` for a successfully cited child report. The result transaction now seals the complete cited references from the same child research run with the verified report and the current lease generation.
- GREEN: the combined app and adapter command passed 76 tests across 15 targets with `web-test-fixture` and `--no-fail-fast`. It covered the seven app targets above, both `v0274_research_credential` targets, `v0274_research_root`, `v0274_research_budget`, `v0273_lease_and_failures`, and `v0221_tavily_{search,extract,http}`. The first combined attempt stopped on one oversized-response HTTP fixture failure (`provider_response_invalid` instead of `response_limit_exceeded`). The combined rerun and 12 isolated repeats of that case passed without a code change.

The child evidence is prepared for parent projection and verification in T07. Live qualification remains gated on binding the dispatched model endpoint and credential revision to the approved scope, including changes that leave nominal route or secret metadata unchanged.

## T07 - parent evidence and cross-task reporting

- RED: the end-to-end parent citation test received the child report from `native.agent.result`, then failed because the tool response had no evidence page. The case now lives in the `v0274_research_evidence` target.
- The result tool accepts bounded `evidence_offset` and `evidence_limit` inputs. The original parent can receive a complete verified page with its child ID, generation and result reference. A report-only request uses `evidence_limit: 0`.
- SQLite authenticates the current parent and the direct child relation before delivery, verifies the sealed generation and the original extraction, and registers the page against the receiving task. Parent report verification reads those registrations and checks the digest of the actual content delivered in the model request. Repeating the same result read preserves one registry row.
- Source references and the visible contents must still match for the normal same-task research verifier. A resume task also needs the persistent active merge assignment. The restored product entry point and its regression remain part of T08.
- GREEN: the combined app and adapter rerun passed 78 tests across 16 targets, including the first two T07 cases. The follow-up evidence suite passed 13 tests across `v0274_research_evidence`, `v0274_research_execution` and `v0272_research_evidence` after adding assertions for the direct edge, owner, project, generation, sibling evidence, missing extraction origin, synopsis-only content, modified same-length UTF-8 bytes and retention. The parent successfully cited two separately delivered sources in a conflict. A prepared page that never reached the model stayed uncitable even though its registry row existed.

## T08 - terminal barrier and durable resume

- The eligible root and child terminal barrier share one SQLite transaction with merge assignment. The active original parent can win the merge. After that parent exits, a sealed root with all approved children terminal and no pending plan creates one durable request. A same-session foreground task or interaction reservation makes the resume claim wait.
- The resume claim creates the task and turn with stable IDs and records worker ownership and lease generation in the same transaction. The four adapter regressions cover concurrent claims, restart reconciliation, three unsent lease expirations, root cancellation and an ambiguous committed attempt that ends recovery.
- The product-style app fixture reproduced publication of a premature draft while child work was outstanding. The original foreground turn now seals the root and publishes a waiting status when it cannot claim the merge. The same run creates one pending resume after the children finish. The existing foreground citation and repair tests still pass.
- After another worker acquired the lease, the resumed task and turn IDs alone could still register a model attempt. The run store now requires the exact live request, worker and generation at dispatch. The original worker cannot send or end the run after takeover. The new worker still spends the original parent allocation.
- The foreground citation fixture reproduced a root left in `MERGING` after the original parent published its report. Reconciliation now closes that root when the original task is terminal and a matching assistant completion event exists. The fixture can still read the historical child report through the original authorized parent. The read from another turn is denied.
- The combined app and adapter suite passed 83 tests across 18 targets with `web-test-fixture` and `--no-fail-fast`, including both `v0274_resume` targets and the original-parent evidence and history tests. The fixture uses a local provider.
- The existing cancellation timeout test failed in four of eight isolated runs because the paused clock could advance while the SQLite delegation fence was still pending. The quiescence timer now starts alongside the fence, and the cancellation path waits for the fence before returning. The test uses the real 30-second deadline because fast-forwarding Tokio's clock also advances the SQLite connection pool's timeout.
- The final combined app and adapter run passed 103 tests across 22 targets, including all 15 turn cancellation tests, the cancellation contract, the standalone subagent budget and the v0.27.2 search routing tests. `git diff --check` passed.

- The restored task runs through the foreground model and citation verifier with only `native.agent.list` and `native.agent.result`. The app fixture cites verified evidence from a child in the original session, observes one final transcript event and confirms zero Web requests and zero new child plans from the restored task.
- Publication allocates a stable assistant event ID and commits the transcript event, completed task and request, and closed root in one SQLite transaction. The adapter test injects a failure while closing the root, verifies rollback, races identical deliveries, and checks replay after reopening the database.
- Startup reconciliation releases an undelivered original merge and reclaims it through the same durable resume path. If the original final event already exists, reconciliation closes the root without enqueuing a resume. Cancellation of a claimed recovery fences the original root and preserves historical child status for the authorized parent.
- The combined app and adapter rerun passed 69 tests across 17 targets. It includes all seven adapter recovery cases, both app resume cases, the previous research and lease regressions, Team model metering and all 15 foreground cancellation cases.

The existing service supervisor claims research resumes alongside delegated child work within the existing worker limit. The Personal gRPC fixture exercises the supervisor and receives the final transcript event on the original stream.

## T09 - product and compatibility gate

- The combined Personal and Team service run passed all 9 tests in `v0274_parallel_research`, `v0274_research_ingress`, `v0273_subagent_product`, `v0273_failure_injection`, and `v0272_web_research_product`.
- The Personal gRPC and Team HTTP tests approve two child plans, observe overlapping Tavily requests against the local fixture, and verify the final citation on the original session stream. Team also verifies the same report through session retrieval and denies a different project. Team fixtures opt into the existing policy through `[web_research] allow_grants = true`.
- The Team revocation test removes project access after the resume lease is claimed. Execution records zero new model dispatches, sends zero additional Tavily requests, and the revoked actor cannot retrieve the transcript.
- The restored-route regression reproduced an attempted model call after a route change. The persisted research digest now includes the nominal model route alongside the bundled research prompt. Its regression verifies zero restored model dispatches and no additional Tavily requests.
- The final application and adapter run passed 107 tests across 21 targets, including both recovery targets, v0.27.2 search routing, all 15 foreground cancellation tests, and the existing Tavily search, extract and transport suites.
- `cargo check --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --bin zen-agent-service` passed.

| Invariant | Evidence and remaining coverage |
| --- | --- |
| B1 Shared budget | The SQLite tests cover the final child allocation race, the shared foreground and resume budget, and idempotent model and Web charging. |
| B2 Dispatch bound | The ledger tests cover stale generations, reserved work released before dispatch and retained spend for uncertain dispatch. The resume regression stops recovery when a prior attempt may have dispatched. |
| B3 Credential scope | Fixtures verify W2 issuance and replay, scope and domain isolation, expiry, and zero Web requests after credential rotation during preparation. Live qualification still requires binding the effective model endpoint and credential revision. Resume uses the canonical session and project route with a nominal route check. Team per-request profile restoration remains pending. |
| B4 Evidence | Application tests cover direct-edge authorization, exact bytes visible to the model, verified origin, scope isolation and conflicts citing independent sources. |
| B5 Delivery | SQLite tests cover concurrent claims and publication, barrier eligibility, interruption before and after the foreground delivery, atomic rollback, stable IDs and historical access. |
| B6 Stop | Application and SQLite tests cover cancellation and disabling research. The Team product test revokes project membership during resume and observes zero new dispatches. The restored worker uses the original lease deadline and existing service shutdown token. |
| B7 Compatibility | Personal and Team readonly products and v0.27.2 serial Web research passed. The legacy CLI help snapshot failures are recorded under T05. |

The pilot remains disabled. Production dispatch and live performance qualification are pending.

## T10 - matched offline evaluation

- On 2026-12-12, `cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --test v0274_research_eval` passed the smoke test. The smoke test covers two-source, three-source, and no-evidence cases. The three-source case reproduced incomplete evidence when the scripted model skipped the extraction cursor. The model now follows the cursor before publishing its report.
- `./scripts/run-v0.27.4-research-eval.ps1 -Mode Replay -OutputDir target/v0274-research-replay-verified` exited 0. The run reused all 24 v0.27.2 cases and two additional independent themes. Each case ran twice in both arms. The arms shared a scripted model, two branch queries, evidence, caps, and W2 approvals. SQLite claim concurrency was one in the serial arm and two in the parallel arm. The manifest records the source and case digests and a fixed 650 ms wait per local provider request.

| Metric | Serial | Parallel |
| --- | ---: | ---: |
| Completed reports | 52 / 52 | 52 / 52 |
| Required facts found | 136 / 136 | 136 / 136 |
| Verified source records | 84 | 84 |
| Local Tavily requests | 184 | 184 |
| Peak concurrent Tavily requests | 1 | 2 |
| End-to-end p50 | 2,827 ms | 1,509 ms |
| End-to-end p95 | 2,863 ms | 1,556 ms |
| Holdout p95 | 2,863 ms | 1,638 ms |

- Overall p95 improved 45.7% and holdout p95 improved 42.8%, against the frozen 15% fixture threshold. Per-pair resource allocations and consumption matched. Each run published one final report and used one resume attempt. Automated approval p95 was 10 ms. The replay recorded zero human approval samples and zero external requests.
- The runner also passed 14 fault and recovery regressions across the product and recovery targets. `faults.json` records exit code 0 for both groups.
- `./scripts/run-v0.27.4-research-eval.ps1 -Mode Live -OutputDir target/v0274-research-live-verified` exited 2 with `BLOCKED`, zero provider requests and zero paid use. Replay latency measures the controlled fixture. Live performance remains unmeasured.
