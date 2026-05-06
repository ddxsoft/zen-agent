# V0.2-M6 Local Skills And Release Closure Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已经落地的 `V0.2-M1` 到 `V0.2-M5` 代码基线上，补齐 filesystem-backed local skills、direct CLI prompt skill injection，以及 `v0.2` operator/release contract 文档收口，使 `v0.2` 进入发布冻结状态。

**Architecture:** 保持 `zen-agent-service` 是唯一 runtime owner，不重开 session/task/runtime ownership。`M6` 只在现有 `ExtensionCatalogPort`、`SkillDescriptor`、`SkillContextAttached` 和 prompt assembly seam 上做增量接线：用 filesystem-backed catalog 取代 service 中的 static-only skill path，读取 `.zen-agent/skills` 与 `<workspace>/skills` 的 descriptor JSON，按技能名合并并让 workspace skill 覆盖 profile skill；再把 direct `SubmitPrompt` 扩成可选 `skill_names`，复用已有 gateway attach 语义写入 runtime events 和 prompt context。最后以 operator guide、known limitations、release closure 文档冻结 `v0.2` 合同，不扩张 marketplace、dynamic loading、MCP、plugin runtime 或新的 client ownership。

**Tech Stack:** Rust workspace, `serde` / `serde_json`, `tokio`, `tonic` protobuf control-plane, `zen-agent-core` local profile bootstrap, `zen-agent-app` prompt assembly/runtime events, `zen-agent-adapters` extension catalog, CLI/TUI thin clients, markdown operations docs.

## Current Code Facts To Preserve

- `crates/zen-agent-domain/src/extensions.rs` 已经有 `SkillDescriptor` / `SkillContextBlock` / `PromptContext` access mode。
- `crates/zen-agent-app/src/session_runtime.rs` 已经支持 gateway prompt 的 `skill_names`、`SkillContextAttached` runtime event 和 prompt skill block 注入。
- `crates/zen-agent-app/src/prompt_assembly.rs` 与 `crates/zen-agent-app/src/skill_context.rs` 已经会把 skill blocks 组装进 system message。
- `crates/zen-agent-app/src/lib.rs`、`bins/zen-agent-service/src/grpc.rs` 仍把 `StaticExtensionCatalog::for_p5_m1()` 硬编码为唯一 catalog。
- `crates/zen-agent-core/src/local_profile.rs` 当前只初始化 `service.json` / `client.json` / `state.sqlite3`，没有 `skills/` 目录合同。
- `SubmitGatewayPrompt` 已经有 `skill_names` / `applied_skills`；direct `SubmitPrompt` 和 CLI `prompt` 还没有对应 surface。

## M6 Scope

- Add filesystem-backed local skill discovery from profile-local and workspace-local directories.
- Keep static gateway/plugin descriptors, but replace static-only skills with merged file-based skills.
- Extend direct `SubmitPrompt` and CLI `prompt` to accept `--skill`.
- Preserve existing gateway skill attach path and reuse the same runtime event contract.
- Freeze `v0.2` operator guide, known limitations, compatibility notes, release gate, and closure docs.

## Explicit Non-Goals

- No dynamic skill execution runtime.
- No marketplace, sync, hub, conditional activation, or remote catalog.
- No new TUI ownership or direct SQLite reads.
- No new gateway platforms, MCP/ACP/WASM, or plugin install lifecycle.
- No packaging/system service expansion beyond the current local self-host contract.

### Task 1: Freeze Profile Skill Directory And Filesystem Catalog Contract

**Files:**
- Modify: `crates/zen-agent-core/src/local_profile.rs`
- Modify: `crates/zen-agent-core/tests/local_profile_smoke.rs`
- Create: `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs`
- Modify: `crates/zen-agent-adapters/src/extensions/mod.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/tests/filesystem_skill_catalog_smoke.rs`

**Step 1: Write the failing tests**

Add one profile bootstrap smoke and one adapter smoke that lock the M6 contract:

