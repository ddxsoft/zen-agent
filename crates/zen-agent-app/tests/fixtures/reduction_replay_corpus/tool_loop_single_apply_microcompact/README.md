# tool_loop_single_apply_microcompact

Executable fixture data lives in `crates/zen-agent-app/tests/reduction_replay_corpus_smoke.rs`.

This fixture reuses v0.10.3 production reduction helper APIs to exercise a single `ToolLoopRecheck` helper invocation that applies microcompact. It is not the multi-call long tool loop E2E; that carry-forward gate is `long_tool_loop_canary_fixture_utilization_bounded`.

Fixture files must not contain raw prompt dumps, raw tool payload dumps, secrets, credentials, embeddings, or vectors.
