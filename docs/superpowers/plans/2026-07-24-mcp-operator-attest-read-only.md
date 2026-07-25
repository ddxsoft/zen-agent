# MCP Operator Attest Read-Only Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Add opt-in `operator_attest_read_only` so allowlisted MCP tools missing remote `readOnlyHint` can project as model-visible Read tools without weakening the default dual-gate.

**Architecture:** Parse a new TOML bool into `McpServerConfig` / `McpOperatorConfigInput`, include it in `digest_mcp_config`, and at `project_snapshot_tools_for_config` set descriptor `read_only = snapshot.read_only || (attest && config.read_only)` before `normalize_mcp_catalog`. Surface the flag and a coarse `read_only_source` on inspect. Default absent/false preserves today’s behavior.

**Tech Stack:** Rust workspace (`zen-agent-adapters`, `zen-agent-app`, `zen-agent-service`); existing MCP config/catalog/projection smokes; operator docs under `docs/operations/`.

## Global Constraints

- Spec: `docs/superpowers/specs/2026-07-24-mcp-operator-attest-read-only-design.md` (must be Approved before merge claims)
- Default `operator_attest_read_only = false` when absent
- Attest requires `read_only = true` and non-empty `allowed_tool_names`
- Do not rewrite persisted snapshot tool `read_only` rows; attest is projection-time only
- Do not authorize via `allowed_tool_name_prefixes`
- Attest does not claim remote side-effect freedom
- Cargo target dir on every cargo command:

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
```

---

## File map

| File | Responsibility |
| --- | --- |
| `crates/zen-agent-adapters/src/mcp_config.rs` | Parse/validate `operator_attest_read_only` |
| `crates/zen-agent-adapters/tests/mcp_config_smoke.rs` | Config accept/reject matrix |
| `crates/zen-agent-app/src/mcp/operator.rs` | Field on `McpOperatorConfigInput`; digest membership |
| `crates/zen-agent-app/src/mcp/catalog_projection.rs` | `effective_read_only` at projection |
| `crates/zen-agent-app/src/mcp/catalog_projection.rs` (tests) / existing projection smoke | Attest vs no-attest visibility |
| `bins/zen-agent-service/src/grpc.rs` | Map loader field → operator input |
| `crates/zen-agent-app/src/mcp/diagnostics.rs` + CLI format helpers | Inspect fields |
| `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs` and/or `mcp_operator_workflow_smoke.rs` | End-to-end visible tool after check |
| `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md` | Operator docs |
| `.zen-agent/mcp/tavily.toml` (local profile, not necessarily committed) | Pilot enablement |

---

### Task 1: Config field parse + validation

**Files:**
- Modify: `crates/zen-agent-adapters/src/mcp_config.rs`
- Modify: `crates/zen-agent-adapters/tests/mcp_config_smoke.rs`

**Interfaces:**
- Consumes: existing `RawMcpServerConfig` / `McpServerConfig`
- Produces: `McpServerConfig.operator_attest_read_only: bool`

- [ ] **Step 1: Write the failing tests**

Add to `mcp_config_smoke.rs`:

```rust
#[test]
fn mcp_config_accepts_operator_attest_read_only_with_allowlist() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("tavily.toml"),
        r#"
server_id = "tavily"
enabled = true
transport = "stdio"
command = "npx.cmd"
args = ["-y", "tavily-mcp@latest"]
read_only = true
operator_attest_read_only = true
allowed_tool_names = ["tavily_search"]
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(report.errors.is_empty());
    assert_eq!(report.configs[0].operator_attest_read_only, true);
    Ok(())
}

