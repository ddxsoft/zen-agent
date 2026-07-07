### Task 8: Run Serialized Regression And Close v0.11.1

**Files:**
- Modify: `docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
- Modify: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
- Modify: `docs/quality/test-coverage-matrix.md`

**Interfaces:**
- Consumes: all previous M5 tasks.
- Produces: closed release docs and final coverage state.

- [ ] **Step 1: Run full serialized regression**

```powershell
$env:CARGO_BUILD_JOBS = '1'
$env:NO_PROXY = '*'
cargo test -q -j 1
```

Expected: pass.

If it fails:

- If failure is a code regression, fix the regression with a narrow test-first change and rerun focused plus full regression.
- If failure is an environment blocker, record exact command, start time, elapsed time, error text, and why release closure is or is not allowed.
- Do not mark M5 closed unless the blocker is explicitly accepted by project policy.

- [ ] **Step 2: Update docs from in-progress to closed**

After full regression passes:

- Set release closure `Status: closed`.
- Set operator guide `Status: complete`.
- Set known limitations `Status: complete`.
- Set rollback boundary `Status: complete`.
- Set validation notes `Status: complete`.
- Set M5 evidence `Status: complete`.
- Update M5 coverage matrix row to `covered`.
- In release closure `Validation Status`, mark release smoke, dual-ingress validation, channeld closed-loop E2E, focused gates, package checks, boundary scans, and serialized regression as PASS.
- In release decision, state `v0.11.1` is closed on `2026-07-07` as Channel Daemon And Transport Registry release closure with service-owned runtime truth and channeld thin daemon boundary.

- [ ] **Step 3: Run final smoke and docs grep**

```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
cargo test -p zen-agent-service --test channeld_closed_loop_smoke -- --list
cargo test -p zen-agent-service --test channeld_closed_loop_smoke feishu_channeld_path_closes_loop_under_explicit_config -q
rg -n "Status: in-progress|M5 remains in progress" docs\architecture\v0.11\v0.11.1 docs\operations\2026-07-07-zen-agent-v0.11.1-* docs\plans\v0.11.1\2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md
```

Expected:

- Release smoke list includes both v0.11.1 tests.
- E2E smoke list includes the channeld closed-loop test.
- Filtered release and E2E tests pass.
- In-progress grep has no matches in v0.11.1 M5 closure docs.

- [ ] **Step 4: Commit**

```powershell
git add docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md docs/quality/test-coverage-matrix.md
git commit -m "docs: close v0.11.1 release"
```

---

## M5 Exit Criteria

- v0.11.1 release closure smoke exists and passes.
- Shared dual-ingress validation returns `DUAL_INGRESS_WARNING` for service HTTP + channeld public exposure on the same `adapter_id`.
- Channeld closed-loop E2E proves Feishu HTTP -> channeld -> service-owned ingress/task/outbox/ticker -> sent under explicit config.
- Operator guide documents co-located topology, service/channeld responsibilities, health surfaces, checkpoint semantics, dual-ingress rule, and redaction.
- Known limitations explicitly state no channeld runtime truth, no channeld SQLite, no channeld LLM, no channeld delivery ticker, no production Email/IMAP/SMTP, no streaming egress, no worker lease, no pairing UX, no `SubmitIngress`, no new channel family production readiness, no cross-host TLS productization, and no automatic live peer discovery.
- Rollback boundary preserves service truth and describes disabling channeld ingress/poll separately from service delivery ticker.
- Coverage matrix has M1-M5 v0.11.1 rows.
- Focused M1-M4 carry-forward gates pass.
- Boundary scans find no unacceptable secret/raw payload leaks or false release claims.
- `cargo fmt --all -- --check` passes.
- `cargo test -q -j 1` passes or an exact accepted environment blocker is recorded; release closure should prefer a pass.
- Release docs link this M5 plan and M5 evidence.

## Stop Conditions

- Any release doc says channeld owns binding/task/outbox/runtime truth, writes SQLite, calls LLM, or ticks delivery.
- Any release doc claims production Email/IMAP/SMTP, streaming egress, worker lease, pairing UX, unified `SubmitIngress`, new channel family production readiness, cross-host TLS productization, or automatic live peer discovery.
- Coverage matrix marks M5 covered before release smoke, dual-ingress validation, channeld E2E, focused gates, boundary scans, package checks, and serialized regression are recorded.
- A filtered test reports `0 tests`.
- Boundary scans reveal real token/secret/raw payload exposure in public docs, CLI/TUI/gRPC output, channeld health, or runtime diagnostics.
- Channeld gains forbidden dependencies: `zen-agent-app`, `zen-agent-service`, `zen-agent-llm-bridge`, or `sqlx`.
- Full serialized regression fails with an unaccepted code regression.

## Handoff To v0.11.2

After M5 closes, v0.11.2 may start from a stable Channel Daemon And Transport Registry baseline:

- channeld is the official thin daemon for Feishu webhook and fixture Email poll supervision;
- service remains the runtime truth owner and delivery ticker owner;
- registry resolution is shared between service/app and channeld;
- dual public ingress for the same adapter is documented and validated through shared deployment config;
- channeld closed-loop E2E is covered before streaming egress or worker lease work begins.
