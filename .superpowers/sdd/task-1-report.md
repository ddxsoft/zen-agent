# Task 1 Report

Status: BLOCKED

## What I implemented

- Added `crates/zen-agent-client/src/connect.rs` with:
  - `pub async fn connect_channel(endpoint: &str) -> Result<tonic::transport::Channel, ClientError>`
  - `pub fn map_status(status: tonic::Status) -> ClientError`
- Added `crates/zen-agent-client/src/util.rs` with migrated shared helpers:
  - `non_empty`
  - `non_zero`
  - `non_zero_i64`
- Updated `crates/zen-agent-client/src/lib.rs` to:
  - expose `connect` and `util` modules
  - re-export `connect_channel`, `map_status`, `non_empty`, `non_zero`, `non_zero_i64`
  - route `ZenAgentClient::connect` through `connect_channel` to reuse the new helper path
- Added `crates/zen-agent-client/tests/client_connect_smoke.rs` with the smoke tests required by the brief

`crates/zen-agent-client/src/error.rs` did not require behavioral changes for Task 1 because the existing `validate_endpoint` and `ClientError` variants already matched the briefed interfaces.

## TDD evidence

### RED

Added the failing test first in `crates/zen-agent-client/tests/client_connect_smoke.rs`.

Commands run:

```powershell
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo test -p zen-agent-client --test client_connect_smoke -- --list
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo test -p zen-agent-client --test client_connect_smoke -q
```

Observed failure before implementation:

```text
error[E0433]: failed to resolve: could not find `connect` in `zen_agent_client`
 --> crates\zen-agent-client\tests\client_connect_smoke.rs:4:33
  |
4 |     let err = zen_agent_client::connect::map_status(status);
  |                                 ^^^^^^^ could not find `connect` in `zen_agent_client`

error[E0433]: failed to resolve: could not find `connect` in `zen_agent_client`
  --> crates\zen-agent-client\tests\client_connect_smoke.rs:13:33
   |
13 |     let err = zen_agent_client::connect::connect_channel("")
   |                                 ^^^^^^^ could not find `connect` in `zen_agent_client`
```

This is the expected RED state from the brief: the module did not exist yet.

### GREEN

Commands run:

```powershell
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo test -p zen-agent-client --test client_connect_smoke -q
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo check -p zen-agent-client --all-targets
```

Results:

- `cargo test -p zen-agent-client --test client_connect_smoke -q`: PASS (`2 passed; 0 failed`)
- `cargo check -p zen-agent-client --all-targets`: PASS

## Files changed

- `crates/zen-agent-client/src/connect.rs`
- `crates/zen-agent-client/src/lib.rs`
- `crates/zen-agent-client/src/util.rs`
- `crates/zen-agent-client/tests/client_connect_smoke.rs`

## Self-review

- `connect_channel` follows the exact mapping requested by the brief:
  - validates endpoint
  - converts endpoint parse errors to `ClientError::InvalidEndpoint`
  - converts connect failures to `ClientError::Unreachable`
- `map_status` returns `ClientError::RpcFailed` with tonic status code/message
- The utility helpers were copied from the CLI helper block with unchanged signatures
- `ZenAgentClient::connect` now reuses the helper, which keeps the connection path consistent for later M2 migrations
- No prohibited files were touched
- No `run_*_command` signatures were changed
- No `--json` or `zen call` work was added

## Concerns

- Required commit is blocked by git index permissions.

Exact command:

```powershell
git add crates/zen-agent-client; git commit -m "feat(client): add connect_channel helper and shared util"
```

Exact output:

```text
fatal: Unable to create 'E:/taiyi-soft/zen-agent/.git/index.lock': Permission denied
fatal: Unable to create 'E:/taiyi-soft/zen-agent/.git/index.lock': Permission denied
```

- There is a pre-existing unrelated modification in `.superpowers/sdd/task-1-brief.md`; I did not alter or revert it.

## Task 1 review-fix follow-up

Status: BLOCKED

### Root cause

- `crates/zen-agent-client/src/connect.rs` mapped `tonic::Status` into `ClientError::RpcFailed` with `status.message().to_owned()`.
- That left the raw RPC status text in the stored error payload and relied on display-time formatting to redact it later.
- The review finding is correct: redaction has to happen when `ClientError::RpcFailed.message` is created.

### TDD evidence

Added a focused regression test in `crates/zen-agent-client/tests/client_connect_smoke.rs` that inspects the stored `ClientError::RpcFailed.message` and asserts a Bearer token is not preserved.

RED command:

```powershell
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo test -p zen-agent-client --test client_connect_smoke map_status_redacts_bearer_token_in_stored_message -q
```

RED output:

```text
running 1 test
map_status_redacts_bearer_token_in_stored_message --- FAILED

failures:

---- map_status_redacts_bearer_token_in_stored_message stdout ----

thread 'map_status_redacts_bearer_token_in_stored_message' (35604) panicked at crates\zen-agent-client\tests\client_connect_smoke.rs:17:13:
raw token leaked into stored rpc message: Bearer secret.token.value denied
note: run with `RUST_BACKTRACE=1` environment variable to display a backtrace


failures:
    map_status_redacts_bearer_token_in_stored_message

test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s

error: test failed, to rerun pass `-p zen-agent-client --test client_connect_smoke`
```

GREEN command:

```powershell
$env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'; cargo test -p zen-agent-client --test client_connect_smoke map_status_redacts_bearer_token_in_stored_message -q
```

GREEN output:

```text
running 1 test
.
test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out; finished in 0.00s
```

### Fix applied

- Updated `map_status` to use the existing `zen_agent_client::error::redact_sensitive` helper before storing the RPC message in `ClientError::RpcFailed.message`.
- Extended `crates/zen-agent-client/tests/client_connect_smoke.rs` with a focused regression proving a Bearer token is redacted at mapping time, not just when formatting for display.

### Commit attempt

Required command:

```powershell
git add crates/zen-agent-client/src/connect.rs crates/zen-agent-client/tests/client_connect_smoke.rs .superpowers/sdd/task-1-report.md
```

Exact output:

```text
fatal: Unable to create 'E:/taiyi-soft/zen-agent/.git/index.lock': Permission denied
```
