### Task 5: Add Release Closure, Coverage Rows, And Evidence Skeleton

**Files:**
- Create: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md`
- Create: `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
- Create: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
- Modify: `docs/quality/test-coverage-matrix.md`

**Interfaces:**
- Produces M5 docs consumed by release smoke.

- [ ] **Step 1: Create release closure doc**

Required sections:

- Release Scope
- Source Links
- M1 Contract
- M2 Contract
- M3 Contract
- M4 Contract
- M5 Contract
- Operator Topology
- Boundary
- Rollback Boundary
- Validation Status
- Release Decision

Required claims:

- `V0.11.1` closes `Channel Daemon And Transport Registry`.
- M1 added `zen-agent-channeld` binary/config/health with all listeners/pollers default-disabled.
- M2 added `ForwardFeishuCallback` and Email `SubmitChannelIngress` bridge contracts.
- M3 added `ChannelTransportRegistry` and `zen-agent-channel-composition`.
- M4 added Feishu HTTP bridge, fixture Email poll, reconnect/backoff, health, and graceful shutdown.
- M5 adds docs, dual-ingress validation, channeld closed-loop E2E, coverage, scans, and serialized regression.
- Service owns binding/task/outbox/SQLite/LLM/delivery ticker.
- Channeld owns listener/poll supervision only.
- Include every boundary phrase required by Task 1.

- [ ] **Step 2: Create evidence skeleton**

Create `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`:

```markdown
# Zen Agent v0.11.1 M5 Implementation Evidence

> Date: 2026-07-07
> Milestone: V0.11.1-M5 Operator Surfaces And Release Closure
> Status: in-progress

## Scope

M5 adds operator docs, dual-ingress shared deployment validation, channeld closed-loop E2E smoke, coverage matrix rows, release closure smoke, focused carry-forward gates, boundary scans, package checks, and serialized regression evidence.

## Files Changed

Record exact files after implementation.

## Release Smoke

Not yet run during Task 5; Task 5 records the first passing `v0_11_1` release smoke output.

## Channeld Closed-Loop E2E

Not yet run during Task 5; Task 6 records the focused `channeld_closed_loop_smoke` output.

## Focused Carry-Forward Gates

Not yet run during Task 5; Task 6 records the M1-M4 carry-forward gate output.

## Boundary Scans

Not yet run during Task 5; Task 7 records the package check and boundary scan output.

## Serialized Regression

Not yet run during Task 5; Task 8 records `cargo test -q -j 1` output or an exact accepted environment blocker.

## Release Decision

Not yet closed during Task 5; Task 8 records the final release decision.
```

- [ ] **Step 3: Create validation notes skeleton**

Create `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md` with command/status tables for:

- Release Closure Smoke
- Dual-Ingress Validation
- Channeld Closed-Loop E2E
- Focused M1-M4 Carry-Forward Gates
- Package Checks
- Source Scans
- Serialized Regression
- Warnings And Blockers

Set `Status: in-progress`.

- [ ] **Step 4: Add coverage matrix rows**

Add rows at the top of `docs/quality/test-coverage-matrix.md`, newest first:

1. `v0.11.1-M5-release-closure`
2. `v0.11.1-M4-channeld-listener-poll-supervision`
3. `v0.11.1-M3-channel-transport-registry`
4. `v0.11.1-M2-service-bridge-contracts`
5. `v0.11.1-M1-channeld-binary-config`

The M5 row must reference:

- `bins/zen-agent-service/tests/release_closure_smoke.rs`
- `bins/zen-agent-service/tests/channeld_closed_loop_smoke.rs`
- `bins/zen-agent-channeld/tests/channeld_config_smoke.rs`
- `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md`
- `docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md`
- `docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md`
- `docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md`
- `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
- `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
- serialized regression: `cargo test -q -j 1`

Mark M5 `in progress` until Task 8 records final serialized regression. Mark M1-M4 `covered` only if their evidence files exist and focused gates pass.

- [ ] **Step 5: Run release smoke**

```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Expected: release smoke passes once required docs/evidence/matrix strings exist.

- [ ] **Step 6: Commit**

```powershell
git add docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md docs/quality/test-coverage-matrix.md
git commit -m "docs: seed v0.11.1 release closure"
```

---

