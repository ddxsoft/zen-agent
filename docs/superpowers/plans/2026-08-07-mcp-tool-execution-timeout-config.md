# MCP Tool Execution Timeout Config Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add optional per-server `tool_execution_timeout_secs` (default 30, max 300) for the MCP tool executor outer timeout, and raise protocol `timeout_secs` / `request_timeout_secs` ceilings from 60 to 120 so slow MCP tools are not clipped by either layer alone.

**Architecture:** Parse and validate the new field in `mcp_config`, thread it through `McpOperatorConfigInput` + digest, build a per-server timeout map into `McpToolExecutor` the same way `max_response_bytes` is wired today, and use that map for both `execute_tool`’s `tokio::time::timeout` and `cancellation_safety.max_wait`. Separately widen protocol timeout validation to `1..=120`.

**Tech Stack:** Rust workspace (`zen-agent-adapters`, `zen-agent-app`, `zen-agent-service`); existing MCP config/executor smokes; operator docs under `docs/operations/`.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-08-07-mcp-tool-execution-timeout-config-design.md` (Approved)
- Default `tool_execution_timeout_secs = 30` when absent
- `tool_execution_timeout_secs` must be in `1..=300`
- Protocol `timeout_secs` / `request_timeout_secs` must be in `1..=120` (was `1..=60`)
- Do not make `timeout_secs` drive the outer executor timeout
- Outer expiry reason remains exactly `mcp.tool.execution_timeout`
- No ACP / Zed changes
- Cargo target dir on every cargo command:

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
```

---

## File map

| File | Responsibility |
| --- | --- |
| `crates/zen-agent-adapters/src/mcp_config.rs` | Parse/validate `tool_execution_timeout_secs`; raise protocol max to 120 |
| `crates/zen-agent-adapters/tests/mcp_config_smoke.rs` | Config accept/reject matrix |
| `crates/zen-agent-adapters/src/tools/mcp_tool_executor.rs` | Per-server outer timeout + cancel `max_wait` |
| `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs` | Pass timeout map into `McpToolExecutor` |
| `crates/zen-agent-adapters/tests/mcp_tool_executor_smoke.rs` | Executor timeout behavior |
| `crates/zen-agent-app/src/mcp/operator.rs` | Field on `McpOperatorConfigInput`; digest membership |
| `crates/zen-agent-app/src/app/runtime_builder.rs` | Build timeout map from operator catalog |
| `crates/zen-agent-app/src/app/services/extensions.rs` | Map `McpServerConfig` → operator input |
| `bins/zen-agent-service/src/grpc.rs` | Map loader field → operator input at service compose |
| `crates/zen-agent-app/src/app/test_support/mcp.rs` (+ other sample configs as needed) | Compile-fix struct literals |
| `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md` | Operator dual-knob note |

---

### Task 1: Config parse + protocol ceiling 120

**Files:**
- Modify: `crates/zen-agent-adapters/src/mcp_config.rs`
- Modify: `crates/zen-agent-adapters/tests/mcp_config_smoke.rs`

**Interfaces:**
- Consumes: existing `RawMcpServerConfig` / `parse_mcp_server_config` path
- Produces: `McpServerConfig.tool_execution_timeout_secs: u64` (always resolved); protocol max **120**

- [ ] **Step 1: Write the failing config tests**

Append to `crates/zen-agent-adapters/tests/mcp_config_smoke.rs` (follow existing temp-dir load helpers in that file):

```rust
#[test]
fn mcp_config_defaults_tool_execution_timeout_to_30() {
    // minimal valid stdio toml WITHOUT tool_execution_timeout_secs
    // assert loaded config.tool_execution_timeout_secs == 30
}

#[test]
fn mcp_config_accepts_tool_execution_timeout_300() {
    // tool_execution_timeout_secs = 300
    // assert == 300
}

#[test]
fn mcp_config_rejects_tool_execution_timeout_zero_and_301() {
    // assert load errors contain "tool_execution_timeout_secs"
}

#[test]
fn mcp_config_accepts_timeout_secs_120_and_rejects_121() {
    // timeout_secs = 120 ok; 121 fails with "between 1 and 120"
}

#[test]
fn mcp_config_accepts_request_timeout_secs_120_and_rejects_121() {
    // request_timeout_secs = 120 ok; 121 fails with "between 1 and 120"
}
```

Use the same fixture style as existing tests in that file (write toml under a temp `.zen-agent/mcp` dir and call `load_mcp_server_configs_from_dir`).

