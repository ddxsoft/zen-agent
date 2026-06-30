# replay_baseline_covered

Executable fixture data lives in `crates/zen-agent-app/tests/reduction_replay_corpus_smoke.rs`.

This fixture reuses v0.10.3 production reduction helper APIs to cover replay guard skip when the candidate source range is already included in replay baseline ranges.

Fixture files must not contain raw prompt dumps, raw tool payload dumps, secrets, credentials, embeddings, or vectors.
