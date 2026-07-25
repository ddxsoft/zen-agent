### Task 1: Classify `prompt.turn_busy` as `category: turn`

**Files:**
- Modify: `bins/zen-agent-cli/src/lib.rs` (`format_operator_error`)
- Test: `bins/zen-agent-cli/tests/cli_smoke.rs` (near existing `format_operator_error` tests ~2757)

**Interfaces:**
- Consumes: `format_operator_error(message: &str) -> String`
- Produces: when message contains `prompt.turn_busy`, output starts with `category: turn` and includes hint text `zen interrupt-session`

- [ ] **Step 1: Write the failing test**

In `cli_smoke.rs`, add:

```rust
#[test]
fn format_operator_error_maps_turn_busy() {
    let rendered = zen_agent_cli::format_operator_error(
        "RPC failed (Internal error): prompt.turn_busy",
    );
    assert!(rendered.contains("category: turn"), "{rendered}");
    assert!(rendered.contains("prompt.turn_busy"), "{rendered}");
    assert!(rendered.contains("zen interrupt-session"), "{rendered}");
}
```

- [ ] **Step 2: Run test to verify it fails**

```powershell
Remove-Item Env:\CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$env:CARGO_TARGET_DIR = 'E:\taiyi-soft\zen-agent\target'
cargo test -p zen-agent-cli --test cli_smoke format_operator_error_maps_turn_busy -q
```

Expected: FAIL (category still `unknown` or `runtime`; no interrupt hint).

- [ ] **Step 3: Minimal implementation**

In `format_operator_error`, **before** the `approval` / generic branches, add:

```rust
} else if message.contains("prompt.turn_busy") {
    "turn"
```

Then append the hint into the returned string when category is `turn`, e.g.:

```rust
if category == "turn" {
    format!(
        "category: {category}\nerror: {message}\nhint: zen interrupt-session <session_id>\n"
    )
} else {
    format!("category: {category}\nerror: {message}\n")
}
```

Keep other categories unchanged. Order matters: check `prompt.turn_busy` before `message.contains("approval")` is irrelevant; check before `"task" || "session"` so busy is not swallowed as `runtime` only if those substrings appear—prefer an early dedicated `prompt.turn_busy` arm at the top of the if-chain.

- [ ] **Step 4: Run test to verify it passes**

Same cargo command as Step 2. Expected: PASS.

- [ ] **Step 5: Commit**

```powershell
git add bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "fix(cli): classify prompt.turn_busy as category turn"
```

---