```rust
#[test]
fn workspace_local_profile_bootstrap_creates_skills_dir() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;

    assert!(layout.profile_dir.join("skills").exists());
    Ok(())
}

#[tokio::test]
async fn filesystem_skill_catalog_merges_profile_and_workspace_skills() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let profile_dir = temp.path().join(".zen-agent").join("skills");
    let workspace_dir = temp.path().join("skills");
    std::fs::create_dir_all(&profile_dir)?;
    std::fs::create_dir_all(&workspace_dir)?;

    std::fs::write(
        profile_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"profile copy",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"profile"}],
  "may_be_runtime_owner":false
}"#,
    )?;
    std::fs::write(
        workspace_dir.join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"workspace override",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"workspace"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let catalog = FilesystemSkillCatalog::new(profile_dir, workspace_dir);
    let skill = catalog
        .get_skill("skill.safe-execution")
        .await?
        .expect("skill");

    assert_eq!(skill.description, "workspace override");
    assert_eq!(skill.context_blocks[0].content, "workspace");
    Ok(())
}
```

**Step 2: Run tests to verify they fail**

Run:

```bash
cargo test -p zen-agent-core local_profile_smoke -q
cargo test -p zen-agent-adapters --test filesystem_skill_catalog_smoke -q
```

Expected: FAIL because `initialize_workspace_local_profile` does not create `.zen-agent/skills`, and `FilesystemSkillCatalog` does not exist yet.

**Step 3: Write the minimal implementation**

In `crates/zen-agent-core/src/local_profile.rs`, add a helper and create the directory during bootstrap:

```rust
impl LocalProfileLayout {
    pub fn skills_dir(&self) -> PathBuf {
        self.profile_dir.join("skills")
    }
}

pub fn initialize_workspace_local_profile(root: impl AsRef<Path>) -> Result<LocalProfileLayout> {
    let layout = LocalProfileLayout::workspace_local(root);
    fs::create_dir_all(&layout.profile_dir)?;
    fs::create_dir_all(layout.skills_dir())?;
    // existing config writes stay unchanged
    Ok(layout)
}
```

In `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs`, implement an `ExtensionCatalogPort` adapter that keeps static gateways/plugins but loads skills from JSON files:

```rust
pub struct FilesystemSkillCatalog {
    profile_skills_dir: PathBuf,
    workspace_skills_dir: PathBuf,
    static_catalog: StaticExtensionCatalog,
}

impl FilesystemSkillCatalog {
    pub fn new(profile_skills_dir: PathBuf, workspace_skills_dir: PathBuf) -> Self {
        Self {
            profile_skills_dir,
            workspace_skills_dir,
            static_catalog: StaticExtensionCatalog::for_p5_m1(),
        }
    }
}
```

Load `*.json`, deserialize `SkillDescriptor`, reject non-`PromptContext` or `may_be_runtime_owner = true`, and merge by skill name with workspace files applied after profile files.

**Step 4: Run tests to verify they pass**

Run:

```bash
cargo test -p zen-agent-core local_profile_smoke -q
cargo test -p zen-agent-adapters --test filesystem_skill_catalog_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-core/src/local_profile.rs crates/zen-agent-core/tests/local_profile_smoke.rs crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs crates/zen-agent-adapters/src/extensions/mod.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/filesystem_skill_catalog_smoke.rs
git commit -m "feat: add filesystem-backed local skill catalog"
```

### Task 2: Wire Filesystem Catalog Into Service And Extension Listing

**Files:**
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: Write the failing test**

Add a gRPC smoke that boots a profile-backed service with a JSON descriptor in `.zen-agent/skills/` and expects `ListExtensions` to surface it:

```rust
#[tokio::test]
async fn list_extensions_includes_filesystem_skill_titles_from_profile() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        layout.profile_dir.join("skills").join("workspace-research.json"),
        r#"{
  "name":"skill.workspace-research",
  "description":"Bias toward workspace-grounded reasoning.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"workspace","content":"prefer workspace facts"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let (endpoint, shutdown_tx, server_task) = spawn_profile_service(&layout.profile_dir).await?;
    let mut client = ExtensionControlClient::connect(endpoint).await?;
    let reply = client.list_extensions(ListExtensionsRequest {}).await?.into_inner();

    assert!(reply.skills.iter().any(|skill| skill.name == "skill.workspace-research"));
    let _ = shutdown_tx.send(());
    server_task.await??;
    Ok(())
}
```

**Step 2: Run test to verify it fails**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: FAIL because the service still hard-wires `StaticExtensionCatalog::for_p5_m1()`.

**Step 3: Write the minimal implementation**

Refactor the app builder so the service can inject a non-static extension catalog without changing runtime ownership:

```rust
pub async fn build_sqlite_backed_app_service_with_database_url_workspace_root_chat_model_and_extension_catalog<M, K>(
    database_url: &str,
    workspace_root: PathBuf,
    chat_model: M,
    extension_catalog: K,
) -> anyhow::Result<SessionRuntimeAppService<..., K, ...>>
where
    M: ChatModelPort + Clone,
    K: ExtensionCatalogPort + Clone,
{
    Ok(SessionRuntimeAppService::new(
        /* existing stores/tool/policy wiring */,
        extension_catalog,
        store.clone(),
        workspace_root,
        PersonalBudgetLimit::session_tool_units(16),
    ))
}
```

Then in `bins/zen-agent-service/src/grpc.rs`, construct:

```rust
let extension_catalog = FilesystemSkillCatalog::new(
    config.profile_dir.join("skills"),
    config.workspace_root.join("skills"),
);
```

Use that catalog when building `session_runtime`. Do not change `supported_rpcs`.

**Step 4: Run test to verify it passes**

Run:

```bash
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS, and existing gateway/plugin descriptors remain listed.

**Step 5: Commit**

```bash
git add crates/zen-agent-app/src/lib.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "feat: wire filesystem skill catalog into service"
```

### Task 3: Extend Direct SubmitPrompt And CLI Prompt With Skill Selection

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: Write the failing tests**

Add one proto smoke, one app smoke, and one CLI smoke:

```rust
#[tokio::test]
async fn direct_submit_prompt_attaches_selected_skill_context_before_model_call() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;
    let started = service.start_session().await?;

    let _ = service
        .submit_prompt_with_skills(
            started.session_id.clone(),
            "summarize this".to_owned(),
            vec!["skill.safe-execution".to_owned()],
        )
        .await?;

    let captured = service.captured_messages_for_test();
    assert!(captured[0].content.contains("Loaded skill blocks:"));
    assert!(captured[0].content.contains("skill.safe-execution"));
    Ok(())
}
```

And lock the CLI parser/output:

```rust
let cli = Cli::parse_from([
    "zen-agent-cli",
    "prompt",
    "session-1",
    "hello",
    "--skill",
    "skill.safe-execution",
]);
```

**Step 2: Run tests to verify they fail**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: FAIL because `SubmitPromptRequest` has no `skill_names`, CLI `prompt` has no `--skill`, and direct `submit_prompt` cannot attach skills.

**Step 3: Write the minimal implementation**

In `control_plane.proto`, extend direct prompt without changing ownership:

```proto
message SubmitPromptRequest {
  string session_id = 1;
  string prompt_text = 2;
  repeated string skill_names = 3;
}

message SubmitPromptReply {
  string session_id = 1;
  string lifecycle_state = 2;
  string workspace_id = 3;
  string assistant_text = 4;
  uint64 runtime_event_count = 5;
  string last_event_type = 6;
  string task_id = 7;
  string task_lifecycle_state = 8;
  string approval_request_id = 9;
  string approval_request_state = 10;
  string background_job_id = 11;
  string background_job_state = 12;
  repeated string applied_skills = 13;
}
```

In `crates/zen-agent-app/src/session_runtime.rs`, keep the existing API stable by delegating:

```rust
pub async fn submit_prompt(
    &self,
    session_id: String,
    prompt_text: String,
) -> Result<SubmitPromptResult> {
    self.submit_prompt_with_skills(session_id, prompt_text, Vec::new()).await
}
```

Implement `submit_prompt_with_skills`, reusing the existing `SkillAttachment` path currently only used by `submit_gateway_prompt`.

In CLI:

- add `#[arg(long = "skill")] skill_names: Vec<String>` to `Command::Prompt`
- send those names in `client::submit_prompt`
- print `skills: skill.safe-execution,...` in the prompt result output

