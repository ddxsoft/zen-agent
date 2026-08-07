# MCP Tool Execution Timeout Config Design

> Date: 2026-08-07  
> Status: **Approved** (2026-08-07; protocol max raised to 120 in same slice)  
> Related: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`, `crates/zen-agent-adapters/src/tools/mcp_tool_executor.rs`  
> Implementation plan: `docs/superpowers/plans/2026-08-07-mcp-tool-execution-timeout-config.md`  
> Motivation: live `zen chat` failures with `mcp.tool.execution_timeout` when the model invoked `mcp.tavily.tavily_research` under the fixed 30s executor cap

## 1. Goal

Keep the default MCP tool-execution timeout at **30 seconds**, and allow operators to raise it **per MCP server** via an explicit config field, up to **300 seconds**. In the same slice, raise the protocol timeout ceilings for `timeout_secs` and `request_timeout_secs` from **60 to 120** so stdio/HTTP/SSE JSON-RPC reads can cover longer `tools/call` waits without silently clipping below the executor bound.

Success criteria:

1. Absent / unset `tool_execution_timeout_secs` → behavior identical to today (30s outer timeout, same `mcp.tool.execution_timeout` reason).
2. `tool_execution_timeout_secs = 300` on a server → that server's outer invoke wait and cancellation `max_wait` use 300s.
3. Values `0` or `> 300` for `tool_execution_timeout_secs` fail config load.
4. `timeout_secs` / `request_timeout_secs` accept **1..=120** (was 1..=60); defaults unchanged (`timeout_secs` default 8).
5. `timeout_secs` does **not** drive the outer executor timeout; the two knobs remain distinct.
6. No ACP / Zed protocol changes.

## 2. Motivation (field evidence)

- Session `10b15bd5-10e5-40d0-9073-557ff261c440`: `latest tool: mcp.tavily.tavily_research FAILED` with RPC `mcp.tool.execution_timeout`.
- `zen mcp check tavily` succeeded (`ready`, 5 tools); failure is invoke duration, not trust/catalog admission.
- Outer cap is hardcoded `Duration::from_secs(30)` in `McpToolExecutor`.
- Protocol `timeout_secs` max 60 would still clip long calls even after raising the executor alone.

## 3. Non-Goals

- No ACP / Zed protocol or permission-flow changes.
- No automatic timeout bump based on tool name; operators must set fields.
- No merging `timeout_secs` into tool-execution semantics.
- No global service.json override in this slice (per-server toml only).
- No raising the default outer tool timeout above 30s for unconfigured servers.
- No SQLite schema migration beyond existing config-digest invalidation when the new field is included in the digest.
- No raising protocol max to 300 (this slice: **120**).

## 4. Design

### 4.1 Config fields

In `.zen-agent/mcp/<server>.toml`:

| Field | Type | Default | Rules |
| --- | --- | --- | --- |
| `tool_execution_timeout_secs` | `u64` (optional) | **30** when absent | **1..=300** when present. Distinct from protocol timeouts. |
| `timeout_secs` | `u64` (optional) | **8** | **1..=120** (raised from 60). |
| `request_timeout_secs` | `u64` (optional) | `timeout_secs` | **1..=120** (raised from 60). |
| `connect_timeout_secs` | `u64` (optional) | `min(timeout_secs, 8)` | Still **1..=timeout_secs**. |

Example (Tavily with slow research):

```toml
server_id = "tavily"
enabled = true
transport = "stdio"
timeout_secs = 120
request_timeout_secs = 120
tool_execution_timeout_secs = 300
read_only = true
operator_attest_read_only = true
allowed_tool_names = [
  "tavily_search",
  "tavily_research",
]
```

Effective wait for a single `tools/call` is bounded by **min(protocol timeout, tool_execution_timeout)**. Operators who want long research should raise both; with this example, protocol allows 120s and executor allows 300s → practical cap **120s** until a later slice raises protocol further.

### 4.2 Semantics

| Layer | Source | Bound |
| --- | --- | --- |
| Protocol / stdio session `request(...)` | `timeout_secs` / `request_timeout_secs` | max **120** |
| Outer `tokio::time::timeout` around `invoke_tool` | `tool_execution_timeout_secs` (default 30) | max **300** |
| `ExecutionCancellationSafety::BoundedOnly.max_wait` | same per-server tool-execution value | max **300** |

Rules:

- Missing map entry for a server_id → treat as **30** for tool execution.
- Changing either timeout family must participate in `digest_mcp_config` (new field explicitly; existing fields already digested).
- Error string on outer invoke expiry remains `mcp.tool.execution_timeout`.
- Executor timeout maps are built at runtime composition from the MCP operator catalog (same pattern as `max_response_bytes`). Changing toml requires **service restart** (or equivalent reload that rebuilds the executor) plus `zen mcp check`.

### 4.3 Wiring

1. Parse into `McpServerConfig.tool_execution_timeout_secs: u64` (resolved default 30 after load).
2. Raise validation ceilings for `timeout_secs` / `request_timeout_secs` to 120.
3. Extend `McpToolExecutor` with `tool_execution_timeout_secs_by_server_id: Arc<BTreeMap<String, u64>>`.
4. Thread through `NativeAndLegacyToolExecutor` constructor and `runtime_builder` map construction.
5. Map `McpServerConfig` → `McpOperatorConfigInput` (and gRPC composition if it duplicates the mapping).
6. `cancellation_safety` resolves timeout from the request's MCP tool name / server_id map (fallback 30).

### 4.4 Operator surface

Update `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`:

- default outer tool timeout 30s
- optional `tool_execution_timeout_secs` (1..=300)
- protocol `timeout_secs` / `request_timeout_secs` max now 120
- raise both for slow tools; practical cap is the min
- after change: restart service if needed, then `zen mcp check <server-id>`

### 4.5 Tests

1. Config: absent tool-execution field → 30; `300` ok; `0`/`301` err; `timeout_secs = 120` ok; `timeout_secs = 121` err; `request_timeout_secs = 120` ok; `121` err.
2. Executor: mapped 1s + hanging invoke → `mcp.tool.execution_timeout`; higher mapped timeout allows fake delayed success.
3. Digest includes `tool_execution_timeout_secs` (toggle changes digest).

## 5. Risks and mitigations

| Risk | Mitigation |
| --- | --- |
| Long hangs | Tool-execution cap 300; protocol 120; default outer 30 |
| Operators only raise one knob | Docs: practical cap is min of both |
| Executor map stale after toml edit | Document restart + check |

## 6. Rollback

Remove `tool_execution_timeout_secs` or set to 30; set protocol timeouts ≤ previous values; rebuild/restart; re-`check`. Code rollback restores const-30 executor and protocol max 60.

## 7. Approval record

- Approach: **C** (optional per-server field; default 30)
- Tool-execution max: **300** (user **B**)
- Protocol max this slice: **120** (user amendment 2026-08-07)
- Design conversation approved: 2026-08-07
