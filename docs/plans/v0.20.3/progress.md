# v0.20.3 implementation evidence

Start: 2026-10-06; baseline commit 5ecb70e9. Primary workspace/master, sequential execution, no subagents. Baseline: 31 directed tests passed (CLI exit/typed dispatch and TUI state/sequence). Historical review tests are not new implementation evidence.

| Task | State | RED / GREEN evidence |
| --- | --- | --- |
| 1 Stable errors/startup modes | Complete | RED: real RPC mapping and 2 startup-mode tests failed. GREEN: 27 tests passed, including old-service read-only compatibility. |
| 2 Structured outcomes | Complete | RED: global JSON task list returned Null. GREEN: 14 output, typed dispatch and presentation parity tests passed. Task graph/remaining legacy adapters expose explicit text data. |
| 3 Chat output | Complete | RED: message chat wrote session diagnostics outside OutputSink. GREEN: 11 tests passed; JSON/JSONL/quiet checked as real processes with stream and poll arguments. Live event behavior follows in task 7. |
| 4 TUI recovery | Complete | RED: explicit poll reconnected and failed resync stayed Resyncing. GREEN: 102 recovery/reducer/event-loop/sequence/invariant tests passed; repeated fallback budget stays bounded across resync success. |
| 5 Runtime supervision | Complete | RED: producer error and full-queue renderer failure both exceeded 1s. GREEN: 13 supervision, guard-restoration and bounded queue tests passed. Driver receivers close before blocking producer join. |
| 6 Batch/transport policies | Complete | RED: sparse delta stalled, 3 calls used 3 connections, stalled peer exceeded 500ms. GREEN: 35 client tests passed. Runtime-scoped 32-entry cache; connect 5s, unary response 120s, watch response headers 10s; watcher idle remains separate. |
| 7 Live stream/cancellation | Complete | RED: delayed submit withheld stdout, final JSON answer was Null, pending batch ignored cancellation. GREEN: 36 directed tests passed, including 19 plain-chat/skill/approval tests. JSONL uses bounded live delivery, ordered sequence and one terminal. CLIENT_CANCELLED retains exit 6; server cancellation is not implied. |
| 8 Incremental scrolling | Complete | RED: one tail revision examined all 10,000 heights. GREEN: all 23 scroll/index/viewport/fold tests passed after the growth/shrink oracle exposed and verified repair of empty-tail segment inconsistency. Small tail changes inspect at most 4 heights and 32 index nodes; growth/shrink matches full-layout oracle. Cache invalidation and anchor lookup avoid historical scans. |
| 9 Conversation redaction | Complete | RED: ordinary credential-field discussion was suppressed; character-prefix tests exposed URL username credentials and credentials adjacent to Chinese text; the shared output owner leaked password/API-key values. GREEN: 67 presentation tests, real CLI conversation process cases and CLI/TUI security cases passed. Credential assignments, nested JSON, bearer tokens, key prefixes and URL userinfo are masked; incomplete URL authority is conservative. Shared text, JSON and error output applies value protection while preserving discussion and null fields. TUI payload decoding now stays in typed client methods; operator protection is unchanged. |

Closure verification completed on 2026-10-06. Broad regression found and repaired eager-connect compatibility after a cached lazy channel, simultaneous batch completion/cancellation, explicit-poll retry reset, output-layer event construction, and outdated Windows/help/skill-plan test assumptions. The TUI test service now confirms read-only RPC readiness before mutation checks; Windows snapshots normalize only line endings; skill output tests compare with the service-owned admission plan.

Final verification used CARGO_PROFILE_DEV_DEBUG=0, CARGO_PROFILE_TEST_DEBUG=0, CARGO_INCREMENTAL=0 and CARGO_BUILD_JOBS=1:

```text
cargo test --offline -p zen-agent-client -p zen-agent-presentation -p zen-agent-tui-app -p zen-agent-cli --tests --no-fail-fast -- --test-threads=1
```

The command exited 0: 134 test targets, 987 passed, 0 failed, 4 ignored. Ignored helpers are capture_cli_contract_fixtures, capture_cli_status_success_fixtures, capture_v0_18_4_help_snapshots and staged_binary_pty_probe; no normal acceptance test was skipped. Local full output is target/v0203-verification-final.log (build artifact, not committed).

The Windows-safe scripts/check-workspace-format.ps1 passed for 18 workspace packages and 660 target roots. git diff --check passed. Self-review covered the changed production paths and test contracts; execution stayed sequential on master without subagents. The initial parallel compilation exhausted Windows memory/pagefile capacity; serial compilation succeeded and is documented for repeatability.

Limits: validation covers the affected packages on Windows with local stubs and fake gRPC services, without real model providers or cross-platform release certification. Remaining legacy command adapters use explicit data.text. Conversation protection recognizes documented credential syntax; arbitrary unlabelled or encoded secrets are outside that guarantee. See operator-guide.md for behavior and reproduction instructions.

Development complete=true; release_ready=false. Cargo version remains 0.20.0-alpha.1; no tag, publication or deployment was performed.
