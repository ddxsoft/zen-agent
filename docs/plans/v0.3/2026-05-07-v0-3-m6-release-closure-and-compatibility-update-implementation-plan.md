# V0.3-M6 Release Closure And Compatibility Update Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze the `v0.3` release contract, operator evidence, known limitations, Hermes compatibility updates, and release validation after `V0.3-M1` through `V0.3-M5` have landed.

**Architecture:** M6 is a release-closure milestone, not a runtime-expansion milestone. Keep `zen-agent-service` as the only runtime owner and keep CLI/TUI as thin gRPC clients. Use release smoke tests to prove the already-landed streaming, TUI/CLI interaction, context recovery, provider switching, and approval shell safety contracts, then align operations docs and milestone backlinks with that evidence.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `prost`, existing gRPC control-plane tests, existing CLI/TUI thin-client helpers, markdown architecture and operations docs.

## Source Documents

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m1-streaming-runtime-contract-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m2-interactive-tui-cli-local-console-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m3-context-memory-compression-recovery-hardening-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m4-minimal-provider-profile-model-switching-implementation-plan.md`
- `docs/plans/v0.3/2026-05-06-v0-3-m5-approval-shell-safety-hardening-implementation-plan.md`
- `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`
- `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`
- `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`

## Current Code Facts To Preserve

- `crates/zen-agent-domain/src/runtime_event.rs` and related tests already expose `AssistantDelta`, model/tool lifecycle events, reconnect cursor payloads, context signals, provider errors, and remembered approval events.
- `crates/zen-agent-app/src/session_runtime.rs` already writes service-owned streaming events, builds recovery-aware prompt context, classifies provider errors, and applies remembered approval decisions.
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` already exposes `WatchSessionEvents`, `ProviderControl`, M3 diagnostics fields, approval safety snapshots, and remembered approval list/revoke RPCs.
- `bins/zen-agent-cli/tests/cli_smoke.rs` already covers streaming prompt output, model switching, approval safety, remembered approvals, diagnostics formatting, and direct skill injection.
- `bins/zen-agent-tui/tests/tui_smoke.rs` already covers streaming transcript rendering, M3 diagnostics rendering, provider status rendering, and approval safety rendering.
- `bins/zen-agent-service/tests/provider_profile_smoke.rs` already covers service-owned model switching and provider error diagnostics.
- `bins/zen-agent-service/tests/release_closure_smoke.rs` still reflects the v0.2 release closure shape and should be extended to freeze the v0.3 release path.
- Operations docs still primarily describe `v0.2` / `v0.2-M4` behavior and must be aligned with the landed `v0.3` contracts.

## M6 Scope

- Add release validation smoke coverage for the complete v0.3 user-visible path.
- Create `v0.3` release closure, operator guide, and known limitations documents.
- Update Hermes compatibility matrix for streaming, interactive TUI/CLI, provider profile, context recovery, and approval safety.
- Update local self-host quickstart and install/configuration guide to describe the `v0.3` primary workflow.
- Update v0.3 milestones with the M6 implementation plan backlink and final release closure evidence.
- Run focused M1-M5 regression commands and the full workspace release gate.

## Explicit Non-Goals

- No new RPCs.
- No new provider router, setup wizard, fallback matrix, OAuth, or native Anthropic credential discovery.
- No MCP/ACP/browser/voice/plugin marketplace/gateway parity work.
- No web dashboard, multi-user, team governance, namespace, or operator cockpit.
- No new shell backend, persistent shell, SSH, Docker, Modal, Daytona, or Singularity support.
- No memory provider plugins or remote memory namespace.

### Task 1: Freeze V0.3 Release Validation Smoke

**Files:**

- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Optional Modify: `bins/zen-agent-service/tests/provider_profile_smoke.rs`
- Test: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Test: `bins/zen-agent-service/tests/provider_profile_smoke.rs`

**Step 1: Write the failing release smoke**

Add a new test to `bins/zen-agent-service/tests/release_closure_smoke.rs`:

```rust
#[tokio::test]
async fn v0_3_release_validation_covers_streaming_context_provider_and_approval_safety()
-> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let status =
        zen_agent_cli::run_status_command_with_profile(None, Some(layout.profile_dir.clone())).await?;
    assert!(status.contains("WatchSessionEvents"));
    assert!(status.contains("GetProviderStatus"));
    assert!(status.contains("SwitchModel"));
    assert!(status.contains("ListRememberedApprovals"));

    let session_id = start_session(endpoint.clone()).await?;
    let streaming = zen_agent_cli::run_streaming_prompt_command_with_skills(
        endpoint.clone(),
        session_id.clone(),
        "hello v0.3 streaming".to_owned(),
        vec!["skill.safe-execution".to_owned()],
        16,
    )
    .await?;
    assert!(streaming.contains("AssistantDelta"));
    assert!(streaming.contains("ModelCallStarted"));
    assert!(streaming.contains("AssistantTurnCompleted"));
    assert!(streaming.contains("assistant:"));

    let diagnostics = zen_agent_cli::run_inspect_session_command_with_profile(
        None,
        Some(layout.profile_dir.clone()),
        session_id.clone(),
        0,
        64,
    )
    .await?;
    assert!(diagnostics.contains("latest_context_pressure"));
    assert!(diagnostics.contains("memory recall"));
    assert!(diagnostics.contains("recovery"));
    assert!(diagnostics.contains("SkillContextAttached"));

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("model: stub"));
    let switched =
        zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));

    let waiting = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "tool:native.shell.run {\"command\":\"echo hello\"}".to_owned(),
    )
    .await?;
    let approval_id = extract_field(&waiting, "approval_request_id");
    let inspected =
        zen_agent_cli::run_inspect_session_command(endpoint.clone(), session_id, 0, 64).await?;
    assert!(inspected.contains("sandbox_profile: WORKSPACE_SHELL"));
    assert!(inspected.contains("risk_reason:"));
    assert!(inspected.contains("pattern_key:"));

    let approved = zen_agent_cli::run_approve_command_with_remember(
        endpoint.clone(),
        approval_id,
        "release validation".to_owned(),
        true,
    )
    .await?;
    assert!(approved.contains("approval_state: APPROVED"));
    let remembered = zen_agent_cli::run_remembered_approvals_command(endpoint).await?;
    assert!(remembered.contains("native.shell.run"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

**Step 2: Add a v0.3 profile helper**

In the same test file, add a helper similar to the existing profile writer but with provider model metadata:

```rust
fn write_v0_3_profile(layout: &zen_agent_core::LocalProfileLayout, addr: SocketAddr) -> Result<()> {
    std::fs::write(
        &layout.service_config_path,
        format!(
            r#"{{
  "bind_address":"{addr}",
  "database_url":"{}",
  "chat_model": {{
    "provider":"stub",
    "base_url":null,
    "model":"stub",
    "api_key_env":"OPENAI_API_KEY",
    "timeout_secs":30,
    "capabilities": {{
      "streaming":true,
      "tool_calls":true,
      "max_context_units":8000,
      "unsupported_feature_reason":null
    }},
    "models":[
      {{
        "model":"stub",
        "display_name":"Stub",
        "max_context_units":8000,
        "supports_tools":true,
        "supports_streaming":true
      }},
      {{
        "model":"stub-alt",
        "display_name":"Stub Alt",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true
      }}
    ]
  }}
}}"#,
            layout.database_url()
        ),
    )?;
    std::fs::write(
        &layout.client_config_path,
        format!(r#"{{"service_endpoint":"http://{addr}"}}"#),
    )?;
    Ok(())
}
```

**Step 3: Run test to verify failure or gaps**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke v0_3_release_validation_covers_streaming_context_provider_and_approval_safety -q
```

Expected: FAIL if release smoke helpers or formatted CLI output do not yet expose all required v0.3 evidence. If it passes immediately, keep it as the release contract.

**Step 4: Make the minimal test-support fixes**

Only fix gaps required by the smoke:

- expose existing CLI helper functions from `zen-agent-cli` if already implemented but not public
- adjust assertions to match existing formatter labels if the labels already convey the required evidence
- keep the runtime/control-plane contract unchanged

Do not add new production features in M6.