- [ ] **Step 2: Run tests to verify they fail**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke mcp_config_defaults_tool_execution_timeout_to_30 mcp_config_accepts_tool_execution_timeout_300 mcp_config_rejects_tool_execution_timeout_zero_and_301 mcp_config_accepts_timeout_secs_120_and_rejects_121 mcp_config_accepts_request_timeout_secs_120_and_rejects_121 -q
```

Expected: FAIL (missing field / still validating against 60 / compile error).

- [ ] **Step 3: Implement config changes**

In `mcp_config.rs`:

1. Add to `McpServerConfig`:
   `pub tool_execution_timeout_secs: u64,`
2. Add to `RawMcpServerConfig`:
   `tool_execution_timeout_secs: Option<u64>,`
3. After existing timeout parsing, resolve:

```rust
let tool_execution_timeout_secs = raw.tool_execution_timeout_secs.unwrap_or(30);
if tool_execution_timeout_secs == 0 || tool_execution_timeout_secs > 300 {
    return Err(anyhow!(
        "mcp tool_execution_timeout_secs must be between 1 and 300"
    ));
}
```

4. Change protocol validation messages/limits:

```rust
if timeout_secs == 0 || timeout_secs > 120 {
    return Err(anyhow!("mcp timeout_secs must be between 1 and 120"));
}
// ...
if request_timeout_secs == 0 || request_timeout_secs > 120 {
    return Err(anyhow!("mcp request_timeout_secs must be between 1 and 120"));
}
```

5. Include `tool_execution_timeout_secs` in the `Ok(McpServerConfig { ... })` struct literal.

- [ ] **Step 4: Run tests to verify they pass**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke -q
```

Expected: PASS

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-adapters/src/mcp_config.rs crates/zen-agent-adapters/tests/mcp_config_smoke.rs
git commit -m "feat(mcp): add tool_execution_timeout_secs and raise protocol max to 120"
```

---

### Task 2: Executor per-server timeout map

**Files:**
- Modify: `crates/zen-agent-adapters/src/tools/mcp_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/tests/mcp_tool_executor_smoke.rs`

**Interfaces:**
- Consumes: `McpToolExecutor` constructors; `parse_normalized_mcp_tool_name`
- Produces: constructors that accept `tool_execution_timeout_secs_by_server_id: BTreeMap<String, u64>`; resolve timeout per server (default 30)

- [ ] **Step 1: Write the failing executor timeout tests**

Add a hanging MCP client and tests in `mcp_tool_executor_smoke.rs`:

```rust
struct HangingMcpClient;

#[async_trait::async_trait]
impl McpClientPort for HangingMcpClient {
    // implement all required methods; for invoke_tool:
    async fn invoke_tool(&self, _request: McpInvokeToolRequest) -> Result<McpInvokeToolResult> {
        tokio::time::sleep(std::time::Duration::from_secs(3600)).await;
        unreachable!()
    }
    // other methods: return simple Ok defaults / Err("unused") matching existing fakes in-repo
}

#[tokio::test]
async fn mcp_tool_executor_times_out_using_per_server_map() {
    let executor = McpToolExecutor::new_with_transport_result_bound_and_timeout_maps(
        Arc::new(HangingMcpClient),
        BTreeMap::new(),
        BTreeMap::new(),
        [("docs".to_owned(), 1_u64)].into(),
    );
    let err = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "mcp.docs.search_docs".to_owned(),
            input_json: "{}".to_owned(),
            context: ToolExecutionContext::test_default(),
            backend: Some(ToolBackend::McpStdio),
        })
        .await
        .expect_err("must time out");
    assert!(err.to_string().contains("mcp.tool.execution_timeout"));
}

#[tokio::test]
async fn mcp_tool_executor_cancellation_safety_uses_per_server_timeout() {
    let executor = McpToolExecutor::new_with_transport_result_bound_and_timeout_maps(
        Arc::new(HangingMcpClient),
        BTreeMap::new(),
        BTreeMap::new(),
        [("docs".to_owned(), 45_u64)].into(),
    );
    let request = ToolExecutionRequest {
        tool_name: "mcp.docs.search_docs".to_owned(),
        input_json: "{}".to_owned(),
        context: ToolExecutionContext::test_default(),
        backend: Some(ToolBackend::McpStdio),
    };
    match executor.cancellation_safety(&request) {
        ExecutionCancellationSafety::BoundedOnly { max_wait } => {
            assert_eq!(max_wait, std::time::Duration::from_secs(45));
        }
        other => panic!("unexpected safety: {other:?}"),
    }
}
```

If `McpClientPort` is large, prefer wrapping `McpStdioClient::fake_for_test_with_runtime` only if you can inject delay; otherwise implement the minimal trait stub by copying another adapter test fake’s method list.

- [ ] **Step 2: Run tests to verify they fail**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_tool_executor_smoke mcp_tool_executor_times_out_using_per_server_map mcp_tool_executor_cancellation_safety_uses_per_server_timeout -q
```

