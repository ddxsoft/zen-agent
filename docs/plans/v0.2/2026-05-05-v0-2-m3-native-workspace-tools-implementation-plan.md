# V0.2-M3 Native Workspace Tools Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Replace the echo-only native tool baseline with the minimum high-frequency workspace tools: `native.fs.read`, `native.fs.write`, and `native.shell.run`.

**Architecture:** Keep `zen-agent-service` as the only runtime owner and reuse the M1/M2 tool loop, policy, budget, sandbox, approval, tool-call store, and runtime event contracts. Implement the new tools inside `zen-agent-adapters` as Rust-native workspace tools; `native.fs.*` must be cross-platform filesystem APIs, while `native.shell.run` freezes an explicit platform shell backend with a hard execution timeout. Freeze `workspace_root` as explicit runtime configuration resolved before session-runtime construction; do not rely on shell-dependent current-directory guesses when the service profile or environment can state the root directly. Do not add CLI/TUI chat commands in M3; those remain M4.

**Tech Stack:** Rust workspace, `tokio`, `serde_json`, `std::fs` / `tokio::fs`, `tokio::process::Command`, `tokio::time::timeout`, existing `ToolRegistryPort`, `ToolExecutorPort`, `PolicyEvaluatorPort`, `SandboxProfileCatalogPort`, SQLite-backed runtime stores.

## Current Code Baseline

As of the completed M2 code:

- `crates/zen-agent-adapters/src/tools/registry.rs` registers only `native.echo` and `legacy.echo`.
- `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` executes only `native.echo`.
- `crates/zen-agent-ports/src/tool_executor.rs` carries workspace/session/task/sandbox context, but not an explicit workspace root path.
- `crates/zen-agent-app/src/session_runtime.rs` already evaluates policy, checks budget, selects sandbox profile, persists tool calls, emits runtime events, and resumes approved tool execution.
- `crates/zen-agent-adapters/src/policy/static_personal_policy.rs` allows `native.echo`, requires approval for `legacy.echo`, and denies unknown tools.
- `crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs` exposes only `NO_EXTERNAL_ACCESS`.
- M2 explicitly excluded `native.shell.run`, `native.fs.read`, and `native.fs.write`.

## V0.2-M3 Scope

In scope:

- Register `native.fs.read`, `native.fs.write`, and `native.shell.run`.
- Add workspace root to tool execution context and ensure every local filesystem/shell tool runs relative to that root.
- Enforce workspace boundary before file or shell execution.
- Enforce sandbox capabilities inside the native executor, not only in policy.
- Keep `native.fs.read` approval-free.
- Keep `native.fs.write` and `native.shell.run` approval-gated.
- Persist outputs and failures through the existing tool call store and runtime events.
- Add size limits for file content, stdout/stderr, and structured tool outputs.
- Update the Hermes compatibility matrix and v0.2 plan links.

Out of scope:

- CLI `start-session`, `prompt`, `approve`, `deny` user workflow. That is M4.
- TUI chat workflow. That is M4.
- Full Hermes parity for terminal/file tools.
- Network-enabled shell profiles.
- Long-running process supervision, streaming shell output, PTY support, or interactive shell sessions.

## Tool Contracts

### `native.fs.read`

Input:

```json
{ "path": "relative/path.txt" }
```

Output:

```json
{
  "path": "relative/path.txt",
  "content": "file contents",
  "bytes": 12,
  "truncated": false
}
```

Rules:

- Use workspace-relative paths first.
- Reject paths that escape the workspace after normalization/canonicalization.
- Reject directories.
- Enforce a file content cap, initially `65536` bytes.
- Sandbox profile must allow `FilesystemRead`.

### `native.fs.write`

Input:

```json
{
  "path": "relative/path.txt",
  "content": "new contents",
  "create_dirs": false
}
```

Output:

```json
{
  "path": "relative/path.txt",
  "bytes_written": 12
}
```

Rules:

- Use workspace-relative paths first.
- Reject paths that escape the workspace after normalization/canonicalization.
- Reject writes larger than `65536` bytes in M3.
- Create parent directories only when `create_dirs` is `true`.
- Sandbox profile must allow `FilesystemWrite`.
- Policy must require approval before execution.