In gRPC:

- map request `skill_names` into `submit_prompt_with_skills`
- map reply `applied_skills`

**Step 4: Run tests to verify they pass**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: add direct prompt skill injection"
```

### Task 4: Freeze Profile-Backed Release Validation For Local Skills

**Files:**
- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Modify: `bins/zen-agent-service/tests/deployment_smoke.rs`

**Step 1: Write the failing test**

Extend the profile-backed release smoke so it seeds local skill JSON and validates the user-visible M6 path:

```rust
#[tokio::test]
async fn local_profile_release_validation_covers_filesystem_skills_and_direct_prompt_injection()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    std::fs::write(
        layout.profile_dir.join("skills").join("safe.json"),
        r#"{
  "name":"skill.safe-execution",
  "description":"Keep work safe.",
  "access_mode":"PromptContext",
  "context_blocks":[{"title":"safe","content":"stay within policy"}],
  "may_be_runtime_owner":false
}"#,
    )?;

    let (endpoint, shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;
    let session_id = start_session(endpoint.clone()).await?;
    let extensions =
        zen_agent_cli::run_extensions_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    let prompt = zen_agent_cli::run_prompt_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        "summarize".to_owned(),
        vec!["skill.safe-execution".to_owned()],
    )
    .await?;
    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id,
        0,
        12,
    )
    .await?;

    assert!(extensions.contains("skill.safe-execution"));
    assert!(prompt.contains("skills: skill.safe-execution"));
    assert!(diagnostics.contains("SkillContextAttached"));
    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

**Step 2: Run tests to verify they fail**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test deployment_smoke -q
```

Expected: FAIL because the profile bootstrap/release path does not yet exercise local file skills end-to-end.

**Step 3: Write the minimal implementation**

Fix only whatever is still missing after Tasks 1-3:

- ensure missing `skills/` directories are treated as empty catalogs, not fatal errors
- ensure profile-backed service startup resolves the same workspace root used by the release smoke
- ensure `run_prompt_command_with_profile` forwards `skill_names`

Do not add any new RPC beyond the direct `SubmitPrompt` extension already introduced in Task 3.

**Step 4: Run tests to verify they pass**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test deployment_smoke -q
```

Expected: PASS.