#[test]
fn mcp_config_rejects_operator_attest_without_allowlist() -> Result<()> {
    let dir = tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    fs::create_dir_all(&mcp_dir)?;
    fs::write(
        mcp_dir.join("bad.toml"),
        r#"
server_id = "bad"
enabled = true
transport = "stdio"
command = "npx.cmd"
read_only = true
operator_attest_read_only = true
allowed_tool_names = []
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    assert!(report.configs.is_empty());
    assert!(report.errors.iter().any(|e| {
        e.reason_code.contains("attest") || e.message.contains("attest")
    }));
    Ok(())
}
```

- [ ] **Step 2: Run tests to verify they fail**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke mcp_config_accepts_operator_attest -q -- --exact
cargo test -p zen-agent-adapters --test mcp_config_smoke mcp_config_rejects_operator_attest_without_allowlist -q -- --exact
```

Expected: FAIL (unknown field and/or missing struct field).

- [ ] **Step 3: Minimal implementation**

In `mcp_config.rs`:

1. Add `operator_attest_read_only: Option<bool>` to `RawMcpServerConfig`.
2. Add `pub operator_attest_read_only: bool` to `McpServerConfig`.
3. After existing `read_only` validation, set:

```rust
let operator_attest_read_only = raw.operator_attest_read_only.unwrap_or(false);
if operator_attest_read_only {
    let names = raw.allowed_tool_names.clone().unwrap_or_default();
    if names.iter().all(|n| n.trim().is_empty()) || names.is_empty() {
        return Err(anyhow!(
            "mcp operator_attest_read_only requires non-empty allowed_tool_names"
        ));
    }
}
```

4. Map reason code in the existing error mapper to `mcp.config.attest_requires_allowlist` when message contains that text (follow local pattern for `mcp.config.*`).

5. Default `operator_attest_read_only: false` when absent.

- [ ] **Step 4: Run tests to verify they pass**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke mcp_config_accepts_operator_attest mcp_config_rejects_operator_attest -q
```

Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-adapters/src/mcp_config.rs crates/zen-agent-adapters/tests/mcp_config_smoke.rs
git commit -m "feat(mcp): parse operator_attest_read_only config flag"
```

---

### Task 2: Operator input + digest + service mapping

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/operator.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs` (mapping near `read_only: mcp.read_only`)
- Modify: any test helpers that construct `McpOperatorConfigInput` (compile fix)

**Interfaces:**
- Consumes: `McpServerConfig.operator_attest_read_only`
- Produces: `McpOperatorConfigInput.operator_attest_read_only` included in `digest_mcp_config`

- [ ] **Step 1: Write a failing digest test** (prefer unit test beside existing operator tests, or extend `catalog_projection` module tests)

```rust
#[test]
fn digest_mcp_config_changes_when_operator_attest_toggles() {
    let mut config = sample_operator_config(); // local helper with attest false
    let d1 = digest_mcp_config(&config);
    config.operator_attest_read_only = true;
    let d2 = digest_mcp_config(&config);
    assert_ne!(d1, d2);
}
```

If no existing unit harness, add `#[cfg(test)]` module in `operator.rs`.

- [ ] **Step 2: Run test — expect FAIL** (missing field / digest unchanged).

- [ ] **Step 3: Implement**

1. Add `pub operator_attest_read_only: bool` to `McpOperatorConfigInput`.
2. Add `"operator_attest_read_only": config.operator_attest_read_only` inside `digest_mcp_config` JSON.
3. In `grpc.rs` mapping: `operator_attest_read_only: mcp.operator_attest_read_only`.
4. Fix all `McpOperatorConfigInput { ... }` struct literals in app tests / test_support to include `operator_attest_read_only: false` (or true where needed).

- [ ] **Step 4: Run focused compile/tests**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app digest_mcp_config_changes_when_operator_attest -q
cargo check -p zen-agent-service -q
```

Expected: PASS / clean check.

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-app/src/mcp/operator.rs bins/zen-agent-service/src/grpc.rs crates/zen-agent-app/
git commit -m "feat(mcp): thread operator_attest_read_only into digest and service"
```

---

### Task 3: Projection-time effective_read_only (core behavior)

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/catalog_projection.rs`
- Modify: tests in the same file module and/or `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`

**Interfaces:**
- Consumes: `config.operator_attest_read_only`, `config.read_only`, snapshot tool `read_only`
- Produces: `McpToolDescriptor.read_only = tool.read_only || (config.operator_attest_read_only && config.read_only)` for allowlisted tools

- [ ] **Step 1: Write the failing projection test**

In `catalog_projection.rs` `#[cfg(test)]` (extend existing helpers):

```rust
#[test]
fn attest_projects_allowlisted_tool_missing_remote_hint_as_read_only() {
    let mut config = base_config();
    config.read_only = true;
    config.operator_attest_read_only = true;
    config.allowed_tool_names = vec!["tavily_search".into()];
    let snapshot = vec![sanitized_tool("tavily_search", /* read_only */ false)];
    let tools = project_snapshot_tools_for_config(&config, &snapshot, Some("trusted")).unwrap();
    let tool = tools.iter().find(|t| t.name == "mcp.tavily.tavily_search").expect("projected");
    assert_eq!(tool.permission_level, ToolPermissionLevel::Read);
    assert_eq!(tool.scope, ToolScope::ModelVisible);
    assert_eq!(tool.availability, ToolAvailability::Available);
}

#[test]
fn without_attest_missing_remote_hint_stays_internal_disabled() {
    let mut config = base_config();
    config.read_only = true;
    config.operator_attest_read_only = false;
    config.transport = "stdio".into();
    config.allowed_tool_names = vec!["tavily_search".into()];
    let snapshot = vec![sanitized_tool("tavily_search", false)];
    let tools = project_snapshot_tools_for_config(&config, &snapshot, Some("trusted")).unwrap();
    let tool = tools.iter().find(|t| t.name == "mcp.tavily.tavily_search").expect("registered");
    assert_eq!(tool.scope, ToolScope::InternalOnly);
    assert_eq!(tool.availability, ToolAvailability::Disabled);
}
```

Adjust `base_config` / `sanitized_tool` to match existing test helpers in that file (`server_id = "tavily"`).

- [ ] **Step 2: Run — expect FAIL** on attest case (still Dangerous/InternalOnly).

- [ ] **Step 3: Minimal implementation**

Replace the map in `project_snapshot_tools_for_config`:

```rust
.map(|tool| {
    let effective_read_only =
        tool.read_only || (config.operator_attest_read_only && config.read_only);
    McpToolDescriptor {
        name: tool.name.clone(),
        description: tool.description.clone(),
        input_schema_json: tool.input_schema_json.clone(),
        read_only: effective_read_only,
    }
})
```

Keep the existing allowlist filter. Prefer also tightening filter to require `effective_read_only` for non-stdio if desired; for stdio, existing `allow_mutation_projection` may still admit non-read tools into normalize — attest path sets `read_only true` so normalize yields ModelVisible.

- [ ] **Step 4: Run tests**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-app --lib catalog_projection -q
# or the specific test binary path used for these unit tests
```

Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add crates/zen-agent-app/src/mcp/catalog_projection.rs
git commit -m "feat(mcp): attest allowlisted tools as read-only at projection"
```

---

### Task 4: Inspect / diagnostics surfacing

**Files:**
- Modify: domain or app snapshot structs used by inspect (likely `McpServerOperatorSnapshot` or diagnostics builder)
- Modify: `crates/zen-agent-app/src/mcp/diagnostics.rs` and/or `bins/zen-agent-cli/src/lib.rs` `format_mcp_server_inspect`
- Test: focused smoke or unit assert on formatted inspect / diagnostics snapshot

**Interfaces:**
- Produces: inspect lines `operator_attest_read_only: …` and `read_only_source: remote_hint|operator_attested|mixed|none`

- [ ] **Step 1: Failing test** on diagnostics/inspect helper asserting attest true yields `operator_attest_read_only: true` in formatted output (or structured field).

- [ ] **Step 2: Run — FAIL**.

- [ ] **Step 3: Implement**

1. Plumb `operator_attest_read_only` onto operator snapshot or diagnostics server row from config.
2. Compute `read_only_source` over allowlisted snapshot tools:
   - all remote `read_only` → `remote_hint`
   - none remote but attest → `operator_attested`
   - mix → `mixed`
   - no tools → `none`
3. Print in CLI inspect formatter.

- [ ] **Step 4: PASS tests + `cargo check -p zen-agent-cli`**.

- [ ] **Step 5: Commit**

```powershell
git commit -m "feat(mcp): surface operator attest on mcp inspect"
```

---

### Task 5: Registry / operator workflow smoke + docs + pilot config

**Files:**
- Modify: `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs` or `mcp_operator_workflow_smoke.rs`
- Modify: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`
- Optionally local: `.zen-agent/mcp/tavily.toml` (`operator_attest_read_only = true`) — commit only if repo tracks that profile file

- [ ] **Step 1: Failing integration-style smoke**

Extend builder-based smoke: config with attest + fake/stdio catalog tool `read_only: false` → after trust+check path, `list_visible_tools_for_model` contains `mcp.<id>.<tool>` with Read permission. Mirror patterns in `mcp_snapshot_projects_exact_allowlisted_current_tools`.

- [ ] **Step 2: Run — FAIL until Task 3 wired through full operator path**.

- [ ] **Step 3: Fix any remaining wiring** (builder fixtures must set `operator_attest_read_only`).

- [ ] **Step 4: Docs** — in operator guide “Configure and trust” section add:

```markdown
Optional: set `operator_attest_read_only = true` when the remote server omits
`annotations.readOnlyHint` but you explicitly attest allowlisted tools as
read-only for model projection. This is a local admission control, not proof
of remote side-effect freedom. Changing the flag invalidates the current
catalog snapshot; run `zen mcp check <server-id>` again.
```

- [ ] **Step 5: Verification commands**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue; $env:CARGO_TARGET_DIR='E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-adapters --test mcp_config_smoke -q
cargo test -p zen-agent-app --test tool_registry_runtime_smoke mcp_snapshot -q
cargo test -p zen-agent-app --test mcp_operator_workflow_smoke -q
```

Manual (after rebuild/restart service):

```powershell
# ensure tavily.toml has operator_attest_read_only = true
zen mcp check tavily
zen mcp inspect tavily
zen chat -m "用网页搜索查一下 Rust 1.88 有哪些重要变更"
# expect mcp.tavily.* visible; deny any leftover curl approval if present
```

- [ ] **Step 6: Commit**

```powershell
git commit -m "feat(mcp): attest read-only workflow smoke and operator docs"
```

---

## Spec coverage self-check

| Spec requirement | Task |
| --- | --- |
| Config field + validation | Task 1 |
| Digest invalidation | Task 2 |
| Projection `effective_read_only` | Task 3 |
| Inspect / `read_only_source` | Task 4 |
| Default false / compatibility | Tasks 1–3 |
| Docs + Tavily acceptance | Task 5 |
| No snapshot row rewrite | Task 3 (projection-only) |

## Placeholder scan

None intentional; implementers must fill `base_config` / `sanitized_tool` names from existing helpers in `catalog_projection.rs` tests when editing.
