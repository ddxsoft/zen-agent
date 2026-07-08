### Task 1: RPC Connect Helper And Shared Utils

**Files:**
- Create: `crates/zen-agent-client/src/connect.rs`
- Create: `crates/zen-agent-client/src/util.rs`
- Modify: `crates/zen-agent-client/src/error.rs`
- Modify: `crates/zen-agent-client/src/lib.rs`
- Test: `crates/zen-agent-client/tests/client_connect_smoke.rs`

**Interfaces:**
- Consumes: M1 `validate_endpoint`, `ClientError`, `ZenAgentClient::connect`.
- Produces:
  - `pub async fn connect_channel(endpoint: &str) -> Result<tonic::transport::Channel, ClientError>`
  - `pub fn map_status(status: tonic::Status) -> ClientError`
  - `pub fn non_empty(value: String) -> Option<String>`（及 `non_zero`, `non_zero_i64`，从 CLI `client.rs:7592-7614` 迁入）

- [ ] **Step 1: 写失败 connect helper 测试**

Create `crates/zen-agent-client/tests/client_connect_smoke.rs`:

```rust
#[test]
fn map_status_produces_rpc_failed() {
    let status = tonic::Status::invalid_argument("bad input");
    let err = zen_agent_client::connect::map_status(status);
    assert!(matches!(
        err,
        zen_agent_client::ClientError::RpcFailed { .. }
    ));
}

#[tokio::test]
async fn connect_channel_rejects_empty_endpoint() {
    let err = zen_agent_client::connect::connect_channel("").await.unwrap_err();
    assert!(matches!(
        err,
        zen_agent_client::ClientError::InvalidEndpoint { .. }
    ));
}
```

- [ ] **Step 2: 运行测试确认失败**

Run:

```powershell
cargo test -p zen-agent-client --test client_connect_smoke -- --list
cargo test -p zen-agent-client --test client_connect_smoke -q
```

Expected: FAIL（模块不存在）。

- [ ] **Step 3: 实现 connect.rs 与 util.rs**

Create `crates/zen-agent-client/src/connect.rs`:

```rust
use crate::error::{validate_endpoint, ClientError};
use tonic::transport::Channel;

pub async fn connect_channel(endpoint: &str) -> Result<Channel, ClientError> {
    validate_endpoint(endpoint)?;
    let endpoint_owned = endpoint.to_owned();
    tonic::transport::Endpoint::from_shared(endpoint_owned.clone())
        .map_err(|err| ClientError::InvalidEndpoint {
            endpoint: endpoint_owned.clone(),
            reason: err.to_string(),
        })?
        .connect()
        .await
        .map_err(|_| ClientError::Unreachable {
            endpoint: endpoint_owned,
        })
}

pub fn map_status(status: tonic::Status) -> ClientError {
    ClientError::RpcFailed {
        code: status.code().to_string(),
        message: status.message().to_owned(),
    }
}
```

Create `crates/zen-agent-client/src/util.rs`（从 CLI `client.rs:7592-7614` 复制三个 fn，签名不变）。

Modify `crates/zen-agent-client/src/lib.rs`:

```rust
pub mod connect;
pub mod util;

pub use connect::{connect_channel, map_status};
pub use util::{non_empty, non_zero, non_zero_i64};
```

- [ ] **Step 4: 运行测试 + check**

Run:

```powershell
cargo test -p zen-agent-client --test client_connect_smoke -q
cargo check -p zen-agent-client --all-targets
```

Expected: PASS。

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-client
git commit -m "feat(client): add connect_channel helper and shared util"
```

---