**Step 5: Run focused release tests**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs bins/zen-agent-service/tests/provider_profile_smoke.rs
git commit -m "test: freeze v0.3 release validation"
```

### Task 2: Create V0.3 Release Closure Document

**Files:**

- Create: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`

**Step 1: Write the release closure skeleton**

Create `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md` with these sections:

```markdown
# Zen Agent v0.3 Release Closure

## Purpose

本文档冻结 `zen-agent v0.3` 的发布合同、验证范围、非目标和回滚边界。

## Closed Release Contract

`v0.3` 发布前必须满足：

- service-owned streaming runtime events 可被 CLI/TUI 消费并支持 reconnect cursor
- TUI/CLI 可以完成 composer/prompt、streaming response、approval、interrupt/resume 和 transcript workflow
- context pressure、memory recall/write、compression 和 recovery projection 有可验证闭环
- provider profile/model switching 的最小合同成立，默认 OpenAI-compatible path 不回归
- shell/write approval 输出包含 command/path、workspace root、sandbox、budget、risk reason 和 pattern key
- shell subprocess secret redaction 有测试覆盖
- remembered approvals 只在 local personal profile 内生效，并支持 list/revoke/diagnostics
- Hermes compatibility matrix、operator guide 和 known limitations 已更新
- `cargo test -q` 全 workspace 通过
```

**Step 2: Add operator evidence**

Add a section:

```markdown
## Operator Evidence

发布证据至少应包含：

- `zen-agent-cli stream-prompt <session-id> "<text>"` 或等价 streaming prompt helper 可见 `AssistantDelta`
- `zen-agent-cli inspect-session <session-id>` 可见 context、memory、compression、recovery 和 provider diagnostics
- `zen-agent-cli models` / `zen-agent-cli switch-model <model>` 可验证 service-owned model switching
- `zen-agent-cli approve <approval-id> --remember` 后 `zen-agent-cli remembered-approvals` 可见 local remembered decision
- TUI chat/status 视图可渲染 streaming transcript、provider status、context/recovery 和 approval safety context
- release closure smoke、provider profile smoke、grpc smoke、cli smoke、tui smoke 通过
```

**Step 3: Add rollback and deferred scope**

Include:

```markdown
## Rollback Boundary

- 回滚 release docs 不应删除 runtime events、provider profile、approval safety 或 remembered approval schema。
- 如果 v0.3 release smoke 失败，先回退到 v0.2 operator path：status、start-session、prompt、approval、transcript、extensions。
- 不允许通过让 CLI/TUI 直连 provider、SQLite 或 tool executor 来绕过 release gate。

## Deferred Scope

本次 closure 明确不包含 MCP/ACP/browser/voice/plugin marketplace/multi-platform gateway parity/full provider router/multi-user/operator cockpit。
```

**Step 4: Link closure from design and milestones**

Add the new release closure document to the `Related Documents` sections in:

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`

**Step 5: Review the doc links**

Run:

```bash
rg -n "v0.3-release-closure|Closed Release Contract|Operator Evidence|Rollback Boundary" docs/architecture/v0.3
```

Expected: The closure document and backlinks are present.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md
git commit -m "docs: freeze v0.3 release closure"
```

### Task 3: Write V0.3 Operator Guide And Known Limitations

**Files:**

- Create: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Create: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Modify: `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`
- Modify: `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`

**Step 1: Create the v0.3 operator guide**

The guide must cover these operator paths:

- profile layout inherited from v0.2
- service startup and CLI/TUI endpoint resolution
- streaming watch / streaming prompt usage
- TUI chat/composer, approval, interrupt/resume, cancel-task surface
- context pressure, memory, compression, and recovery diagnostics
- provider status, list models, switch model
- shell/write approval safety fields
- remembered approval list/revoke workflow
- release validation commands

Include concrete CLI examples:

```bash
zen-agent-cli status
zen-agent-cli start-session
zen-agent-cli stream-prompt <session-id> "hello streaming"
zen-agent-cli watch-events <session-id>
zen-agent-cli inspect-session <session-id>
zen-agent-cli models
zen-agent-cli switch-model stub-alt
zen-agent-cli prompt <session-id> 'tool:native.shell.run {"command":"echo hello"}'
zen-agent-cli approve <approval-id> --note "local shell approved" --remember
zen-agent-cli remembered-approvals
zen-agent-cli revoke-remembered-approval <remembered-approval-id>
zen-agent-tui --view chat --session-id <session-id>
```