### `native.shell.run`

Input:

```json
{ "command": "rustc --version" }
```

Output:

```json
{
  "exit_code": 0,
  "stdout": "...",
  "stderr": "",
  "stdout_truncated": false,
  "stderr_truncated": false
}
```

Rules:

- Run with current directory set to the workspace root.
- On Windows, use PowerShell: `powershell -NoProfile -NonInteractive -Command <command>`.
- On Linux/macOS, use `/bin/sh -c <command>`.
- Do not allow network capability in the M3 shell sandbox profile.
- Impose a hard wall-clock timeout, initially `5` seconds.
- On timeout, terminate the child process and return a bounded tool error containing `timed out`.
- Cap stdout and stderr separately, initially `65536` bytes each.
- Policy must require approval before execution.

## Task 1: Freeze Tool Execution Workspace Context And Explicit Root Resolution

**Files:**

- Modify: `crates/zen-agent-ports/src/tool_executor.rs`
- Create: `crates/zen-agent-ports/tests/tool_executor_ports_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Modify: `bins/zen-agent-service/src/config.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `bins/zen-agent-service/tests/service_config_smoke.rs`
- Test: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Test: `crates/zen-agent-ports/tests/tool_executor_ports_smoke.rs`

**Step 1: Write the failing port/context test**

Create `crates/zen-agent-ports/tests/tool_executor_ports_smoke.rs` and add a test that asserts `ToolExecutionContext::test_default()` includes a workspace root:

```rust
#[test]
fn tool_execution_context_carries_workspace_root() {
    let context = zen_agent_ports::ToolExecutionContext::test_default();

    assert_eq!(context.workspace_id, "default");
    assert!(context.workspace_root.ends_with("workspace-root"));
}
```

Expected shape:

```rust
pub struct ToolExecutionContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
    pub workspace_root: std::path::PathBuf,
    pub sandbox_profile: SandboxProfile,
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-ports --test tool_executor_ports_smoke tool_execution_context_carries_workspace_root -- --exact`

Expected: FAIL because `workspace_root` does not exist yet.

**Step 3: Write the failing config/root resolution tests**

In `crates/zen-agent-core/tests/local_profile_smoke.rs`, extend the service profile round-trip test to include an explicit `workspace_root`.

In `bins/zen-agent-service/tests/service_config_smoke.rs`, add assertions that:

- `workspace_root` can be read from `service.json`.
- `ZEN_AGENT_WORKSPACE_ROOT` overrides the profile value.
- when neither is set, `resolve_service_config(...)` falls back to `layout.profile_dir.parent()` rather than a shell-dependent guess.

**Step 4: Run config tests to verify they fail**

Run: `cargo test -p zen-agent-core --test local_profile_smoke`

Expected: FAIL because `ServiceProfileConfig` does not carry `workspace_root` yet.

Run: `cargo test -p zen-agent-service --test service_config_smoke`

Expected: FAIL because `ResolvedServiceConfig` does not resolve `workspace_root` yet.

**Step 5: Add workspace root to runtime construction**

Implementation guidance:

- Add `workspace_root: PathBuf` to `ToolExecutionContext`.
- Add `workspace_root: PathBuf` to `SessionRuntimeAppService`.
- Extend `SessionRuntimeAppService::new(...)` to accept `workspace_root`.
- In `execute_allowed_tool_request()`, pass `workspace_root: self.workspace_root.clone()` into `ToolExecutionContext`.
- Add `workspace_root: Option<String>` to `zen_agent_core::ServiceProfileConfig` and round-trip it in `local_profile_smoke`.
- In service config, add `ResolvedServiceConfig.workspace_root`.
- Resolve `workspace_root` explicitly with this precedence:
  - `ZEN_AGENT_WORKSPACE_ROOT`;
  - `service.json.workspace_root`;
  - `LocalProfileLayout::from_profile_dir(&profile_dir).profile_dir.parent()`;
  - `std::env::current_dir()` only when no parent exists.
