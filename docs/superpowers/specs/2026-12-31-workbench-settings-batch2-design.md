# Batch 2 Design: `zen.workbench/v1` Web Search & Skills Settings API

**Date:** 2026-12-31  
**Status:** Approved for implementation  
**Edition scope:** `zen-personal` (`zen-agent-http/personal-http`, `zen-agent-service/edition-personal`)

## 1. Goals

Implement Batch 2 of the `zen.workbench/v1` settings extension defined in `zen-workbench/docs/specs/2026-12-31-workbench-settings-api-draft.md`:

1. Extend `GET /api/workbench/v1/capabilities` feature flags:
   - `web_search_config` (`true` when `WorkbenchWebSearchControlPort` is wired)
   - `skills_config_write` (`true` when `WorkbenchSkillsControlPort` is wired)
   - `mcp_config_write` (`false`, reserved for Batch 3)
2. Web Search Configuration (`web_search_config`):
   - `GET /api/workbench/v1/config/web-search`
   - `PUT /api/workbench/v1/config/web-search`
   - `POST /api/workbench/v1/config/web-search/test`
3. Skills Configuration (`skills_config_write`):
   - `GET /api/workbench/v1/config/skills`
   - `PUT /api/workbench/v1/config/skills`
4. Synchronize `docs/contracts/workbench-v1.openapi.json` (**53 paths / 59 operations**) and `workbench_openapi_parity_test`.

## 2. Web Search Architecture

- **Persistence:** Singleton SQLite table `workbench_web_search_config` (`id = 1`, `revision`, `enabled`, `provider`, `endpoint`, `api_key_env`, `secret_hint`, `max_results`, `safe_search`, `allowed_domains_json`, `blocked_domains_json`, `updated_at`).
- **Security & Secret Storage:**
  - Optimistic concurrency via `expected_revision` (`409 Conflict` on stale write).
  - Supports `api_key_env` and write-only `api_key` stored exclusively in `DynProtectedSecretBackend` at account `zen-agent/workbench/web-search/default`; SQLite stores only redacted `secret_hint`.
  - Omitting `api_key` preserves existing stored secret; `clear_secret: true` removes it.
  - Endpoints validated via `normalize_workbench_web_search_endpoint` (HTTPS or loopback HTTP only; rejects userinfo, query, fragment, backslash, port 0).
- **Hot-Reload & Startup Restore:**
  - `ReloadableWebRetrievalRuntime` wraps `Option<RuntimeWebRetrievalDeps>` in `Arc<RwLock<_>>`.
  - `TavilyWebRetrieval::new_with_endpoint` enables configuring custom compatible HTTPS or loopback mock endpoints.
  - `WebSearchPolicyOverrides` enforces `max_results`, `allowed_domains`, and `blocked_domains` inside `RetrievalRuntime`.
  - `POST /config/web-search/test` runs a minimal dry-run search (`max_results: 1`, `Basic` depth) without mutating `revision`.

## 3. Skills Configuration Architecture

- **Persistence:** Singleton SQLite table `workbench_skills_config` (`id = 1`, `revision`, `extra_dirs_json`, `auto_refresh_catalog`, `default_workspace_skills_json`, `updated_at`).
- **Allowlist Boundary:**
  - `extra_dirs` (max 16, deduplicated) relative paths resolve against `workspace_root`.
  - Canonical paths must lie strictly under one of: `workspace_root`, `profile_dir`, or controlled user home roots (`~/.zen-agent`, `~/.agents`, `~/.dsh`, `~/.codex`, `~/.claude`).
  - Rejects symlinks/reparse points, bare home root, system directories, and out-of-bounds traversal.
- **Hot-Reload & Startup Restore:**
  - `FilesystemSkillCatalog` stores dynamic `extra_dirs: Arc<RwLock<Vec<PathBuf>>>` with `set_extra_dirs` invalidating `snapshot_cache` immediately.
  - Scan precedence remains `static < profile < extra_dirs < workspace`.
  - When `auto_refresh_catalog = true`, `PUT /config/skills` triggers an immediate catalog refresh.

## 4. Verification Plan

- `workbench_openapi_parity_test` (53 paths / 59 ops)
- `zen-agent-http` unit tests for `web_search` and `skills_config`
- `zen-agent-adapters` SQLite store, `normalize_workbench_web_search_endpoint`, and `FilesystemSkillCatalog::set_extra_dirs` unit tests
- `zen-agent-app` `ReloadableWebRetrievalRuntime` unit test
- `zen-agent-service` E2E tests (mock Tavily HTTP server + Skills allowlist & live discovery)
- `cargo check -p zen-personal` and `cargo check -p zen-team`
