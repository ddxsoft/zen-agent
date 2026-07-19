# Official ACP v1 tool-call wire fixtures

These JSONL fixtures are authoritative for Zen Agent's locked
`agent-client-protocol` 1.2.0 and `agent-client-protocol-schema` 1.4.0
dependencies recorded in `Cargo.lock`.

The Rust compatibility test compares every JSONL value with SDK-typed values.
It covers the initial tool call and pending, in-progress, completed and failed
updates, including denied failure metadata. The 16 KiB output-summary boundary
is generated and checked in Rust instead of storing an opaque 16 KiB fixture
blob.

The ordering fixture records the required session notification before the
terminal prompt response. Fixture JSON excludes `rawInput`, `rawOutput`,
`locations`, private extensions and secrets.

Any ACP SDK or schema dependency change requires deliberate review and
regeneration of these fixtures from the locked typed representation.