- In test builders in `crates/zen-agent-app/src/lib.rs`, use a unique temp workspace root under `std::env::temp_dir()` and call `std::fs::create_dir_all(&workspace_root)?` before constructing the app service.
- Add `build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(...)`.
- Make the existing default builders call that helper with an existing unique temp workspace root so shell tests never fail because the working directory is missing.
- Pass `config.workspace_root` from `ControlPlaneGrpc::new()` into the app service builder.

**Step 6: Run focused tests**

Run: `cargo test -p zen-agent-ports --test tool_executor_ports_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-core --test local_profile_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-service --test service_config_smoke`

Expected: PASS with config precedence unchanged and `workspace_root` resolved.

**Step 7: Commit**

```bash
git add crates/zen-agent-ports/src/tool_executor.rs crates/zen-agent-ports/tests/tool_executor_ports_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/tests/local_profile_smoke.rs bins/zen-agent-service/src/config.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/service_config_smoke.rs
git commit -m "feat: carry workspace root into tool execution context"
```

## Task 2: Register M3 Native Workspace Tool Specs

**Files:**

- Modify: `crates/zen-agent-adapters/src/tools/registry.rs`
- Modify: `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs`

**Step 1: Write the failing registry test**

Update `static_registry_lists_canonical_p4_m3_tools()` to expect five registered tools:

```rust
let names = tools.iter().map(|tool| tool.name.as_str()).collect::<Vec<_>>();
assert_eq!(
    names,
    vec![
        "native.echo",
        "native.fs.read",
        "native.fs.write",
        "native.shell.run",
        "legacy.echo",
    ]
);

let fs_read = registry.get_tool("native.fs.read").await?.expect("fs read");
assert!(fs_read.input_schema.requires_field("path"));

let fs_write = registry.get_tool("native.fs.write").await?.expect("fs write");
assert!(fs_write.input_schema.requires_field("path"));
assert!(fs_write.input_schema.requires_field("content"));

let shell = registry.get_tool("native.shell.run").await?.expect("shell run");
assert!(shell.input_schema.requires_field("command"));
```

In `openai_compatible_chat_model_smoke.rs`, add a registry-backed request-shaping assertion:

- call `StaticToolRegistry::for_p4_m3().list_tools(ToolSpecQuery::all())`;
- pass that tool list into `OpenAiCompatibleChatModel::complete(...)`;
- assert the outbound request body contains `native.fs.read`, `native.fs.write`, and `native.shell.run`.

**Step 2: Run tests to verify they fail**

Run: `cargo test -p zen-agent-adapters --test tool_registry_smoke`

Expected: FAIL because only `native.echo` and `legacy.echo` are registered.

Run: `cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke`

Expected: FAIL because the registry-backed assertion cannot see the new tools yet.

**Step 3: Register the tools**

Add these `ToolSpec::native(...)` entries before `legacy.echo`:

```rust
ToolSpec::native(
    "native.fs.read",
    "Read a UTF-8 workspace file through the native Rust filesystem path.",
    ToolInputSchema::object(vec![("path".to_owned(), "string".to_owned())]),
),
ToolSpec::native(
    "native.fs.write",
    "Write UTF-8 content to a workspace file through the native Rust filesystem path.",
    ToolInputSchema::object(vec![
        ("path".to_owned(), "string".to_owned()),
        ("content".to_owned(), "string".to_owned()),
    ]),
),
ToolSpec::native(
    "native.shell.run",
    "Run a bounded non-interactive shell command from the workspace root.",
    ToolInputSchema::object(vec![("command".to_owned(), "string".to_owned())]),
),
```

Keep `legacy.echo` registered but non-high-frequency.

**Step 4: Run adapter tests**

Run: `cargo test -p zen-agent-adapters --test tool_registry_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke`

Expected: PASS, confirming the expanded registry is threaded into OpenAI-compatible request shaping.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/tools/registry.rs crates/zen-agent-adapters/tests/tool_registry_smoke.rs crates/zen-agent-adapters/tests/openai_compatible_chat_model_smoke.rs
git commit -m "feat: register v0.2 m3 native workspace tools"
```

## Task 3: Implement Cross-Platform Workspace Filesystem Tools

**Files:**

- Modify: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`

**Step 1: Write failing filesystem executor tests**

Add tests for:

