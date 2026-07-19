# grok-build ACP 0.10.4 compatibility observations

These neutral JSON-RPC inputs were derived from observable stdio behavior in
`grok-build` commit `8adf9013a0929e5c7f1d4e849492d2387837a28d` (Apache-2.0),
which used `agent-client-protocol` 0.10.4 and schema 0.11.4. The inspected
sources were:

- `crates/codegen/xai-grok-test-support/src/acp_client.rs`
- `crates/codegen/xai-grok-shell/tests/test_built_binary_e2e.rs`

The fixtures retain only protocol-neutral behavior: string and numeric request
IDs, escaped slash method names, and the initialize/new/prompt lifecycle. They
exclude all `x.ai/*` extensions, `xai.api_key` authentication, GROK environment
configuration, session load/replay, automatic `AllowOnce`, the 64 MiB line
limit, queue capacity 64, and the Windows NUL workaround. grok-build's Windows
behavior is best-effort evidence only and never replaces Zen's Windows stdio
tests.

`__CWD__` is replaced by an absolute test working directory before a fixture is
sent. Responses are asserted against ACP standard fields in the Rust test;
private Grok extensions are intentionally not captured.

## Standard tool update observation

The tool update observation is derived from the standard fields accepted by the
documented client harness at grok-build commit
`8adf9013a0929e5c7f1d4e849492d2387837a28d`. The inspected sources remain:

- `crates/codegen/xai-grok-test-support/src/acp_client.rs`
- `crates/codegen/xai-grok-shell/tests/test_built_binary_e2e.rs`

`tool_updates.jsonl` is a synthetic, protocol-neutral replay using only
standard `session/update` ordering and standard tool fields. It is not
captured raw grok output. Zen Agent's official ACP 1.2.0/schema 1.4.0 typed
fixtures remain authoritative.

This observation excludes x.ai extensions, authentication, automatic allow
behavior, private update kinds, renderer behavior and transport
implementation. It does not claim packaged-client certification.