Expected: FAIL (constructor / map missing; still hard-coded 30).

- [ ] **Step 3: Implement executor + native wrapper**

In `mcp_tool_executor.rs`:

1. Keep `const DEFAULT_MCP_TOOL_EXECUTION_TIMEOUT_SECS: u64 = 30;`
2. Add field:
   `tool_execution_timeout_secs_by_server_id: Arc<BTreeMap<String, u64>>,`
3. Initialize empty map in existing constructors.
4. Add constructor (name may match test):

```rust
pub fn new_with_transport_result_bound_and_timeout_maps(
    mcp_client: Arc<dyn McpClientPort>,
    transports_by_server_id: BTreeMap<String, String>,
    max_result_bytes_by_server_id: BTreeMap<String, usize>,
    tool_execution_timeout_secs_by_server_id: BTreeMap<String, u64>,
) -> Self
```

5. Add helper:

```rust
fn tool_execution_timeout_for(&self, server_id: &str) -> std::time::Duration {
    let secs = self
        .tool_execution_timeout_secs_by_server_id
        .get(server_id)
        .copied()
        .unwrap_or(DEFAULT_MCP_TOOL_EXECUTION_TIMEOUT_SECS)
        .max(1);
    std::time::Duration::from_secs(secs)
}
```

6. In `cancellation_safety`: parse server id from `request.tool_name` when possible; on parse failure use default 30; return `BoundedOnly { max_wait: self.tool_execution_timeout_for(&server_id) }`.
7. In `execute_tool`: replace const timeout with `self.tool_execution_timeout_for(&server_id)` after parsing the name.
8. Keep error map_err message exactly `"mcp.tool.execution_timeout"`.

In `native_and_legacy_tool_executor.rs`:

- Extend `for_p4_m3_with_mcp_client_and_transport_and_result_bound_maps` to also take the timeout map **or** add a new `for_p4_m3_with_mcp_client_and_transport_result_bound_and_timeout_maps` that calls the new `McpToolExecutor` constructor.
- Prefer adding the new method and keep the old method as a thin wrapper that passes `BTreeMap::new()` for timeouts (preserves callers).

- [ ] **Step 4: Run tests to verify they pass**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_tool_executor_smoke -q
cargo test -p zen-agent-adapters --test cancellation_qualification_smoke -q
```

Expected: PASS

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-adapters/src/tools/mcp_tool_executor.rs crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs crates/zen-agent-adapters/tests/mcp_tool_executor_smoke.rs
git commit -m "feat(mcp): honor per-server tool execution timeout in executor"
```

---

### Task 3: Operator input, digest, and runtime wiring

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/operator.rs`
- Modify: `crates/zen-agent-app/src/app/runtime_builder.rs`
- Modify: `crates/zen-agent-app/src/app/services/extensions.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `crates/zen-agent-app/src/app/test_support/mcp.rs` (and any other `McpOperatorConfigInput { ... }` literals that fail to compile)
- Modify: `crates/zen-agent-app/src/mcp/catalog_snapshot.rs` / `catalog_projection.rs` test helpers if they construct the struct

**Interfaces:**
- Consumes: `McpServerConfig.tool_execution_timeout_secs`
- Produces: `McpOperatorConfigInput.tool_execution_timeout_secs: u64` included in `digest_mcp_config`; runtime builder map into executor

- [ ] **Step 1: Write the failing digest test**

In `crates/zen-agent-app/src/mcp/operator.rs` tests (next to `digest_mcp_config_changes_when_operator_attest_toggles`):

```rust
#[test]
fn digest_mcp_config_changes_when_tool_execution_timeout_changes() {
    let mut config = sample_operator_config();
    let d1 = digest_mcp_config(&config);
    config.tool_execution_timeout_secs = 300;
    let d2 = digest_mcp_config(&config);
    assert_ne!(d1, d2);
}
```

Also add `tool_execution_timeout_secs: 30` to `sample_operator_config()`.

