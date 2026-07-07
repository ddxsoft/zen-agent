### Task 7: Run Boundary Scans And Package Checks

**Files:**
- Modify: `docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md`
- Modify: `docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md`
- Modify only docs/tests if wording creates false release claims.

**Interfaces:**
- Produces: redaction, non-goal, dependency, and formatting evidence.

- [ ] **Step 1: Run package checks**

```powershell
cargo check -p zen-agent-core --all-targets
cargo check -p zen-agent-ports --all-targets
cargo check -p zen-agent-channel-composition --all-targets
cargo check -p zen-agent-app --all-targets
cargo check -p zen-agent-proto --all-targets
cargo check -p zen-agent-channeld --all-targets
cargo check -p zen-agent-service --all-targets
cargo check -p zen-agent-cli --all-targets
cargo check -p zen-agent-tui --all-targets
cargo fmt --all -- --check
```

Expected: pass. If rustfmt fails, run `cargo fmt --all`, rerun the check, and record the formatting-only change.

- [ ] **Step 2: Run boundary scans**

```powershell
rg -n "tenant_access_token=|app_secret=|verification_token=|encrypt_key=|Bearer [A-Za-z0-9._-]+|raw_payload|raw_response" docs crates bins
rg -n "streaming egress production-ready|multi-instance ticker safe|pairing UX supported|SubmitIngress replaces existing RPC|new channel family production-ready|production IMAP|production SMTP|cross-host TLS production-ready|automatic live peer discovery" docs\architecture\v0.11 docs\operations
rg -n "EmailChannelAdapter::new|FeishuChannelAdapter::new|FeishuOutboundTransport::new|ScriptedFeishuHttpClient::new" bins\zen-agent-channeld\src
cargo tree -p zen-agent-channeld | Select-String "sqlx|zen-agent-app|zen-agent-service|zen-agent-llm-bridge"
```

Expected:

- Secret/raw scan matches only forbidden-pattern docs, redaction tests, schema/runtime field names that are not public leakage, or test fixtures.
- False-claim scan has no unacceptable v0.11.1 release claim.
- Channeld source has no direct adapter/transport construction.
- Channeld dependency tree scan has no forbidden runtime truth dependencies.

- [ ] **Step 3: Run release smoke again**

```powershell
cargo test -p zen-agent-service --test release_closure_smoke -- --list
cargo test -p zen-agent-service --test release_closure_smoke v0_11_1 -q
```

Expected: pass.

- [ ] **Step 4: Record evidence**

Update evidence and validation notes with scan summaries. Do not paste huge `rg` output; summarize allowed match classes and explicitly state whether any accepted blocker remains.

- [ ] **Step 5: Commit**

```powershell
git add docs/plans/v0.11.1/2026-07-07-zen-agent-v0.11.1-m5-implementation-evidence.md docs/operations/2026-07-07-zen-agent-v0.11.1-release-validation-notes.md
git commit -m "docs: record v0.11.1 boundary scans"
```

---