- `native.fs.read` reads a workspace-relative file.
- `native.fs.write` writes a workspace-relative file.
- `../outside.txt` is rejected.
- absolute paths outside the workspace are rejected.
- reading a file over the cap returns a structured truncated result or clear bounded error. Prefer truncation for read, rejection for write.

Example test skeleton:

```rust
#[tokio::test]
async fn native_fs_read_reads_workspace_relative_file() -> Result<()> {
    let workspace = unique_workspace("fs-read")?;
    std::fs::write(workspace.join("note.txt"), "hello")?;

    let result = NativeToolExecutor::for_p4_m3()
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.fs.read".to_owned(),
            input_json: serde_json::json!({ "path": "note.txt" }).to_string(),
            context: test_context_with_root(&workspace, SandboxProfile::filesystem_read()),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["path"], "note.txt");
    assert_eq!(output["content"], "hello");
    assert_eq!(output["truncated"], false);
    Ok(())
}
```

Add a local test helper rather than a new dependency:

```rust
fn unique_workspace(label: &str) -> Result<std::path::PathBuf> {
    let root = std::env::temp_dir().join(format!("zen-agent-{label}-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&root)?;
    Ok(root)
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: FAIL because the executor rejects `native.fs.read` and `native.fs.write`.

**Step 3: Add sandbox capability constructors**

In `crates/zen-agent-domain/src/sandbox.rs`, add constructors used by tests and policy:

```rust
pub fn filesystem_read() -> Self {
    Self {
        name: "WORKSPACE_READ".to_owned(),
        capabilities: vec![SandboxCapability::FilesystemRead],
    }
}