- [ ] **Step 2: Run test to verify it fails**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app digest_mcp_config_changes_when_tool_execution_timeout_changes -q
```

Expected: FAIL (field missing).

- [ ] **Step 3: Wire field end-to-end**

1. Add `pub tool_execution_timeout_secs: u64` to `McpOperatorConfigInput`.
2. Add `"tool_execution_timeout_secs": config.tool_execution_timeout_secs` inside `digest_mcp_config` JSON.
3. In `extensions.rs` mapping from `McpServerConfig` → `McpOperatorConfigInput`, set:
   `tool_execution_timeout_secs: config.tool_execution_timeout_secs,`
4. In `bins/zen-agent-service/src/grpc.rs` MCP catalog mapping (~line 706), set the same field from `mcp.tool_execution_timeout_secs`.
5. In `runtime_builder.rs`, switch to the constructor that accepts the timeout map and build:

```rust
runtime_options
    .mcp_operator_config_catalog
    .configs
    .iter()
    .map(|config| {
        (
            config.server_id.clone(),
            config.tool_execution_timeout_secs,
        )
    })
    .collect::<BTreeMap<_, _>>()
```

6. Fix all compile breaks in test support struct literals: set `tool_execution_timeout_secs: 30` (or the fixture’s intended value).

- [ ] **Step 4: Run focused compile/tests**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app digest_mcp_config_changes_when_tool_execution_timeout_changes -q
cargo check -p zen-agent-service -q
cargo test -p zen-agent-adapters --test mcp_config_smoke -q
cargo test -p zen-agent-adapters --test mcp_tool_executor_smoke -q
```

Expected: PASS / clean check.

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-app/src/mcp/operator.rs crates/zen-agent-app/src/app/runtime_builder.rs crates/zen-agent-app/src/app/services/extensions.rs bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/src/app/test_support crates/zen-agent-app/src/mcp
git commit -m "feat(mcp): wire tool execution timeout through operator catalog and runtime"
```

---

### Task 4: Operator docs + local pilot note

**Files:**
- Modify: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`
- Optional local (do not commit secrets): `.zen-agent/mcp/tavily.toml`

**Interfaces:**
- Consumes: approved spec behavior
- Produces: operator-facing dual-knob instructions

- [ ] **Step 1: Update operator guide**

Add a short section after “Configure and trust” or under “Check, inspect, and invoke”:

```markdown
## Timeouts

- Outer tool invoke / cancel wait: optional `tool_execution_timeout_secs` (default 30, max 300).
- Protocol JSON-RPC read: `timeout_secs` / `request_timeout_secs` (default 8 / same, max 120).
- Effective single-call wait is `min(protocol, tool_execution)`.
- For slow tools (for example `tavily_research`), raise both; then restart `zen-agent-service` so the executor map reloads, and run `zen mcp check <server-id>`.
```

- [ ] **Step 2: (Operator-only) Adjust local tavily.toml if desired**

```toml
timeout_secs = 120
request_timeout_secs = 120
tool_execution_timeout_secs = 300
```

Do not commit API keys. Commit toml only if the repo already tracks that local profile and the team wants the pilot defaults shared.

- [ ] **Step 3: Commit docs**

```powershell
git add docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md
git commit -m "docs(ops): document MCP tool execution and protocol timeout knobs"
```

---

### Task 5: Verification gate

**Files:**
- None new (run existing suites)

- [ ] **Step 1: Run focused regression**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke -q
cargo test -p zen-agent-adapters --test mcp_tool_executor_smoke -q
cargo test -p zen-agent-app digest_mcp_config_changes_when_tool_execution_timeout -q
```

Expected: PASS

- [ ] **Step 2: Manual operator path (optional live)**

1. Set tavily timeouts as above.
2. Restart `zen-agent-service`.
3. `zen mcp check tavily`
4. `zen chat` → ask for search; if model picks `tavily_research`, confirm no `mcp.tool.execution_timeout` within 120s (protocol still caps at 120).

- [ ] **Step 3: Final commit only if Step 2 produced tracked doc/code tweaks; otherwise stop**

---

## Spec coverage checklist

| Spec requirement | Task |
| --- | --- |
| Default outer timeout 30 | Task 1 + 2 |
| Optional field max 300 | Task 1 |
| Protocol max 120 | Task 1 |
| Distinct knobs | Task 1 + 4 |
| Executor + cancel use map | Task 2 |
| Digest includes new field | Task 3 |
| Runtime wiring from catalog | Task 3 |
| Operator docs dual-knob / restart | Task 4 |
| Stable `mcp.tool.execution_timeout` | Task 2 |

## Placeholder / consistency scan

- Constructor name in Task 2 must match between executor, native wrapper, runtime_builder, and tests.
- Field name everywhere: `tool_execution_timeout_secs` (not `execution_timeout_secs`).
- Protocol error strings must say `between 1 and 120` after Task 1.
