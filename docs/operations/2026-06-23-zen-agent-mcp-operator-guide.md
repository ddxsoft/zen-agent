# Zen Agent v0.9.0 MCP Operator Guide

## Scope

v0.9.0 exposes only checked, trusted, exact-allowlisted, read-only MCP tools. A server is not model-visible merely because it is configured or reachable.

Supported pilot identities are Tavily (`tavily-search`) and Brave (`brave_web_search`). CI uses offline stdio fixtures; it never contacts their hosted services.

## Configure and trust

Create one `.zen-agent/mcp/<server>.toml` configuration. Keep credentials as references only: use `[[credentials]]` for named credential sources, `env_keys`, `credential_ref`, `credential_env_keys`, and `[[header_bindings]]` for HTTP header injection. These fields may name a secret source but must never contain a secret value. Use an exact `allowed_tool_names` list and `read_only = true`. Prefix-only allowlists (`allowed_tool_name_prefixes`) are not model-visible authorization.

Optional: set `operator_attest_read_only = true` when the remote server omits `annotations.readOnlyHint` but you explicitly attest allowlisted tools as read-only for model projection. It also requires a non-empty `allowed_tool_names`. This is a local admission control, not proof of remote side-effect freedom. Changing the flag invalidates the current catalog snapshot; run `zen mcp check <server-id>` again. Inspect shows `operator_attest_read_only` and `read_only_source` (`remote_hint` / `operator_attested` / `mixed` / `remote_explicit_write` / `none`).

For stdio, trust requires `transport=stdio`, MCP credential scope, read permission, `allow_local_process=true`, `secret_injection_mode=env_reference_only`, and redacted diagnostics. HTTP additionally requires `allow_network_egress=true`.

Use the operator-provided next action, or upsert trust explicitly:

```text
zen config external-source-trust upsert --source-kind mcp --source-id mcp.<server-id> --transport stdio --allow-local-process --credential-scope mcp --permission read
```

## Timeouts

- Outer tool invoke / cancel wait: optional `tool_execution_timeout_secs` (default **30**, max **300**).
- Protocol JSON-RPC read: `timeout_secs` / `request_timeout_secs` (default **8** / same as `timeout_secs`, max **120**).
- Effective single-call wait is `min(protocol, tool_execution)`.
- For slow tools (for example `tavily_research`), raise both; then restart `zen-agent-service` so the executor map reloads, and run `zen mcp check <server-id>`.

## Check, inspect, and invoke

1. Run `zen mcp check <server-id>`.
2. Inspect with `zen mcp inspect <server-id>`; a successful check records a redacted evidence record and a sanitized catalog snapshot in the `mcp_catalog_snapshots` table.
3. Only an enabled server with current config digest, current trust/tool-policy revision, trusted state, and exact allowlisted read-only descriptor is projected as `mcp.<server-id>.<tool>`.
4. Invoke through the normal session tool path. Existing policy, approval, budget, and output-compaction controls still apply.

Changing trust policy, exact tool allowlist, credential environment binding, or other catalog config invalidates visibility immediately. Run an explicit check again to create a new current snapshot.

`max_response_bytes` is measured in bytes end-to-end: adapter responses and tool invocation output use the configured per-server bound.

## Failure and rollback

Stable operator reasons include `mcp.trust.missing_policy`, `mcp.trust.transport_denied`, `mcp.operator.credential.missing`, `mcp.operator.transport.unauthorized`, and `mcp.operator.check.succeeded`. A failed check never replaces a prior snapshot.

Rollback is forward-only: disable the server or revoke/replace trust. The SQLite snapshot table is additive and is not dropped. Existing snapshots become unusable when their config or policy key is no longer current.

## Optional live verification

Live Tavily/Brave verification is manual only and requires `ZEN_AGENT_LIVE_MCP=1` plus user-provisioned credentials. It is not a CI requirement and must not be used to claim release verification without separately recorded evidence.

`readOnlyHint` and `read_only = true` are admission controls, not proof that a remote service has no side effects.

## Local HTTP MCP (loopback)

Local services may use plaintext loopback only when `allow_localhost = true` is explicit; for loopback this flag is required. `allow_insecure_http` is consulted only for non-loopback plaintext, so it is optional here and should be omitted unless needed (minimal privilege). The loopback host set is `localhost`, `127.0.0.1`, and `*.localhost`; the parser does not accept IPv6 literals such as `::1`. Other hosts without TLS fail with `mcp.transport.tls_required`, and loopback without `allow_localhost` fails with `mcp.transport.localhost_denied`.

```toml
server_id = "animation"
transport = "http"
endpoint_url = "http://127.0.0.1:18080/mcp"
allow_localhost = true
read_only = true
allowed_tool_names = ["animation_project_inspect", "animation_run_show", "animation_shot_inspect"]
operator_attest_read_only = true   # only when the server omits readOnlyHint
```

- `operator_attest_read_only` never overrides an explicit `readOnlyHint: false`; such tools stay invisible.
- `read_only_source` reports `remote_hint`, `operator_attested`, `mixed`, `remote_explicit_write`, or `none`.
- Create trust with the full command, then run `zen mcp check <server-id>` and `zen mcp inspect <server-id>`:

```powershell
zen config external-source-trust upsert --source-kind mcp --source-id mcp.<server-id> `
  --transport http --allow-network-egress --credential-scope mcp --permission read
```

## Installing the animation-cli skill

Ensure `SKILL.md` has `name`, `description`, `version`, and `category` — the Animation repo currently omits `version` and `category`, so the package is invalid until fixed — then copy `animation-agent-cli/skills/animation-cli/` into `<workspace>/.zen-agent/skills/animation-cli/` and verify with `zen skill packages inspect animation-cli --json` (its `data.version`). For the digest, use the local per-file manifest from the compatibility record; if a server-recorded hash is needed, follow that record's import → activate → export-package sequence. The catalog list JSON carries no `version`/`digest` field. Keep referenced files (for example `references/common.md`) inside the package directory; relative references outside the package are rejected.