**Step 5: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs bins/zen-agent-service/tests/deployment_smoke.rs
git commit -m "test: freeze local skill release validation"
```

### Task 5: Freeze V0.2 Operator And Release Contract Docs

**Files:**
- Create: `docs/operations/2026-05-06-zen-agent-v0.2-operator-guide.md`
- Create: `docs/operations/2026-05-06-zen-agent-v0.2-known-limitations.md`
- Create: `docs/architecture/v0.2/2026-05-06-zen-agent-v0.2-release-closure.md`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-design.md`
- Modify: `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- Modify: `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`
- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- Modify: `docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md`

**Step 1: Write the failing doc checklist**

Before editing, lock the exact M6 facts the docs must state:

- skill discovery search paths: `.zen-agent/skills/*.json` then `<workspace>/skills/*.json`
- workspace skill overrides profile skill on duplicate name
- descriptor schema is `SkillDescriptor` JSON with `PromptContext` access only
- direct CLI usage includes `prompt <session_id> <text> --skill <skill-name>`
- `ListExtensions` is now file-backed for skills but still static for gateways/plugins
- release gate explicitly includes local skill discovery and prompt injection
- non-goals still exclude marketplace, dynamic loading, sync, MCP, WASM, and multi-platform gateways

**Step 2: Run manual review to prove the checklist currently fails**

Run:

```bash
rg -n "operator guide|known limitations|skill discovery|prompt --skill|release closure" docs/architecture/v0.2 docs/operations
```

Expected: FAIL in the practical sense that no dedicated `v0.2` operator guide or `v0.2` known-limitations/closure docs exist yet.

**Step 3: Write the minimal documentation**

In the new operator guide, include the concrete descriptor example:

```json
{
  "name": "skill.workspace-research",
  "description": "Bias the assistant toward workspace-grounded reasoning.",
  "access_mode": "PromptContext",
  "context_blocks": [
    {
      "title": "workspace",
      "content": "Prefer facts from the current workspace and transcript before guessing."
    }
  ],
  "may_be_runtime_owner": false
}
```

And the concrete CLI path:

```bash
zen-agent-cli extensions
zen-agent-cli prompt <session-id> "summarize the repo state" --skill skill.workspace-research
zen-agent-cli inspect-session <session-id>
```

Update the master plan and milestones so:

- `V0.2-M5` becomes `DONE`
- `V0.2-M6` becomes `ACTIVE` while work is in progress
- the new M6 implementation plan is linked as the current execution entry

When M6 is complete, the same docs should be updated one more time to mark `V0.2-M6` as `DONE` and link the final release closure artifact.

**Step 4: Re-run the review**

Run:

```bash
rg -n "skill discovery|prompt --skill|release closure|known limitations|operator guide" docs/architecture/v0.2 docs/operations
```

Expected: PASS, with all M6-facing docs present and cross-linked.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-06-zen-agent-v0.2-operator-guide.md docs/operations/2026-05-06-zen-agent-v0.2-known-limitations.md docs/architecture/v0.2/2026-05-06-zen-agent-v0.2-release-closure.md docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-design.md docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md
git commit -m "docs: freeze v0.2 local skills release contract"
```

### Task 6: Final M6 Verification

**Files:**
- Modify: none unless a regression fix is required

**Step 1: Run focused M6 tests**

Run:

```bash
cargo test -p zen-agent-core local_profile_smoke -q
cargo test -p zen-agent-adapters --test filesystem_skill_catalog_smoke -q
cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
```

Expected: PASS.

**Step 2: Run adjacent regression tests**

Run:

```bash
cargo test -p zen-agent-app resume_interrupt_smoke -q
cargo test -p zen-agent-app --test background_job_runtime_smoke -q
cargo test -p zen-agent-app diagnostics_runtime_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
```

Expected: PASS. M6 must not break M4/M5 operational behavior.

**Step 3: Run workspace verification**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 4: Update milestone status after the green run**

In:

- `docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md`
- `docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md`

set `V0.2-M6` to `DONE`, point to the release closure artifact, and keep `v0.2` release gate wording aligned with the finished code.

**Step 5: Commit**

```bash
git add docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md docs/plans/v0.2/2026-05-05-zen-agent-v0-2-usable-local-agent-implementation-plan.md
git commit -m "chore: close v0.2 m6 release gate"
```

## M6 Completion Criteria

`V0.2-M6` is complete when all of the following are true:

- local skill descriptors are discovered from `.zen-agent/skills` and `<workspace>/skills`
- duplicate skill names resolve deterministically with workspace override precedence
- `ListExtensions` returns file-backed skills while preserving static gateway/plugin entries
- direct `SubmitPrompt` and CLI `prompt` can attach selected skill context via `--skill`
- `SkillContextAttached` is visible in diagnostics/release validation evidence
- operator guide, known limitations, compatibility notes, release gate, and rollback/closure docs agree on the same `v0.2` contract
- `cargo test -q` passes across the workspace

## Explicit Non-Goals For M6

- No skill execution engine, only prompt-context descriptors
- No plugin marketplace, sync, hub, install/update lifecycle, or remote registry
- No TUI composer overhaul beyond existing M4 chat workflow
- No new gateway platforms or parity expansion
- No deployment-manager/system-service packaging work
