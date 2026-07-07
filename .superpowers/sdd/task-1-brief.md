### Task 1: Freeze v0.11.1 Release Closure Smoke

**Files:**
- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Interfaces:**
- Consumes: `read_workspace_file(relative: &str) -> String`.
- Produces:
  - `fn v0_11_1_release_closure_links_channeld_operator_limits_and_rollback()`
  - `fn v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted()`

- [ ] **Step 1: Add docs-linking release smoke**

Append near the existing v0.11.0 release closure tests:

```rust
#[test]
fn v0_11_1_release_closure_links_channeld_operator_limits_and_rollback() {
    let design = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-channel-daemon-transport-registry-design.md",
    );
    let milestones = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-development-milestones.md",
    );
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md");
    let validation = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md",
    );
    let evidence = read_workspace_file(
        "docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md",
    );
    let matrix = read_workspace_file("docs/quality/test-coverage-matrix.md");
    let source = format!(
        "{design}\n{milestones}\n{closure}\n{operator}\n{limitations}\n{rollback}\n{validation}\n{evidence}\n{matrix}"
    );

    for milestone in [
        "V0.11.1-M1",
        "V0.11.1-M2",
        "V0.11.1-M3",
        "V0.11.1-M4",
        "V0.11.1-M5",
    ] {
        assert!(source.contains(milestone), "missing milestone {milestone}");
    }
    for contract in [
        "Channel Daemon And Transport Registry",
        "zen-agent-channeld",
        "ForwardFeishuCallback",
        "fixture Email poll",
        "ChannelTransportRegistry",
        "service-owned delivery ticker",
        "single public callback URL",
        "DUAL_INGRESS_WARNING",
        "channeld closed-loop E2E",
        "legacy service HTTP",
        "rollback boundary",
        "cargo test -q -j 1",
    ] {
        assert!(
            source.contains(contract),
            "missing v0.11.1 contract {contract}"
        );
    }
    assert!(
        closure.contains("2026-07-07-zen-agent-v0.11.1-m5-release-closure-implementation-plan.md")
    );
    assert!(closure.contains("2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md"));
}
```

- [ ] **Step 2: Add boundary audit smoke**

Append:

```rust
#[test]
fn v0_11_1_boundary_audit_keeps_channeld_thin_and_redacted() {
    let closure = read_workspace_file(
        "docs/architecture/v0.11/v0.11.1/2026-07-07-zen-agent-v0.11.1-release-closure.md",
    );
    let operator = read_workspace_file(
        "docs/operations/2026-07-07-zen-agent-v0.11.1-channeld-operator-guide.md",
    );
    let limitations =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-known-limitations.md");
    let rollback =
        read_workspace_file("docs/operations/2026-07-07-zen-agent-v0.11.1-rollback-boundary.md");
    let source = format!("{closure}\n{operator}\n{limitations}\n{rollback}");
    let lower = source.to_ascii_lowercase();

    for required in [
        "no channeld runtime truth",
        "no channeld sqlite",
        "no channeld llm",
        "no channeld delivery ticker",
        "no production email",
        "no production imap",
        "no production smtp",
        "no streaming egress",
        "no worker lease",
        "no pairing ux",
        "no submitingress facade",
        "no new channel family production-ready",
        "no cross-host tls productization",
        "single public callback url",
        "explicit shared-config validation",
        "no automatic live peer discovery",
    ] {
        assert!(lower.contains(required), "missing boundary {required}");
    }
    for redaction in [
        "raw callback payload",
        "raw email body",
        "raw response",
        "tenant access token",
        "app secret",
        "verification token",
        "encrypt key",
        "bearer token",
        "secret",
        "credential",
    ] {
        assert!(
            lower.contains(redaction),
            "missing redaction class {redaction}"
        );
    }
    for forbidden_claim in [
        "channeld owns runtime truth",
        "channeld writes sqlite",
        "channeld calls llm",
        "channeld ticks delivery",
        "production imap is available",
        "production smtp is available",
        "streaming egress is available",
        "worker lease is available",
        "pairing ux is available",
        "submitingress is available",
        "new channel family is production-ready",
        "cross-host tls is production-ready",
        "automatic live peer discovery is available",
    ] {
        assert!(
            !lower.contains(forbidden_claim),
            "forbidden claim {forbidden_claim}"
        );
    }
}
```

- [ ] **Step 3: Run RED**

```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Expected: the list includes both new `v0_11_1_*` tests. The filtered run fails because M5 release docs/evidence do not exist yet.

- [ ] **Step 4: Commit**

```powershell
git add bins/zen-agent-service/tests/release_closure_smoke.rs
git commit -m "test: add v0.11.1 release closure smoke"
```

---

