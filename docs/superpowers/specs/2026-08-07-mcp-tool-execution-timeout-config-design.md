# MCP Tool Execution Timeout Config Design

> Date: 2026-08-07  
> Status: **Approved for spec** (2026-08-07; awaiting user review of this file before implementation plan)  
> Related: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`, `crates/zen-agent-adapters/src/tools/mcp_tool_executor.rs`  
> Motivation: live `zen chat` failures with `mcp.tool.execution_timeout` when the model invoked `mcp.tavily.tavily_research` under the fixed 30s executor cap

## 1. Goal

Keep the default MCP tool-execution timeout at **30 seconds**, and allow operators to raise it **per MCP server** via an explicit config field, up to **300 seconds**, without changing ACP/Zed behavior or redefining existing `timeout_secs` / `request_timeout_secs` protocol timeouts.

Success criteria:

1. Absent / unset field → behavior identical to today (30s hard timeout, same `mcp.tool.execution_timeout` reason).
2. `tool_execution_timeout_secs = 300` on a server → that server's `tools/call` wait and cancellation `max_wait` use 300s.
3. Values `0` or `> 300` fail config load with a stable validation error.
4. Existing `timeout_secs` (1..=60) remains the stdio/HTTP/SSE protocol request timeout and does **not** drive the outer executor timeout.

## 2. Motivation (field evidence)

- Session `10b15bd5-10e5-40d0-9073-557ff261c440`: `latest tool: mcp.tavily.tavily_research FAILED` with RPC `mcp.tool.execution_timeout`.
- `zen mcp check tavily` succeeded (`ready`, 5 tools); failure is invoke duration, not trust/catalog admission.
- Outer cap is hardcoded:

```rust
const MCP_TOOL_EXECUTION_TIMEOUT: Duration = Duration::from_secs(30);
```

in `McpToolExecutor::execute_tool` / `cancellation_safety`.
- `.zen-agent/mcp/tavily.toml` `timeout_secs = 30` only bounds MCP stdio JSON-RPC reads (config max 60) and cannot override the executor const.

## 3. Non-Goals

- No ACP / Zed protocol or permission-flow changes.
- No automatic timeout bump based on tool name (`tavily_research` etc.); operators must set the field.
- No merging `timeout_secs` into tool-execution semantics.
- No global service.json override in this slice (per-server toml only).
- No raising the default above 30s for unconfigured servers.
- No SQLite schema migration beyond existing config-digest invalidation when the new field is included in the digest.

## 4. Design

### 4.1 Config field

In `.zen-agent/mcp/<server>.toml`:

| Field | Type | Default | Rules |
| --- | --- | --- | --- |
| `tool_execution_timeout_secs` | `u64` (optional) | **30** when absent | Must be in **1..=300** when present. Distinct from `timeout_secs` / `connect_timeout_secs` / `request_timeout_secs`. |

Example (Tavily with slow research allowed):

```toml
server_id = "tavily"
enabled = true
transport = "stdio"
timeout_secs = 30
tool_execution_timeout_secs = 300
read_only = true
operator_attest_read_only = true
allowed_tool_names = [
  "tavily_search",
  "tavily_research",
]
```

### 4.2 Semantics

| Layer | Source | Bound |
| --- | --- | --- |
| Protocol / stdio session `request(...)` | `timeout_secs` / `request_timeout_secs` | unchanged, max 60 |
| Outer `tokio::time::timeout` around `invoke_tool` | `tool_execution_timeout_secs` (default 30) | max 300 |
| `ExecutionCancellationSafety::BoundedOnly.max_wait` | same value as outer invoke timeout for that server | max 300 |

Rules:

- Missing map entry for a server_id → treat as **30**.
- Changing the field must participate in `digest_mcp_config` so catalog currency invalidates and operators re-`check`.
- Error string on invoke expiry remains `mcp.tool.execution_timeout` (stable).

### 4.3 Wiring (mirror existing per-server maps)

Follow the existing `max_result_bytes_by_server_id` pattern:

1. Parse into `McpServerConfig.tool_execution_timeout_secs: u64` (always stored resolved default 30 after load).
2. Extend `McpToolExecutor` with `timeout_secs_by_server_id: Arc<BTreeMap<String, u64>>` (or `Duration` map).
3. Thread through `NativeAndLegacyToolExecutor` / service composition constructors that already pass transport + result-bound maps.
4. On execute: `Duration::from_secs(map.get(server_id).copied().unwrap_or(30))`.

Stdio inner `McpStdioSession.timeout` stays driven by protocol `timeout_secs`. If an operator sets `tool_execution_timeout_secs = 300` but leaves `timeout_secs = 30`, a single long `tools/call` may still fail at the **protocol** layer first. Document that for slow tools operators should raise **both** when needed:

- `tool_execution_timeout_secs` up to 300 for the executor/cancel bound
- `timeout_secs` / `request_timeout_secs` up to **60** (current protocol max) for the JSON-RPC read

If protocol max 60 remains insufficient for some research calls, that is a **follow-up** (raise protocol max or stream/progress); out of scope here. This slice still unlocks waits up to min(executor, protocol) and makes the executor no longer the silent 30s cliff when protocol is already 60.

### 4.4 Operator surface

Update `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md` with a short note:

- default 30s outer tool timeout
- optional `tool_execution_timeout_secs` (1..=300)
- distinct from `timeout_secs`
- after change: re-run `zen mcp check <server-id>`

No new CLI subcommand.

### 4.5 Tests

Minimum:

1. Config load: absent → resolved 30; `300` ok; `0` / `301` err.
2. Executor smoke: server mapped to 1s + hanging invoke → `mcp.tool.execution_timeout`; mapped higher timeout allows completion under fake client delay.
3. Digest includes the new field (toggle changes digest / invalidates currency) if existing digest tests cover sibling fields the same way.

## 5. Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Long hangs tie up cancel/wait budgets | Cap at 300; default stays 30; cancel path uses same bound |
| Protocol 60s still clips research | Document dual knob; follow-up if needed |
| Operators expect `timeout_secs` alone to fix chat | Explicit field name + operator guide note |

## 6. Rollback

Remove `tool_execution_timeout_secs` from toml (or set to 30), rebuild/restart service as required for config reload path, re-`check`. Code rollback reverts to const-30 behavior.

## 7. Approval record

- Approach: **C** (optional per-server field; default 30)
- Max: **300** seconds (user choice **B**)
- Design conversation approved: 2026-08-07
