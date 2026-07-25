# MCP Operator Attest Read-Only Design

> Date: 2026-07-24  
> Status: **Approved** (2026-07-24; execute inline on main workspace)  
> Related: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`, v0.9 MCP dual-gate (local allowlist ∧ remote `readOnlyHint`)  
> Implementation plan: `docs/superpowers/plans/2026-07-24-mcp-operator-attest-read-only.md`

## 1. Goal

Give operators an **explicit, auditable** way to project allowlisted MCP tools as model-visible **read** tools when the remote server omits `annotations.readOnlyHint: true`, without:

- silently treating config `read_only = true` as a remote hint,
- forging upstream MCP protocol responses via ad-hoc wrappers as the product default,
- weakening the default dual-gate for untrusted servers.

Success (Tavily pilot):

1. With `operator_attest_read_only = true`, exact `allowed_tool_names`, trust, and current check snapshot, tools become `permission=read`, `availability=available`, `visibility=VISIBLE`.
2. `zen chat` can invoke `mcp.tavily.tavily_search` (and other allowlisted names) instead of falling back to `native.shell.run`.
3. Diagnostics distinguish `remote_hint` vs `operator_attested`.
4. Default remains unchanged when the new field is absent/`false`.

## 2. Motivation (field evidence)

- `zen mcp check tavily` → `ready` / `tools: 5` only proves initialize + catalog shape.
- Session diagnostics: `mcp.tavily.*` registered but `permission=dangerous`, `availability=disabled`, `visibility=FILTERED_SCOPE`.
- Cause: `map_mcp_tools_list_result` defaults missing `readOnlyHint` to `false` (`mcp_protocol.rs`); `normalize_mcp_catalog` then forces `InternalOnly` + `Disabled` (`mcp_catalog.rs`).
- Config `read_only = true` is a load gate only today; it does not participate in projection.

## 3. Non-Goals

- No claim that attestation proves remote side-effect freedom (same disclaimer as `readOnlyHint`).
- No automatic wrapper/`npx` shim as the built-in product path.
- No prefix-based model authorization (`allowed_tool_name_prefixes` stays diagnostics-only).
- No HTTP/SSE mutation enablement; attestation only affects **read projection** for allowlisted tools.
- No changing trust upsert semantics beyond digest invalidation when the new flag toggles.
- No SQLite schema migration beyond existing snapshot invalidation via config digest.

## 4. Design

### 4.1 Config field

In `.zen-agent/mcp/<server>.toml`:

| Field | Type | Default | Rules |
| --- | --- | --- | --- |
| `operator_attest_read_only` | `bool` | `false` (absent ⇒ false) | Only legal when `read_only = true`. If `true` and `allowed_tool_names` is empty → config invalid (`mcp.config.attest_requires_allowlist`). |

Example:

```toml
server_id = "tavily"
enabled = true
transport = "stdio"
read_only = true
operator_attest_read_only = true
allowed_tool_names = [
  "tavily_search",
  "tavily_extract",
  "tavily_crawl",
  "tavily_map",
  "tavily_research",
]
```

Thread the field through:

- `McpServerConfig` (adapters config loader)
- `McpOperatorConfigInput` (app operator)
- `digest_mcp_config` JSON (must include the field so toggle invalidates current snapshot)
- gRPC composition mapping in `bins/zen-agent-service/src/grpc.rs`

### 4.2 Projection rule

Keep sanitized snapshot tools as stored from the live catalog (`read_only` from remote hint unchanged in the snapshot row).

At **registry projection** (`project_snapshot_tools_for_config`):

For each snapshot tool `T` that is in `config.allowed_tool_names`:

```text
effective_read_only =
  T.read_only
  OR (config.operator_attest_read_only AND config.read_only)

project_as_descriptor.read_only = effective_read_only
```

Then pass descriptors into `normalize_mcp_catalog` unchanged otherwise.

**Model-visible conjunctive gates (updated):**

```text
enabled
∧ trust_state == trusted
∧ current snapshot (config digest + policy revision)
∧ name ∈ allowed_tool_names
∧ effective_read_only == true
∧ no registry conflict
```

Stdio “allow mutation into registry then disable” path remains for non-read tools when attest is off; with attest on, allowlisted tools become `effective_read_only` and thus `ToolPermissionLevel::Read` + `ToolScope::ModelVisible`.

### 4.3 Diagnostics

| Surface | Addition |
| --- | --- |
| `zen mcp inspect <id>` | Show `operator_attest_read_only: true\|false`. When true and tools were projected via attest, show `read_only_source` summary: `remote_hint` / `operator_attested` / `mixed` (per-server aggregate over allowlisted snapshot tools). |
| Session / tool diagnostics | Existing `permission` / `visibility` already reflect projection; attested tools must show `permission=read`, `visibility=VISIBLE` (or provider wire-name equivalent). |
| Check evidence message (optional, cheap) | If attest enabled and ≥1 allowlisted tool lacked remote `read_only`, append a redacted note such as `operator_attest_read_only applied for N allowlisted tools without remote readOnlyHint` (no secrets). |

Do **not** rewrite persisted catalog snapshot `read_only` bits to true solely because of attest; attestation is a **projection-time** operator decision keyed by current config digest.

### 4.4 Compatibility / boundaries

| Case | Behavior |
| --- | --- |
| Field absent | Identical to today (default false). |
| `operator_attest_read_only=true` without `read_only=true` | Config load error (already require `read_only=true`; keep that and reject attest if somehow false). |
| Attest true, empty allowlist | Config load error. |
| Remote later adds real `readOnlyHint` | Still fine; `effective_read_only` true via either path; `read_only_source` may become `remote_hint` or `mixed`. |
| Toggle attest or allowlist | Config digest changes → prior snapshot not current → must `zen mcp check` again. |
| Trust missing / blocked | Still no projection (`trust_state != trusted`). |
| Tool not in allowlist | Never projected, even with attest. |
| Wrapper approach | Remains a valid **operator-local** workaround; not required once attest ships. |
| Docs | Operator guide: attest is local admission, not remote side-effect proof (same sentence class as `readOnlyHint`). |

### 4.5 Security posture

- Default stays fail-closed for missing hints.
- Attest is opt-in, exact-allowlist scoped, digest-tracked, and visible in inspect.
- No elevation of permission beyond Read for attested tools.
- No change to approval/budget/sandbox gates after visibility.

## 5. Acceptance

1. Config smoke: parse/reject matrix for the new field.
2. Catalog projection unit/smoke: missing remote `read_only` + attest → model-visible Read tool; attest false → still filtered.
3. Operator workflow / tool registry smoke: after check, `list_visible_tools_for_model` contains `mcp.<server>.<tool>`.
4. Docs: operator guide + known-limitations one-liner updated.
5. Manual: tavily.toml with attest → check → `zen chat` uses MCP search (not curl) when appropriate.

## 6. Open points (resolved in this draft)

| Question | Decision |
| --- | --- |
| Persist attested flag into snapshot tool rows? | **No** — projection-time only. |
| Per-tool attest list? | **No** for v1 — server-level flag ∧ `allowed_tool_names` is enough. |
| HTTP/SSE? | **Same rule** on shared projection path. |
