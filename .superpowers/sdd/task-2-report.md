# Task 2 Report: Shared Dual-Ingress Deployment Validation

## Implementation

Added a shared validation helper in `crates/zen-agent-core/src/deployment_ingress.rs`:
- `PublicIngressExposure`
- `DualIngressWarning`
- `validate_single_public_ingress_per_adapter`

The helper groups enabled public exposures by `adapter_id`, emits one warning per adapter with more than one public route, and keeps the warning payload redaction-safe by only carrying process names, route kinds, adapter id, count, and reason code.

Updated `crates/zen-agent-core/src/lib.rs` to export the new module and symbols.

Updated `bins/zen-agent-channeld/tests/channeld_config_smoke.rs` with the shared dual-ingress smoke test from the brief and a small local harness shim so the test crate can exercise the shared source file without adding a new package dependency.

## RED evidence

I first added the smoke test, then ran:

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
```

The filtered test failed as expected before the shared helper existed in working form. The assertion failed with `left: 0` and `right: 1`, showing the validation returned no warning for the shared dual-ingress case.

## GREEN evidence

After implementing and exporting the helper, I ran the full green set:

```powershell
cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list
cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q
cargo check -p zen-agent-core --all-targets
cargo check -p zen-agent-channeld --all-targets
```

Results:
- channeld smoke list: passed
- channeld dual-ingress smoke: passed
- zen-agent-core check: passed
- zen-agent-channeld check: passed

## Files changed

- [crates/zen-agent-core/src/deployment_ingress.rs](../../crates/zen-agent-core/src/deployment_ingress.rs)
- [crates/zen-agent-core/src/lib.rs](../../crates/zen-agent-core/src/lib.rs)
- [bins/zen-agent-channeld/tests/channeld_config_smoke.rs](../../bins/zen-agent-channeld/tests/channeld_config_smoke.rs)

## Self-review

- The new helper is minimal and deterministic.
- The warning payload avoids the sensitive values called out in the brief.
- The helper ignores disabled exposures and blank adapter ids.
- The smoke test asserts the exact reason code, adapter id, and public route count.

## Concerns

- `zen-agent-channeld` does not directly depend on `zen-agent-core` in this workspace, so the smoke test uses a local path-inclusion shim to exercise the shared source file. The production helper itself is exported from `zen-agent-core`, and the core/channeld `cargo check` runs passed, but a direct package dependency would be cleaner if manifest ownership expands later.

## Commit

- `63c79e6` - `feat: add shared dual ingress validation`

## Review follow-up

Removed the local `#[path]` shim from the channeld smoke test and switched it to the exported `zen_agent_core` crate surface via a dev-dependency on `zen-agent-core`.

## Files changed

- [bins/zen-agent-channeld/tests/channeld_config_smoke.rs](../../bins/zen-agent-channeld/tests/channeld_config_smoke.rs)
- [bins/zen-agent-channeld/Cargo.toml](../../bins/zen-agent-channeld/Cargo.toml)
- [Cargo.lock](../../Cargo.lock)

## Test output summary

- `cargo test -p zen-agent-channeld --test channeld_config_smoke -- --list`: passed, listed 15 tests including `shared_dual_ingress_configuration_is_rejected_or_warned`
- `cargo test -p zen-agent-channeld --test channeld_config_smoke shared_dual_ingress_configuration_is_rejected_or_warned -q`: passed, `1 passed; 0 failed`
- `cargo check -p zen-agent-core --all-targets`: passed
- `cargo check -p zen-agent-channeld --all-targets`: passed
