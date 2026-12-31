# Workbench Settings Batch 3 Design: MCP Server Configuration Write API

**Date:** 2026-12-31  
**Status:** Approved (Option A: read-only default + governed `read_only = false`)  
**Scope:** `zen-agent` (`zen-personal` / `edition-personal` / `personal-http`)

## 1. Overview & Capability Flag

Extends `GET /api/workbench/v1/capabilities` to report `features.mcp_config_write = true` when `WorkbenchState.mcp_config_control` is attached (personal edition only; `zen-team` remains `false` / `403`).

### Endpoints
- `GET /api/workbench/v1/mcp/servers/{server_id}/config`
  - Reads `<workspace_root>/.zen-agent/mcp/{server_id}.toml` through the strict validator and returns `{ schema_version, server_id, revision, config }` with zero plaintext secrets.
- `PUT /api/workbench/v1/mcp/servers/{server_id}/config`
  - Validates `expected_revision`, Option A invariants, and round-trips generated TOML through `parse_and_validate_mcp_server_toml` before atomically writing `<workspace_root>/.zen-agent/mcp/{server_id}.toml`, incrementing the SQLite revision, and hot-reloading runtime state.
- `DELETE /api/workbench/v1/mcp/servers/{server_id}/config?expected_revision={n}`
  - Validates `expected_revision`, removes the TOML file and revision row, revokes associated MCP tool grants, closes active handles/sessions, and hot-reloads runtime state.

## 2. Security Boundaries

1. **Path & Symlink Containment**
   - `server_id` must satisfy `McpServerId::new` (`1..=64` ASCII `[a-z0-9_-]`).
   - Rejects symlinks and Windows reparse points on `.zen-agent`, `.zen-agent/mcp`, and `{server_id}.toml`.
   - Canonicalized MCP directory must stay inside canonicalized `<workspace_root>`.
2. **Zero Plaintext Secrets**
   - `stdio` accepts `env_vars` (names only, mapped to `env_keys`).
   - `http` / `sse` accept `header_envs` (`[{ name, env_var, value_format }]`), deterministically generating `[[credentials]]` and `[[header_bindings]]` with `mcp.workbench.{server_id}.{header}` references.
   - Secret-like values and `=` are rejected.
3. **Option A: Governed Write Mode (`read_only = false`)**
   - `read_only = true` is default and forbids mutation fields.
   - `read_only = false` is allowed only when all existing `mcp_config.rs` governance invariants pass:
     - non-empty `allowed_tool_names` and `allowed_mutation_tools` (subset, unique, excluding `__connect`/`__disconnect`),
     - valid `mutation_risk_class` (`write_workspace` for `stdio`; `write_external` or `vcs_mutation` for `http`/`sse`),
     - non-root relative `mutation_scope` for `stdio` (omitted for `http`/`sse`),
     - TLS required (`allow_insecure_http = false`) for remote write mode,
     - bounded `mutation_grant_ttl_secs`, `mutation_max_input_bytes`, and `mutation_max_output_bytes`.
   - Writing config never auto-grants trust policies or tool grants.

## 3. Optimistic Concurrency & Mutex

- Table `workbench_mcp_config_revisions (server_id PRIMARY KEY, revision INTEGER NOT NULL DEFAULT 0, updated_at TEXT NOT NULL)`.
- Unrecorded servers start at revision `0`; stale `expected_revision` returns `409 Conflict`.
- `PUT`/`DELETE` share `InFlightMcpServerOpGuard` with `check` and `revoke_*` so mutations never race with active MCP operations.

## 4. Hot-Reload Architecture

1. Shared `Arc<RwLock<McpOperatorConfigCatalogInput>>` between `ControlPlaneGrpc`, `ExtensionServiceDeps`, and `RuntimeArchitecture`.
2. `McpClientRouter` stores routes behind `Arc<RwLock<BTreeMap<String, McpRoute>>>` with `replace_routes(...)`.
3. `McpToolExecutor` reads transport/result-bound/timeout maps from `ReloadableMcpToolMetadata` (`Arc<RwLock<McpToolMetadataMaps>>`).
4. `ServiceWorkbenchMcpConfigControl` closes the affected server handle, reloads `.zen-agent/mcp/`, and atomically updates catalog, tool metadata, credential pool, HTTP/SSE clients, and router routes.

## 5. Verification

- Adapter unit tests: SQLite revision concurrency, TOML render/validate round-trip (read-only + governed write + rejection), `McpClientRouter::replace_routes`.
- HTTP unit tests & OpenAPI parity (54 paths / 62 operations).
- Service E2E tests: `PUT` stdio read-only, governed `write_workspace`, remote `http` with `header_envs`, `409` conflict, `DELETE` grant revocation + detach, and symlink/junction rejection.
- `cargo check -p zen-personal` and `cargo check -p zen-team` clean with 0 errors.
