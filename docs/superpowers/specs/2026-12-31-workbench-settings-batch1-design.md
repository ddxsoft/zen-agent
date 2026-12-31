# Batch 1 Design: `zen.workbench/v1` Provider & ZenKB Settings API

**Date:** 2026-12-31  
**Status:** Approved for implementation  
**Edition scope:** `zen-personal` (`zen-agent-http/personal-http`, `zen-agent-service/edition-personal`)

## 1. Goals

Implement Batch 1 of the `zen.workbench/v1` settings extension defined in `zen-workbench/docs/specs/2026-12-31-workbench-settings-api-draft.md`:

1. Extend `GET /api/workbench/v1/capabilities` with additive feature flags:
   - `provider_config_write` (`true` when `WorkbenchProviderControlPort` is wired)
   - `zenkb_config` (`true` when `WorkbenchZenKbControlPort` is wired)
   - `web_search_config` (`false`, reserved for Batch 2)
   - `skills_config_write` (`false`, reserved for Batch 2)
   - `mcp_config_write` (`false`, reserved for Batch 3)
2. Full CRUD + connectivity check + hot-reload for LLM Provider Profiles:
   - `PUT /api/workbench/v1/provider/profiles/{profile_name}`
   - `DELETE /api/workbench/v1/provider/profiles/{profile_name}?expected_revision=N`
   - `POST /api/workbench/v1/provider/profiles/{profile_name}/test`
   - Additive metadata on `GET /api/workbench/v1/provider/profiles` (`revision`, `api_format`, `default_model`, `api_key_env`, `has_secret`, `secret_hint`, `api_version`, `models`)
3. Read/Write/Test/Collections + hot-reload for ZenKB Knowledge Base:
   - `GET /api/workbench/v1/config/zenkb`
   - `PUT /api/workbench/v1/config/zenkb`
   - `POST /api/workbench/v1/config/zenkb/test`
   - `GET /api/workbench/v1/config/zenkb/collections`
4. Synchronize `docs/contracts/workbench-v1.openapi.json` (50 paths / 54 operations) and `workbench_openapi_parity_test`.

## 2. Security & Secret Storage Model

- **Zero plaintext secrets in HTTP responses, SQLite, TOML, or logs:**
  - Mutations accept either `api_key_env` (env var name) or an optional write-only `api_key`.
  - Write-only `api_key` values are persisted exclusively via `ProtectedSecretBackend` (`ServerSecretBackend`: OS keyring on Windows/macOS and desktop Linux; encrypted file on headless Linux).
  - Account keys:
    - Provider profile: `zen-agent/workbench/provider/{profile_name}`
    - ZenKB: `zen-agent/workbench/zenkb/default`
  - SQLite stores only a redacted `secret_hint` (e.g., `sk-...89ab`).
  - Omitting `api_key` on `PUT` preserves the existing stored secret; `clear_secret: true` removes it.
- **Optimistic concurrency:**
  - `provider_profiles` gains `revision INTEGER NOT NULL DEFAULT 1` and `secret_hint TEXT`.
  - `workbench_zenkb_config` is a single-row table (`id = 1`) with `revision INTEGER NOT NULL DEFAULT 1`.
  - Stale `expected_revision` returns `409 Conflict` (`zen.workbench.error/v1`).
  - Deleting the currently active provider profile returns `409 Conflict`.
- **Edition boundaries:**
  - All new workbench endpoints remain gated behind `personal-http` / `edition-personal`.
  - `zen-team` remains free of `desktop-keyring` dependencies.

## 3. LLM Provider Profile Hot-Reload

- `ZenAgentTaiyiDriverFactory` supports injecting an `Arc<dyn CredentialStore>` (`OverrideCredentialStore`) that resolves protected-store secrets first and falls back to `EnvCredentialStore`.
- `SharedProviderControl` holds `Arc<dyn ProtectedSecretBackend>` and resolves the profile secret on save (if active), model switch, profile switch, startup seeding, and connectivity check (`POST .../test`).
- Updating an active profile validates URL/models first, persists the config and secret, and rebuilds/installs `SwitchableChatModel` atomically under `switch_lock`. If credentials are not yet ready, the profile is still persisted with `hot_reloaded: false`.

## 4. ZenKB Managed Backend Bridging & Hot-Reload

- Workbench ZenKB settings are persisted in `workbench_zenkb_config` and bridged internally to a managed personal-edition backend `zenkb-workbench` without modifying any static `<profile>/knowledge/*.toml` backends.
- Endpoint normalization accepts either base origin (`http://127.0.0.1:8080`) or `/api/v1` suffix, enforces HTTPS or loopback HTTP, and rejects userinfo, queries, fragments, redirects, proxies, and unapproved DNS addresses.
- `ZenKbProbeTransport` supports `/api/v1/capabilities` and paginated `/api/v1/collections` discovery without requiring pre-selected `collection_ids`.
- `ReloadableKnowledgeRuntime` wraps `RuntimeKnowledgeDeps` in `Arc<RwLock<_>>` so `KnowledgeService` snapshots the latest registry, coordinator, allowed backend IDs, operator catalog, and prompt retrieval overrides (`top_k`, `timeout_ms`, `score_threshold`, `include_citations`) on every request.
- Saving an enabled ZenKB configuration with selected collection UUIDs and reachable `instance_id` upserts its personal `ExternalSourceTrustPolicy`, attaches `zenkb-workbench`, and swaps the runtime immediately. Disabling or clearing `default_kb_ids` detaches `zenkb-workbench`. Startup automatically restores the saved configuration.

## 5. Verification Plan

- `workbench_openapi_parity_test` (50 paths / 54 operations, forbidden-word check, feature flags & schemas)
- `zen-agent-http` unit & E2E workbench tests
- `zen-agent-adapters` SQLite provider profile / ZenKB store & endpoint tests
- `zen-agent-llm-bridge` `OverrideCredentialStore` tests
- `zen-agent-app` `ReloadableKnowledgeRuntime` hot-reload tests
- `zen-agent-service` integration tests with in-memory `ProtectedSecretBackend` and mock ZenKB HTTP server
- `zen-team` `edition_dependency_boundaries` test & `cargo check -p zen-personal`