pub fn filesystem_write() -> Self {
    Self {
        name: "WORKSPACE_WRITE".to_owned(),
        capabilities: vec![
            SandboxCapability::FilesystemRead,
            SandboxCapability::FilesystemWrite,
        ],
    }
}
```

**Step 4: Implement path resolution and fs tools**

Implementation guidance:

- Add internal constants:
  - `MAX_FILE_READ_BYTES: usize = 65_536`
  - `MAX_FILE_WRITE_BYTES: usize = 65_536`
- Parse input with typed structs:
  - `FsReadInput { path: String }`
  - `FsWriteInput { path: String, content: String, #[serde(default)] create_dirs: bool }`
- Add helper:

```rust
fn resolve_workspace_path(root: &Path, input_path: &str) -> Result<PathBuf>
```

Rules:

- Reject empty path.
- Join relative path to `root`.
- For reads, canonicalize the final path and ensure it starts with canonicalized root.
- For writes, canonicalize the nearest existing parent and ensure that parent starts with canonicalized root.
- Reject directories.
- Return errors that contain `workspace boundary` for path escapes.

**Step 5: Run filesystem tests**

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: PASS with `native.echo` unchanged and fs tests passing.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/sandbox.rs crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs
git commit -m "feat: add native workspace filesystem tools"
```

## Task 4: Implement Bounded Platform Shell Tool

**Files:**

- Modify: `crates/zen-agent-domain/src/sandbox.rs`
- Modify: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`

**Step 1: Write failing shell executor tests**

Add tests for:

- `native.shell.run` executes from the workspace root.
- stdout/stderr are captured.
- non-zero exit code still returns structured output instead of failing the whole task.
- a long-running command exceeds the timeout and returns a bounded timeout error.
- missing `Shell` capability is rejected.

Use platform-specific command text:

```rust
let command = if cfg!(windows) {
    "Get-Location | Select-Object -ExpandProperty Path"
} else {
    "pwd"
};
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: FAIL because `native.shell.run` is unsupported.

**Step 3: Add shell sandbox constructor**

In `SandboxProfile`:

```rust
pub fn workspace_shell() -> Self {
    Self {
        name: "WORKSPACE_SHELL".to_owned(),
        capabilities: vec![
            SandboxCapability::FilesystemRead,
            SandboxCapability::FilesystemWrite,
            SandboxCapability::Shell,
        ],
    }
}
```

**Step 4: Implement shell execution**

Implementation guidance:

- Parse input with `ShellRunInput { command: String }`.
- Reject empty command.
- Reject missing `SandboxCapability::Shell`.
- Add internal constants:
  - `MAX_SHELL_OUTPUT_BYTES: usize = 65_536`
  - `MAX_SHELL_EXECUTION_SECS: u64 = 5`
- Use:

```rust
let mut command = if cfg!(windows) {
    let mut command = tokio::process::Command::new("powershell");
    command.args(["-NoProfile", "-NonInteractive", "-Command", &input.command]);
    command
} else {
    let mut command = tokio::process::Command::new("/bin/sh");
    command.args(["-c", &input.command]);
    command
};
command.current_dir(&request.context.workspace_root);
command.kill_on_drop(true);
let output = tokio::time::timeout(
    std::time::Duration::from_secs(MAX_SHELL_EXECUTION_SECS),
    command.output(),
)
.await
.map_err(|_| anyhow::anyhow!("native.shell.run timed out"))??;
```

- Convert stdout/stderr with `String::from_utf8_lossy`.
- Truncate each stream to `MAX_SHELL_OUTPUT_BYTES`.
- Return `exit_code`, `stdout`, `stderr`, `stdout_truncated`, and `stderr_truncated`.
- Do not treat non-zero exit code as a Rust error; the model needs the structured output.

**Step 5: Run shell tests**

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/sandbox.rs crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs
git commit -m "feat: add bounded native shell tool"
```

## Task 5: Wire Policy And Sandbox Profiles For M3 Tools

**Files:**

- Modify: `crates/zen-agent-adapters/src/policy/static_personal_policy.rs`
- Modify: `crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs`
- Modify: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs`
- Test: `crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs`

**Step 1: Write failing policy and sandbox tests**

Expected policy:

```rust
assert_eq!(policy("native.fs.read").outcome, PolicyDecisionOutcome::Allow);
assert_eq!(policy("native.fs.read").sandbox_profile_name, "WORKSPACE_READ");

assert_eq!(policy("native.fs.write").outcome, PolicyDecisionOutcome::RequireApproval);
assert_eq!(policy("native.fs.write").sandbox_profile_name, "WORKSPACE_WRITE");

assert_eq!(policy("native.shell.run").outcome, PolicyDecisionOutcome::RequireApproval);
assert_eq!(policy("native.shell.run").sandbox_profile_name, "WORKSPACE_SHELL");
```

Expected sandbox catalog:

```rust
let read = catalog.get_sandbox_profile("WORKSPACE_READ").await?;
assert!(read.allows(SandboxCapability::FilesystemRead));
assert!(!read.allows(SandboxCapability::FilesystemWrite));
assert!(!read.allows(SandboxCapability::Shell));
assert!(!read.allows(SandboxCapability::Network));
```

**Step 2: Run tests to verify they fail**

Run: `cargo test -p zen-agent-adapters --test static_personal_policy_smoke`

Expected: FAIL because new tools are denied.

Run: `cargo test -p zen-agent-adapters --test sandbox_profile_smoke`

Expected: FAIL because only `NO_EXTERNAL_ACCESS` exists.

**Step 3: Implement policy decisions**

Guidance:

- Keep `native.echo` approval-free with `NO_EXTERNAL_ACCESS`.
- Add `PolicyDecision::allow_with_sandbox(...)` and `PolicyDecision::require_approval_with_sandbox(...)`, or set `sandbox_profile_name` after constructing the existing decision.
- `native.fs.read`: allow, sandbox `WORKSPACE_READ`.
- `native.fs.write`: require approval, sandbox `WORKSPACE_WRITE`.
- `native.shell.run`: require approval, sandbox `WORKSPACE_SHELL`.
- Keep `legacy.echo` require approval, sandbox `NO_EXTERNAL_ACCESS`.

**Step 4: Implement sandbox catalog profiles**

Expose:

- `NO_EXTERNAL_ACCESS`
- `WORKSPACE_READ`
- `WORKSPACE_WRITE`
- `WORKSPACE_SHELL`

All profiles must keep `Network` disabled in M3.

**Step 5: Run focused tests**

Run: `cargo test -p zen-agent-adapters --test static_personal_policy_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test sandbox_profile_smoke`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/policy/static_personal_policy.rs crates/zen-agent-adapters/src/policy/sandbox_profile_catalog.rs crates/zen-agent-adapters/tests/static_personal_policy_smoke.rs crates/zen-agent-adapters/tests/sandbox_profile_smoke.rs
git commit -m "feat: gate workspace tools with policy and sandbox profiles"
```

## Task 6: Add Runtime Smoke For Fs Read, Fs Write Approval, Shell Approval, And Boundary Failure

**Files:**

- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`

**Step 1: Add test builder with workspace root**

In `crates/zen-agent-app/src/lib.rs`, add a test helper:

```rust
pub async fn build_sqlite_backed_app_service_with_workspace_root(
    workspace_root: std::path::PathBuf,
) -> anyhow::Result<SqliteSessionRuntimeAppService> {
    std::fs::create_dir_all(&workspace_root)?;
    let mut path = std::env::temp_dir();
    path.push(format!("zen-agent-app-{}.sqlite3", uuid::Uuid::new_v4()));
    let database_url = format!("sqlite://{}", path.to_string_lossy().replace('\\', "/"));
    build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(
        &database_url,
        workspace_root,
        StubChatModel,
    )
    .await
}
```

The exact helper name can be shorter, but tests must not rely on the process current directory.

**Step 2: Write failing runtime tests**

Add tests that verify:

- `tool:native.fs.read {"path":"note.txt"}` completes without approval and stores file content in `output_json`.
- `tool:native.fs.write {"path":"note.txt","content":"updated"}` enters `WAITING_APPROVAL`, then writes after approval.
- `tool:native.shell.run {"command":"..."}` enters `WAITING_APPROVAL`, then returns stdout/stderr after approval.
- `tool:native.fs.read {"path":"../outside.txt"}` fails the task and stores no successful tool output.

**Step 3: Run tests to verify they fail**

Run: `cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke`

Expected: FAIL until app builders pass workspace root and executor supports the new tools.

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`

Expected: FAIL until policy and approval resume cover write/shell.

**Step 4: Wire app builders**

Guidance:

- Add `build_sqlite_backed_app_service_with_database_url_workspace_root_and_chat_model(...)`.
- Make the existing default builders call it with a unique temp workspace root and create that directory before passing it into the runtime.
- Ensure approval resume uses the same stored workspace root when it continues the task.
- Do not add new control-plane RPCs.

**Step 5: Run runtime tests**

Run: `cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/policy_budget_sandbox_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs
git commit -m "test: cover native workspace tools in runtime policy flow"
```

## Task 7: Add Stub Model Coverage For A Real M3 Tool Call

**Files:**

- Modify: `crates/zen-agent-adapters/src/llm/stub_chat_model.rs`
- Modify: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`
- Test: `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`

**Step 1: Write failing model tool-loop test**

Add a test where the stub model requests `native.fs.read`:

```rust
#[tokio::test]
async fn model_requested_fs_read_tool_returns_file_content_to_final_answer() -> Result<()> {
    let workspace = unique_workspace("model-fs-read")?;
    std::fs::write(workspace.join("note.txt"), "from file")?;
    let service = zen_agent_app::build_sqlite_backed_app_service_with_workspace_root(workspace).await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(started.session_id.clone(), "please read workspace note".to_owned())
        .await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert!(reply.assistant_text.contains("from file"));
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-app --test tool_turn_loop_smoke model_requested_fs_read_tool_returns_file_content_to_final_answer -- --exact`

Expected: FAIL because `StubChatModel` does not request `native.fs.read`.

**Step 3: Extend `StubChatModel` narrowly**

Add one deterministic branch:

- Prompt contains `read workspace note`.
- If no tool result exists, return a tool call:

```json
{ "path": "note.txt" }
```

- If the last tool result exists, parse `content` and return `file-read-finished: <content>`.

Do not expand the stub into a general parser.

**Step 4: Run model loop test**

Run: `cargo test -p zen-agent-app --test tool_turn_loop_smoke model_requested_fs_read_tool_returns_file_content_to_final_answer -- --exact`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/llm/stub_chat_model.rs crates/zen-agent-app/tests/tool_turn_loop_smoke.rs
git commit -m "test: cover model requested native fs read"
```

## Task 8: Update Compatibility Matrix And M3 Documentation Links

**Files:**

- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- Modify: `crates/zen-agent-adapters/src/compatibility/static_compatibility_catalog.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Test: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write failing compatibility smoke assertion**

Update the gRPC compatibility smoke to expect entries for:

- `tool.native.fs.read`
- `tool.native.fs.write`
- `tool.native.shell.run`

Expected replacement/operator posture:

- fs read/write are native Rust workspace tools.
- shell run is native, bounded, non-interactive, approval-gated.

**Step 2: Run test to verify it fails**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_list_compatibility_returns_retirement_matrix -- --exact`

Expected: FAIL because the compatibility catalog does not include M3 entries.

**Step 3: Update compatibility catalog and docs**

Add compatibility catalog entries with `SupportedBaseline` status.

Update `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md` with rows:

| Legacy Surface | Rust Replacement | Status | Operator Action |
|---|---|---|---|
| workspace file read | `native.fs.read` | Supported baseline | Approval-free read-only workspace access; boundary checked |
| workspace file write | `native.fs.write` | Supported baseline | Approval required; workspace boundary checked |
| terminal command | `native.shell.run` | Supported baseline | Approval required; bounded non-interactive shell from workspace root |

Update the M3 milestone section to include this implementation plan link.

Update the master plan status table:

- `V0.2-M2`: `DONE`
- `V0.2-M3`: `ACTIVE`, link to this plan

**Step 4: Run compatibility smoke**

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_list_compatibility_returns_retirement_matrix -- --exact`

Expected: PASS.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md crates/zen-agent-adapters/src/compatibility/static_compatibility_catalog.rs bins/zen-agent-service/tests/grpc_smoke.rs docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md docs/plans/v0.2/2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md
git commit -m "docs: split v0.2 m3 native workspace tools plan"
```

## Task 9: Final M3 Verification

**Files:**

- No production file edits unless failures expose missing integration.

**Step 1: Run focused M3 checks**

Run:

```bash
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-app --test policy_budget_sandbox_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
```

Expected: PASS.

Run the remaining focused adapter checks explicitly:

```bash
cargo test -p zen-agent-adapters --test tool_registry_smoke
cargo test -p zen-agent-adapters --test static_personal_policy_smoke
cargo test -p zen-agent-adapters --test sandbox_profile_smoke
```

**Step 2: Run M1/M2 regression checks**

Run:

```bash
cargo test -p zen-agent-app --test tool_turn_loop_smoke
cargo test -p zen-agent-service --test openai_compatible_service_smoke
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke
```

Expected: PASS. This confirms M3 did not break provider tool definition threading or the bounded tool loop.

**Step 3: Run full workspace check when focused tests pass**

Run: `cargo test -q`

Expected: PASS.

**Step 4: Commit any final fixes**

```bash
git add <fixed-files>
git commit -m "fix: stabilize v0.2 m3 native tool regressions"
```

Only commit if fixes were required.

## M3 Completion Criteria

`V0.2-M3` is complete when all of the following are true:

- `native.fs.read`, `native.fs.write`, and `native.shell.run` are registered in `StaticToolRegistry`.
- `native.fs.read` can execute approval-free inside `WORKSPACE_READ`.
- `native.fs.write` requires approval and writes only after approval inside `WORKSPACE_WRITE`.
- `native.shell.run` requires approval and executes only after approval inside `WORKSPACE_SHELL`.
- `native.shell.run` enforces a hard timeout and fails with a bounded timeout error instead of hanging the runtime.
- Workspace boundary violations fail before any outside file is read or written.
- Missing sandbox capabilities are rejected by the executor even if policy is misconfigured.
- `workspace_root` is carried explicitly from resolved service configuration into tool execution context.
- Tool outputs and failures are persisted in tool call records and runtime events.
- OpenAI-compatible request shaping still includes the expanded tool definitions when sourced from `StaticToolRegistry`.
- Hermes compatibility matrix documents the new native workspace tool posture.

## Explicit Non-Goals For M3

- No CLI/TUI direct chat workflow.
- No interactive shells or streaming terminal output.
- No network-enabled tool profile.
- No plugin marketplace or filesystem-backed skills.
- No broad command parser for `tool:` prompts beyond the existing JSON input convention.
