# Zen Agent Taiyi LLM v0.4 Operator Notes

Date: 2026-06-03

## Runtime Pin

Updated 2026-10-27: the bridge pins all five `taiyi-llm` crates to published git tag `v0.4.3`, locked to commit `b2b11649b2fe7ca8d16f18122f647564ceadc4d1`. This supersedes the initial `v0.4.0` pin. See the [v0.4.3 upgrade and validation record](2026-10-27-taiyi-llm-v0.4.3-upgrade.md). There is no committed branch or local path dependency.

## Operator Impact

Normal provider startup remains controlled by `zen-agent` provider profiles. Readiness state, trust state, credential environment names, active profile selection, UI state, and persistence are unchanged.

Catalog validation is available as an explicit guard for future hardening. It is not enforced by the current service construction path, so an unsupported or missing catalog entry does not block normal startup unless code explicitly calls `TaiyiChatModel::from_runtime_projection_with_catalog_validation(...)`.

## Covered Bridge Checks

- Catalog dependency availability.
- Provider/model route projection.
- Capability validation against catalog metadata.
- Optional usage cost estimation from catalog prices.
- Deterministic route selection over host-owned routes.
- Optional catalog-validated model constructor.

## Validation Notes

Bridge validation passed with `cargo test -p zen-agent-llm-bridge -q`.

Service validation was attempted with `cargo test -p zen-agent-service -q`, but the environment ran out of disk space while compiling the service lib test artifact. This is an environment capacity issue, not a catalog enforcement failure.

## Rollback

To roll back this alignment, return the `taiyi-llm-*` bridge dependencies to `tag = "v0.3.0"`, remove `taiyi-llm-catalog`, and remove the catalog wrapper module/tests. Then refresh `Cargo.lock` and rerun the bridge test suite.
