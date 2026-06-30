# hard_limit_compaction_disabled

Executable fixture data lives in `crates/zen-agent-app/tests/reduction_replay_corpus_smoke.rs`.

This fixture reuses v0.10.3 production reduction helper APIs to validate honest `ContextExhausted` behavior when compaction is disabled and hard-limit pressure is crossed in the reduction-on path. The default-off path preserves default behavior and is not expected to exhaust. This fixture does not require on beats off.

Fixture files must not contain raw prompt dumps, raw tool payload dumps, secrets, credentials, embeddings, or vectors.