Use actual command names from `bins/zen-agent-cli/src/main.rs`. If a command is named differently, update the examples to match the parser instead of changing code.

**Step 2: Create v0.3 known limitations**

The known limitations document must explicitly state:

- streaming is service-owned event streaming, not direct provider streaming in clients
- provider/profile is minimal switching, not a full provider router
- remembered approvals are local personal-profile decisions, not enterprise policy
- shell safety covers local non-interactive shell only
- memory/compression/recovery are local substrate only, not external memory provider integrations
- TUI is a thin client and does not own session/task/runtime truth
- MCP/ACP/browser/voice/plugin marketplace/gateway parity remain deferred

**Step 3: Update quickstart**

In `docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md`:

- change the supported path from `v0.2-M4` to `v0.3`
- add a streaming prompt/watch step
- add a model status/switch step
- add a context/recovery diagnostics step
- update the approval example to include approval safety inspection and optional `--remember`
- add links to the v0.3 operator guide and known limitations

**Step 4: Update install/configuration guide**

In `docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md`:

- update the purpose line from `v0.2` to `v0.3`
- document provider model metadata fields if not already covered
- document streaming CLI/TUI daily workflow
- document remembered approvals list/revoke
- keep v0.2 local skills content because it remains part of v0.3 baseline

**Step 5: Review the operations docs**

Run:

```bash
rg -n "v0.3|stream-prompt|watch-events|switch-model|remembered-approvals|context pressure|recovery|approval safety|known limitations" docs/operations
```

Expected: v0.3 operator guide, known limitations, quickstart, and usage guide all expose the release contract.

**Step 6: Commit**

```bash
git add docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md
git commit -m "docs: add v0.3 operator guide and limitations"
```

### Task 4: Update Hermes Compatibility Matrix For V0.3

**Files:**

- Modify: `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`

**Step 1: Add v0.3 compatibility rows**

Update the matrix purpose from `v0.2` to `v0.3`, then add or update rows for:

```markdown
| unified streaming | service-owned `WatchSessionEvents` + `AssistantDelta` runtime events | Narrow replacement | Clients consume gRPC event stream with cursor; no direct provider subscription | `crates/zen-agent-domain/src/runtime_event.rs` |
| interactive CLI/TUI | `zen-agent-cli` streaming/watch/model/approval commands + `zen-agent-tui` chat control surface | Narrow replacement | Use thin control-plane clients; service owns runtime truth | `bins/zen-agent-cli/tests/cli_smoke.rs` |
| provider router | minimal `ProviderControl` profile/model switching | Narrow replacement | Use `models`, `provider-status`, `switch-model`; no full router/fallback matrix | `bins/zen-agent-service/tests/provider_profile_smoke.rs` |
| memory improvements | local context pressure, memory, compression, recovery diagnostics | Narrow replacement | Inspect session diagnostics; no external memory provider | `crates/zen-agent-app/tests/compression_recovery_smoke.rs` |
| smart approvals | local approval safety context + remembered approvals | Narrow replacement | Inspect approval safety, approve/deny, optionally remember/revoke local pattern | `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs` |
| persistent shell | local non-interactive `native.shell.run` with approval and env redaction | Partial local replacement | No persistent shell backend, SSH, Docker, Modal, or Daytona | `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs` |
```

**Step 2: Keep v0.2 baseline rows**

Do not delete v0.2 rows for native tools, local skills, CLI/TUI replacement, gateway loopback, plugin static catalog, or retired Python surfaces. Update their status wording only if needed to fit v0.3.

**Step 3: Add non-parity note**

Add a short note:

```markdown
`zen-agent v0.3` intentionally does not claim Hermes v0.3 parity. The release keeps only the personal local runtime subset: streaming, interactive local control, context recovery, minimal provider switching, and approval safety.
```

**Step 4: Review the matrix**

Run:

```bash
rg -n "unified streaming|ProviderControl|context pressure|smart approvals|persistent shell|does not claim Hermes v0.3 parity" docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md
```

