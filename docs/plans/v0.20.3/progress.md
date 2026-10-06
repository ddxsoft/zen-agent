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
| 9 Conversation redaction | Complete | RED: ordinary credential-field discussion was suppressed; extended character-prefix tests exposed URL username credentials. GREEN: 67 presentation tests, real CLI conversation process cases and CLI/TUI security cases passed. Credential assignments, nested JSON, bearer tokens, key prefixes and URL userinfo are masked; incomplete URL authority is conservative. TUI payload decoding now stays in typed client methods; operator protection is unchanged. |

Closure verification is in progress. Broad regression found and repaired eager-connect compatibility after a cached lazy channel, simultaneous batch completion/cancellation, explicit-poll retry reset, output-layer event construction, and outdated Windows/help/skill-plan test assumptions. Final broad counts will be recorded after the last run.

Development complete=false; release_ready=false. No version bump or formal release is authorized in this phase.
