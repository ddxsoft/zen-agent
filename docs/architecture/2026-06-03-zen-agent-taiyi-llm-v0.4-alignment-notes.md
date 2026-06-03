# Zen Agent Taiyi LLM v0.4 Alignment Notes

Date: 2026-06-03

## Scope

`zen-agent-llm-bridge` now pins the Taiyi runtime crates to `taiyi-llm` git tag `v0.4.0` and depends on `taiyi-llm-catalog` from the same tag. The bridge keeps its role as the host-owned adapter boundary: `ChatModelPort`, provider profile readiness/trust, credential resolution, TUI state, and persistence remain in `zen-agent`.

## Integrated v0.4 Surfaces

- Runtime crates: `taiyi-llm-core`, `taiyi-llm-config`, `taiyi-llm-reliable`, and `taiyi-llm-adapters` are pinned to `v0.4.0`.
- Catalog crate: `taiyi-llm-catalog` is available to the bridge and covered by a dependency smoke test.
- Catalog projection: `ProviderApiFormat` maps to catalog `ProviderKind`, provider status maps to `CapabilityRequirement`, and runtime profile routes can be projected to `LlmRoute` candidates.
- Capability validation: the bridge exposes `validate_status_against_catalog` and an explicit `TaiyiChatModel::from_runtime_projection_with_catalog_validation(...)` constructor.
- Cost estimation: the bridge exposes `estimate_status_usage_cost(...)` as a thin wrapper over catalog pricing.
- Route selection: the bridge exposes `select_catalog_routes_for_host(...)` while keeping route ownership in `zen-agent`.

## Boundary Decision

Catalog validation is opt-in. The existing `TaiyiChatModel::from_runtime_projection(...)` constructor and service startup path remain unchanged. This avoids moving provider readiness, trust, credential, or runtime profile policy into `taiyi-llm` as a hidden startup behavior change.

## Verification Evidence

- `cargo test -p zen-agent-llm-bridge --test catalog_dependency_smoke -q`
- `cargo test -p zen-agent-llm-bridge --test catalog_projection -q`
- `cargo test -p zen-agent-llm-bridge --test catalog_cost -q`
- `cargo test -p zen-agent-llm-bridge --test catalog_route_selection -q`
- `cargo test -p zen-agent-llm-bridge --test config_projection -q`
- `cargo test -p zen-agent-llm-bridge --test taiyi_chat_model_smoke -q`
- `cargo test -p zen-agent-llm-bridge -q`

`cargo test -p zen-agent-service -q` was attempted on 2026-06-03 and failed during test artifact compilation with `no space on device`; no service catalog enforcement code was changed.
