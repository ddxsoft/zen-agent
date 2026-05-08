# V0.3.2-M5 Release Closure And Provider Contract Freeze Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** Freeze the `v0.3.2` provider contract, operator evidence, release docs, and residual limitations after `V0.3.2-M1` through `V0.3.2-M4` have landed.

**Architecture:** `V0.3.2-M5` is a release-closure milestone, not a new runtime feature milestone. Keep `zen-agent-service` as the only provider/runtime owner and keep CLI/TUI as thin control-plane clients. Use release smoke and focused regression evidence to prove the already-landed capability taxonomy, metadata consistency, error normalization, and profile/config/model validation contracts, then align architecture and operations docs to that exact shipped boundary.

**Tech Stack:** Rust workspace, `tokio`, `tonic`, existing release/provider/CLI/TUI smoke helpers, markdown architecture docs, markdown operations docs, and the current `cargo test -q` release gate.

## Source Documents

- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m1-capability-taxonomy-hardening-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m2-provider-model-metadata-consistency-implementation-plan.md`
- `docs/plans/v0.3/2026-05-07-v0-3-2-m3-provider-error-normalization-implementation-plan.md`
- `docs/plans/v0.3/2026-05-08-v0-3-2-m4-profile-config-model-validation-hardening-implementation-plan.md`

## Current Code Baseline

- `V0.3.2-M1` through `V0.3.2-M4` are already implemented: provider capabilities, provider/model metadata, normalized provider errors, and config/model validation now flow through service config, diagnostics, gRPC, CLI, and TUI.
- `bins/zen-agent-service/tests/release_closure_smoke.rs` currently freezes the broader `v0.3` release path, including streaming, diagnostics, provider switch, approval safety, and remembered approvals, but it does not yet explicitly freeze the narrower `v0.3.2` provider contract evidence.
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`, `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, and `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md` describe the `v0.3` runtime baseline, but they do not yet record the hardened `v0.3.2` provider contract boundary.
- The `v0.3.2` roadmap has implementation plan links for `M1` through `M4`, but `M5` still lacks an implementation plan backlink and closure evidence note.
- `cargo test -q` currently passes and should remain the final release gate for `M5`.

## M5 Scope

In scope:

- Add release smoke coverage that explicitly freezes the `v0.3.2` provider status/model switch/diagnostics/operator-error contract.
- Create a dedicated `v0.3.2` release closure document.
- Update `v0.3` architecture and operations docs to record the shipped `v0.3.2` provider contract and residual limitations.
- Add the `M5` implementation-plan backlink and closure evidence note to the `v0.3.2` roadmap.
- Run focused `M1-M4` provider regression commands and the full workspace release gate.

Out of scope:

- No new provider kinds, provider router, fallback matrix, setup wizard, OAuth, or centralized credential flow.
- No CLI/TUI local provider cache or local provider/model truth.
- No schema redesign for diagnostics or provider status beyond proving the existing contract.
- No `v0.3.3` resilience work; `M5` only freezes `v0.3.2`.

## Task 1: Freeze V0.3.2 Provider Release Smoke

**Files:**

- Modify: `bins/zen-agent-service/tests/release_closure_smoke.rs`
- Test: `bins/zen-agent-service/tests/release_closure_smoke.rs`

**Step 1: Write the failing v0.3.2 provider release smoke**

Add to `bins/zen-agent-service/tests/release_closure_smoke.rs`:

```rust
#[tokio::test]
async fn v0_3_2_release_validation_freezes_provider_contract() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let layout = zen_agent_core::initialize_workspace_local_profile(temp.path())?;
    seed_default_skill_descriptors(&layout)?;
    let addr = reserve_local_addr().await?;
    write_v0_3_2_provider_profile(&layout, addr)?;
    let endpoint = format!("http://{addr}");
    let (shutdown_tx, server) = spawn_profile_service(&layout.profile_dir).await?;

    let provider_status = zen_agent_cli::run_provider_status_command(endpoint.clone()).await?;
    assert!(provider_status.contains("provider: stub"));
    assert!(provider_status.contains("active_model: stub"));
    assert!(provider_status.contains("tool_calls_state: supported"));

    let models = zen_agent_cli::run_models_command(endpoint.clone()).await?;
    assert!(models.contains("model: stub"));
    assert!(models.contains("model: stub-alt"));
    assert!(models.contains("tool_calls_unsupported_reason: model_unsupported"));

    let switched =
        zen_agent_cli::run_switch_model_command(endpoint.clone(), "stub-alt".to_owned()).await?;
    assert!(switched.contains("active_model: stub-alt"));
    assert!(switched.contains("tool_calls_state: unsupported"));
    assert!(switched.contains("tool_calls_unsupported_reason: model_unsupported"));

    let started = zen_agent_cli::run_start_session_command(endpoint.clone()).await?;
    let session_id = extract_field(&started, "session_id");
    let error = zen_agent_cli::run_prompt_command(
        endpoint.clone(),
        session_id.clone(),
        "hello provider contract".to_owned(),
    )
    .await
    .expect_err("stub-alt should reject unsupported tool-capability path");
    let classified = zen_agent_cli::format_operator_error(&error.to_string());
    assert!(classified.contains("category: provider/profile"));

    let diagnostics =
        zen_agent_cli::run_inspect_session_command(endpoint, session_id, 0, 64).await?;
    assert!(diagnostics.contains("active_provider: stub"));
    assert!(diagnostics.contains("active_model: stub-alt"));
    assert!(diagnostics.contains("provider_error: unsupported_capability"));
    assert!(diagnostics.contains("stub/stub-alt"));
    assert!(diagnostics.contains("requested capability"));

    let _ = shutdown_tx.send(());
    server.await??;
    Ok(())
}
```

Rule: the smoke must verify the shipped operator-facing contract, not private implementation details. Assert rendered provider status, models, switch results, operator error category, and diagnostics output instead of raw internal structs.

**Step 2: Add the dedicated v0.3.2 provider profile helper**

In the same test file, add:

```rust
fn write_v0_3_2_provider_profile(
    layout: &zen_agent_core::LocalProfileLayout,
    addr: SocketAddr,
) -> Result<()> {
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
        "supports_streaming":true,
        "tool_calls_unsupported_reason":null,
        "streaming_unsupported_reason":null
      }},
      {{
        "model":"stub-alt",
        "display_name":"Stub Alt",
        "max_context_units":4000,
        "supports_tools":false,
        "supports_streaming":true,
        "tool_calls_unsupported_reason":"model_unsupported",
        "streaming_unsupported_reason":null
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

**Step 3: Run the focused release smoke and verify failure or gaps**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke v0_3_2_release_validation_freezes_provider_contract -q
```

Expected: FAIL if the current release smoke does not yet freeze all required `v0.3.2` provider evidence. If it passes immediately, keep it as the official `M5` release smoke.

**Step 4: Make the minimal smoke-support adjustments**

Only fix evidence gaps required by the smoke:

- export or reuse existing CLI helpers if the path is already implemented
- adjust formatter assertions to the shipped labels if the user-visible semantics already exist
- keep runtime, proto, and provider-control behavior unchanged

Do not add new provider features during `M5`.

**Step 5: Run release smoke**

Run:

```bash
cargo test -p zen-agent-service --test release_closure_smoke -q
```

Expected: PASS.

**Step 6: Commit**

```bash
git add bins/zen-agent-service/tests/release_closure_smoke.rs
git commit -m "test: freeze v0.3.2 provider release contract"
```

## Task 2: Create The V0.3.2 Release Closure Document

**Files:**

- Create: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`
- Modify: `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`

**Step 1: Create the release closure skeleton**

Create `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`:

```markdown
# Zen Agent v0.3.2 Release Closure

## Purpose

本文档冻结 `zen-agent v0.3.2` 的 provider contract、operator evidence、残余限制和发布验证边界。

## Closed Provider Contract

`v0.3.2` 发布前必须满足：

- provider capability taxonomy 在 provider status、model list、runtime event、diagnostics 和 CLI/TUI 展示中命名一致
- active provider / active model / max context / tool-calls / streaming metadata 保持 service-owned 一致来源
- provider runtime error 被归一化为稳定的 category、message、operator note 和 gRPC status mapping
- invalid profile、missing active model、duplicate model id、broken capability metadata 会在启动期或切换期尽早暴露
- `GetProviderStatus` / `ListModels` / `SwitchModel` 继续是唯一 provider control-plane 主路径
- CLI/TUI 只消费 service-owned provider facts，不拥有 provider/model local truth
- `cargo test -q` 全 workspace 通过
```

**Step 2: Add operator evidence and rollback boundary**

Add:

```markdown
## Operator Evidence

发布证据至少应包含：

- `zen-agent-cli provider-status` 可见 active provider/model 和 capability metadata
- `zen-agent-cli models` 可见 configured model set、unsupported reasons 和 max context metadata
- `zen-agent-cli switch-model <model>` 可验证 service-owned model switching
- `zen-agent-cli inspect-session <session-id>` 可见 `provider_error:`、`active_provider:`、`active_model:` 和 normalized provider diagnostics
- release closure smoke、provider profile smoke、service config smoke、CLI smoke、TUI smoke、proto smoke、diagnostics runtime smoke 通过

## Rollback Boundary

- 回滚 `v0.3.2` docs 不应删除已成立的 provider capability、provider error 和 config validation contract 记录。
- 如果 `v0.3.2` provider release smoke 失败，应先回退到 `v0.3` 已冻结的 provider status / switch / diagnostics baseline。
- 不允许通过让 CLI/TUI 直连 provider、读取 SQLite 或本地重算 provider metadata 来绕过 release gate。
```

**Step 3: Record residual limitations**

Add:

```markdown
## Residual Limitations

- `v0.3.2` 仍然不是 full provider router、fallback matrix、multi-provider orchestration 或 setup wizard。
- provider profile 仍是最小 local profile abstraction，不包含 OAuth、组织策略或 centralized credential flow。
- current release closure 只冻结最小 provider layer 的稳定性，不扩展 provider surface。
```

**Step 4: Link the closure doc from roadmap and design**

In `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`, add the closure doc under `Related Documents`.

In `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`, under the `v0.3.2` subsection in `Post-Release Deepening Path`, add one sentence noting that `v0.3.2` release closure freezes the provider contract boundary in `2026-05-08-zen-agent-v0.3.2-release-closure.md`.

**Step 5: Review the architecture backlinks**

Run:

```bash
rg -n "v0.3.2 release closure|Closed Provider Contract|Operator Evidence|Residual Limitations" docs/architecture/v0.3
```

Expected: the new closure doc exists and roadmap/design backlinks resolve to it.

**Step 6: Commit**

```bash
git add docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md
git commit -m "docs: freeze v0.3.2 provider release closure"
```

## Task 3: Update Operator Guide And Known Limitations For V0.3.2

**Files:**

- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`
- Modify: `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`

**Step 1: Extend the operator guide with v0.3.2 provider facts**

In `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md`, add a short `v0.3.2 provider contract` note under `Provider Profile And Model Switching`:

```markdown
`v0.3.2` 冻结了以下 provider contract：

- active model 必须落在显式 configured model set 中
- explicit model entry 的 unsupported reason 必须与 capability state 一致
- `provider_error:` 诊断使用统一的 category / provider / model / message / operator note 形态
- invalid provider/profile metadata 会在启动期或 switch path 尽早失败，而不是静默合成错误状态
```

**Step 2: Add concrete operator validation commands**

Add these examples to the same section:

```bash
zen-agent-cli provider-status
zen-agent-cli models
zen-agent-cli switch-model stub-alt
zen-agent-cli inspect-session <session-id>
```

Add one explanatory note:

```markdown
如果切换到 capability 不支持的 model，operator 应在 `inspect-session` 中看到 `provider_error:`、active provider/model 和对应的 unsupported note，而不是由 CLI/TUI 本地推断。
```

**Step 3: Extend known limitations with v0.3.2 boundaries**

In `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`, add:

```markdown
- `v0.3.2` 只冻结 provider contract hardening：capability taxonomy、metadata consistency、normalized provider errors 和 config/model validation；它不扩 provider surface。
- unsupported capability、provider error 和 model validation diagnostics 仍然来源于 service-owned runtime facts；CLI/TUI 不持有 provider state truth。
- 显式 configured model set 现在必须自洽；如果 profile 仍依赖旧的静默 active-model synthesis 语义，需要先更新 `.zen-agent/service.json`。
```

**Step 4: Review the operations docs**

Run:

```bash
rg -n "v0.3.2|provider_error|configured model set|unsupported reason|provider contract" docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
```

Expected: the operator guide and known limitations now explicitly describe the shipped `v0.3.2` provider contract and residual limits.

**Step 5: Commit**

```bash
git add docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md
git commit -m "docs: record v0.3.2 provider contract guidance"
```

## Task 4: Add M5 Backlink And Release Evidence To The Roadmap

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`

**Step 1: Add the M5 implementation plan link**

Under `### V0.3.2-M5：v0.3.2 release closure`, add:

```markdown
**实施计划：**

- [2026-05-08-v0-3-2-m5-release-closure-and-provider-contract-freeze-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.3/2026-05-08-v0-3-2-m5-release-closure-and-provider-contract-freeze-implementation-plan.md)
```

**Step 2: Add a closure evidence block after implementation**

After the `验收证据` block, add:

```markdown
**收口证据：**

- [2026-05-08-zen-agent-v0.3.2-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md)
- `docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md` 已记录 `v0.3.2` provider contract operator workflow
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md` 已记录 `v0.3.2` residual limitations
```

Only add the evidence block after the corresponding docs and tests have actually landed.

**Step 3: Review roadmap consistency**

Run:

```bash
rg -n "V0.3.2-M5|release closure|implementation-plan|收口证据|cargo test -q" docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
```

Expected: the roadmap now contains the M5 plan backlink and release evidence note without contradicting the existing M1-M4 narrative.

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "docs: link v0.3.2 m5 release plan"
```

## Task 5: Final V0.3.2 Release Verification

**Files:**

- Modify: `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`
- Modify: `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md`

**Step 1: Run focused v0.3.2 provider regression evidence**

Run:

```bash
cargo test -p zen-agent-service --test service_config_smoke -q
cargo test -p zen-agent-service --test provider_profile_smoke -q
cargo test -p zen-agent-service --test release_closure_smoke -q
cargo test -p zen-agent-cli --test cli_smoke -q
cargo test -p zen-agent-tui --test tui_smoke -q
cargo test -p zen-agent-app --test diagnostics_runtime_smoke -q
cargo test -p zen-agent-proto --test proto_smoke -q
```

Expected: PASS.

**Step 2: Run the workspace release gate**

Run:

```bash
cargo test -q
```

Expected: PASS.

**Step 3: Record dated verification evidence**

In `docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md`, add:

```markdown
## Verification Status

2026-05-08 release verification passed:

- focused v0.3.2 provider tests passed: `service_config_smoke`, `provider_profile_smoke`, `release_closure_smoke`, `cli_smoke`, `tui_smoke`, `diagnostics_runtime_smoke`, `proto_smoke`
- `cargo test -q` passed for the full workspace
- residual limitations remain documented in `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
```

Mirror a short evidence summary under the `V0.3.2-M5` section in the roadmap.

**Step 4: Commit**

```bash
git add docs/architecture/v0.3/2026-05-08-zen-agent-v0.3.2-release-closure.md docs/architecture/v0.3/2026-05-07-zen-agent-v0.3.2-development-milestones.md
git commit -m "chore: close v0.3.2 release gate"
```

## Acceptance Criteria

- A dedicated `v0.3.2` release closure document exists and freezes the provider contract, operator evidence, rollback boundary, residual limitations, and verification status.
- Release smoke explicitly freezes the `v0.3.2` operator-facing provider contract: provider status, model list, model switch, unsupported capability diagnostics, and provider/profile error classification.
- The `v0.3` operator guide and known limitations explicitly describe the shipped `v0.3.2` provider contract and what remains out of scope.
- The `v0.3.2` roadmap contains the `M5` implementation-plan backlink and closure evidence note.
- Focused `M1-M4` provider regression tests and `cargo test -q` pass before `M5` is marked closed.