Expected: All v0.3 compatibility rows and the non-parity note are present.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md
git commit -m "docs: update hermes compatibility for v0.3"
```

### Task 5: Update Milestone Backlinks And Release Gate State

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- Modify: `docs/plans/v0.3/2026-05-07-v0-3-m6-release-closure-and-compatibility-update-implementation-plan.md`

**Step 1: Add M6 implementation plan link**

Under `### V0.3-M6：v0.3 release closure 与兼容矩阵更新`, add:

```markdown
**实施计划：**

- `docs/plans/v0.3/2026-05-07-v0-3-m6-release-closure-and-compatibility-update-implementation-plan.md`
```

**Step 2: Add M6 closure evidence**

After implementation is complete, add a short evidence list under the M6 section:

```markdown
**收口证据：**

- v0.3 release closure: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- v0.3 operator guide: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- v0.3 known limitations: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- Hermes compatibility matrix updated for v0.3 non-parity scope
```

**Step 3: Keep release gate aligned**

Confirm the `Release Gate` section still includes:

- streaming runtime events consumed by CLI/TUI with reconnect cursor
- TUI composer/streaming/approval/interrupt/resume/transcript workflow
- context pressure, memory recall/write, compression, recovery projection
- provider profile/model switching
- shell/write approval safety and env redaction
- diagnostics coverage for streaming/context/memory/approval/provider/latest task
- Hermes compatibility matrix and known limitations
- `cargo test -q`

**Step 4: Review milestones**

Run:

```bash
rg -n "V0.3-M6|release closure|implementation-plan|收口证据|cargo test -q" docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md
```

Expected: M6 link, closure evidence, and release gate are consistent.

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md docs/plans/v0.3/2026-05-07-v0-3-m6-release-closure-and-compatibility-update-implementation-plan.md
git commit -m "docs: plan v0.3 m6 release closure"
```

### Task 6: Final V0.3 Release Verification

**Files:**

- Modify: none unless regression fixes are required

**Step 1: Run focused M6 release tests**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_streaming_chat_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_model_switch_smoke -q
cargo test -p zen-agent-cli --test cli_smoke cli_approval_safety_smoke -q
cargo test -p zen-agent-tui --test tui_smoke tui_approval_safety_smoke -q
```

Expected: PASS.

**Step 2: Run M1-M5 regression guard tests**

Run:

```bash
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
```

Expected: PASS.

**Step 3: Run workspace release gate**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 4: Record verification evidence**

If all tests pass, update:

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`

Add a dated verification note with:

- focused M6 release tests passed
- M1-M5 regression guard tests passed
- `cargo test -q` passed
- any known residual limitations are documented in `2026-05-07-zen-agent-v0.3-known-limitations.md`

**Step 5: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md
git commit -m "chore: close v0.3 release gate"
```

## Acceptance Criteria

- A v0.3 release closure document exists and freezes release contract, operator evidence, rollback boundary, and deferred scope.
- A v0.3 operator guide explains streaming, TUI/CLI control, context recovery diagnostics, provider switching, approval safety, and remembered approval operations.
- A v0.3 known limitations document prevents misreading the release as Hermes parity or ecosystem expansion.
- Hermes compatibility matrix reflects v0.3 narrow replacements and explicit non-parity.
- Local self-host quickstart and installation/configuration guide describe the v0.3 primary workflow.
- Release smoke covers streaming, context/recovery diagnostics, provider switching, approval safety, remembered approvals, and local skills.
- M6 is linked from the v0.3 milestone document.
- `cargo test -q` passes before release closure is marked complete.

## Full M6 Verification

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-domain --test runtime_event_domain_smoke -q
cargo test -p zen-agent-app --test submit_prompt_smoke -q
cargo test -p zen-agent-app --test tool_turn_loop_smoke -q
cargo test -p zen-agent-app --test compression_recovery_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-app --test tool_approval_runtime_smoke -q
cargo test -p zen-agent-adapters --test native_tool_executor_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
cargo test -p zen-agent-service --test grpc_smoke -q
cargo test -q
```

Plan complete and saved to `docs/plans/v0.3/2026-05-07-v0-3-m6-release-closure-and-compatibility-update-implementation-plan.md`.
