# Zen Agent Hermes Compatibility Matrix

## 目的

为 `v0.3` 提供一份面向 operator/release 的兼容矩阵，明确 Hermes 旧入口在当前 Rust surface 中的保留、替代、局部替代和退休状态。

`zen-agent v0.3` intentionally does not claim Hermes v0.3 parity. The release keeps only the personal local runtime subset: streaming, interactive local control, context recovery, minimal provider switching, and approval safety.

| Legacy Surface | Rust Replacement | v0.3 Status | Operator Action | Evidence |
|------|------|------|------|------|
| `tool:echo` | `tool:native.echo` / `tool:legacy.echo` | Retired | 更新 prompts/tests，不再依赖隐式 alias | `crates/zen-agent-adapters/src/tools/registry.rs` |
| `tool:legacy.echo` | explicit compatibility bridge | Retained compat | 仅在 native path 不适用时使用，且要求 approval | `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs` |
| workspace file read | `native.fs.read` | Supported baseline | Approval-free read-only workspace access; boundary checked | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| workspace file write | `native.fs.write` | Supported baseline | Approval required; workspace boundary checked | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| workspace file list | `native.fs.list` | Supported read-only baseline in v0.6.0 | Use bounded workspace-relative listing; no mutation | `crates/zen-agent-adapters/tests/native_filesystem_tools_smoke.rs` |
| workspace file glob | `native.fs.glob` | Supported read-only baseline in v0.6.0 | Use bounded workspace-relative glob matching; no mutation | `crates/zen-agent-adapters/tests/native_filesystem_tools_smoke.rs` |
| workspace text grep | `native.fs.grep` | Supported read-only baseline in v0.6.0 | Use literal bounded grep with `filesystem_grep_summary`; no regex or mutation | `crates/zen-agent-adapters/tests/native_filesystem_tools_smoke.rs` |
| terminal command | `native.shell.run` | Supported baseline | Approval required; bounded non-interactive shell from workspace root | `crates/zen-agent-adapters/src/tools/native_tool_executor.rs` |
| dry-run readiness | `DiagnosticsControl.GetReadiness` + `zen readiness` | Narrow local replacement in v0.6.1 | Use service-owned readiness snapshots before executing prompts/tools; no model or tool execution | `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `bins/zen-agent-cli/tests/cli_smoke.rs` |
| operator JSON readiness | `zen readiness --json` | Supported operator surface in v0.6.1 | Script against bounded service-owned readiness JSON; ignore unknown future fields | `bins/zen-agent-cli/tests/cli_smoke.rs` |
| shell/path readiness hardening | readiness shell/path checks + native executor classifiers | Supported hardening in v0.6.1 | Preview shell/path risk; do not treat preview as execution approval | `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`; `crates/zen-agent-adapters/tests/native_filesystem_tools_smoke.rs` |
| unified streaming | service-owned `WatchSessionEvents` + `AssistantDelta` runtime events | Narrow replacement | Clients consume gRPC event stream with cursor; no direct provider subscription | `crates/zen-agent-domain/src/runtime_event.rs` |
| interactive CLI/TUI | `zen-agent-cli` streaming/watch/model/approval commands + `zen-agent-tui` chat control surface | Narrow replacement | Use thin control-plane clients; service owns runtime truth | `bins/zen-agent-cli/tests/cli_smoke.rs` |
| provider router | minimal `ProviderControl` profile/model switching | Narrow replacement | Use `models`, `provider-status`, `switch-model`; no full router/fallback matrix | `bins/zen-agent-service/tests/provider_profile_smoke.rs` |
| memory improvements | local context pressure, memory, compression, recovery diagnostics | Narrow replacement | Inspect session diagnostics; no external memory provider | `crates/zen-agent-app/tests/compression_recovery_smoke.rs` |
| long-session compression layering | service-owned microcompact + session memory checkpoint + compaction checkpoint evidence | Narrow local replacement in v0.6.1.5 | Inspect readiness/diagnostics checkpoint evidence; do not treat summaries as source-of-truth replacement | `crates/zen-agent-app/tests/compression_recovery_smoke.rs`; `docs/operations/2026-05-21-zen-agent-v0.6.1.5-m2-microcompact-session-checkpoint-notes.md` |
| prompt-too-long retry evidence | service-owned `reactive_retry_compaction` + diagnostics retry fields | Narrow local replacement in v0.6.1.5 | Inspect retry state and checkpoint linkage; no client-side retry truth reconstruction | `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `bins/zen-agent-service/tests/grpc_smoke.rs`; `docs/operations/2026-05-21-zen-agent-v0.6.1.5-m3-reactive-retry-operator-surface-notes.md` |
| MCP stdio read-only tool source pilot | normalized MCP registry + bounded resource/tool invoke audit | Narrow local pilot in v0.6.2 | Use service-owned MCP config/readiness/diagnostics; do not claim broad MCP/Hermes parity | `crates/zen-agent-app/tests/mcp_resource_runtime_smoke.rs`; `crates/zen-agent-adapters/tests/mcp_tool_executor_smoke.rs`; `docs/operations/2026-05-21-zen-agent-v0.6.2-operator-guide.md` |
| MCP + local skills readiness closure | service-owned MCP stdio hardening + skill package/lifecycle readiness evidence | Narrow local governance closure in v0.6.5 | Use MCP readiness/diagnostics and skills readiness/lifecycle evidence; do not treat this as MCP HTTP/SSE, OAuth, marketplace, plugin tool, skill executable, or write/patch/git parity | `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `crates/zen-agent-app/tests/mcp_resource_runtime_smoke.rs`; `crates/zen-agent-app/tests/skill_package_management_smoke.rs`; `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs`; `docs/architecture/v0.6/v0.6.5/2026-05-23-zen-agent-v0.6.5-release-closure.md` |
| local plugin and skill executable pilot | service-owned executable source readiness, local plugin/skill manifest snapshots, composite registry projection, approval/sandbox/budget-governed execution, and bounded latest execution evidence | Narrow local executable tool pilot in v0.6.6 | Use executable source readiness and diagnostics to inspect local plugin/skill executable tools; do not treat this as remote marketplace, OAuth, MCP HTTP/SSE, write/patch/git, hook execution, subagent, browser, voice, image, or vision parity | `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`; `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`; `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`; `crates/zen-agent-app/tests/diagnostics_runtime_smoke.rs`; `docs/architecture/v0.6/v0.6.6/2026-05-24-zen-agent-v0.6.6-release-closure.md` |
| previewed coder mutation baseline | `native.fs.edit`, `native.fs.patch`, readonly `native.git.status/log/diff/show`, approval preview, workspace path safety, rollback hints, and bounded output summaries | Narrow local coder mutation baseline in v0.6.7 | Use edit/patch only through approval and use readonly Git only for local context; do not treat this as Git commit/push/reset, remote SCM/PR, automatic rollback, package manager mutation, AST-aware refactor, arbitrary shell repair, subagent, browser, voice, image, or vision parity | `crates/zen-agent-adapters/tests/native_coder_tools_smoke.rs`; `crates/zen-agent-adapters/tests/native_git_tools_smoke.rs`; `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`; `crates/zen-agent-app/tests/tool_turn_loop_smoke.rs`; `docs/architecture/v0.6/v0.6.7/2026-05-25-zen-agent-v0.6.7-release-closure.md` |
| smart approvals | local approval safety context + remembered approvals | Narrow replacement | Inspect approval safety, approve/deny, optionally remember/revoke local pattern | `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs` |
| persistent shell | local non-interactive `native.shell.run` with approval and env redaction | Partial local replacement | No persistent shell backend, SSH, Docker, Modal, or Daytona | `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs` |
| local skills hub / dynamic skill registry | `.zen-agent/skills` + `<workspace>/skills` prompt-context descriptors | Narrow replacement | 只支持 filesystem-backed discovery 和 `prompt --skill` 注入；不支持 marketplace/sync | `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog.rs` |
| continuous learning | terminal task experience records + diagnostics | Narrow local replacement in v0.4 | Inspect `latest_experience_*`; do not treat transcript as learning truth | `crates/zen-agent-app/tests/learning_projection_smoke.rs` |
| user profile | service-owned profile facts | Narrow local replacement in v0.4 | Use `profile list/inspect/explain/disable/reset`; do not edit SQLite directly | `crates/zen-agent-app/tests/profile_projection_smoke.rs` |
| skill candidate generation | service-owned review queue | Narrow local replacement in v0.4 | Review candidates through gRPC/CLI/TUI; acceptance is not activation | `crates/zen-agent-app/tests/skill_candidate_pipeline_smoke.rs` |
| dynamic skill lifecycle | versioned skill lifecycle registry | Narrow local replacement in v0.4 | Import accepted candidates, then explicitly activate/disable/rollback versions | `crates/zen-agent-app/tests/skill_lifecycle_smoke.rs` |
| multi-platform assistant | Feishu/Email multi-channel ingress, thread binding, and delivery diagnostics | Narrow local replacement in v0.5 | Use service-owned channel controls; do not claim broad Hermes connector parity | `crates/zen-agent-app/tests/channel_ingress_smoke.rs` |
| active task stewardship | explicit goal/follow-up/watch-trigger substrate | Narrow local replacement in v0.5 | Use service-owned stewardship controls; no unbounded autonomous scheduler | `crates/zen-agent-app/tests/stewardship_smoke.rs` |
| safe autonomy contract | autonomy level + delegation scope + revocation + audit trail | Narrow local replacement in v0.5 | Use bounded delegation and audit-backed action checks; do not claim unrestricted autonomy | `crates/zen-agent-app/tests/autonomy_policy_smoke.rs` |
| `cli.py` | `zen-agent-cli` | Replaced | 使用 profile-aware CLI commands | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `ui-tui/` | `zen-agent-tui` | Replaced | 使用 Rust TUI 连接 gRPC service | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `tui_gateway/` | `zen-agent-service` + gRPC | Replaced | 不再通过 Python bridge 路由 TUI 请求 | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `hermes_state.py` | `zen-agent-adapters/sqlite` runtime stores | Replaced | 把 SQLite runtime stores 视为真相源 | `docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md` |
| `gateway/` | `gateway.loopback` + `SubmitGatewayPrompt` | Supported baseline | 外围 adapter 必须通过 control-plane ingress 提交 | `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md` |
| `plugins/` | extension catalog + plugin RPC consumption | Supported baseline | 仅消费已支持 RPC，保持 control-plane 边界 | `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md` |

## 迁移说明

- 首选工具路径：`tool:native.echo {"text":"..."}`
- 临时兼容桥：`tool:legacy.echo ...`
- 已退休入口：`tool:echo`
- local skills 不是 Hermes marketplace parity，只是本地 prompt-context descriptor contract
- filesystem skills remain static descriptors; the v0.4 skill lifecycle registry is service-owned runtime state
- accepted skill candidate is not active skill behavior; explicit lifecycle activation is still required
- `v0.3` 只声明 personal local runtime subset，不声明 Hermes v0.3 parity
- `v0.4` 只声明 local learning runtime subset，不声明 Hermes parity 或 multi-platform assistant parity
- `v0.5` 只声明 bounded multi-channel ingress、active stewardship 和 safe autonomy baseline，不声明 browser/voice/ACP/MCP 或 unrestricted autonomy parity
- `v0.6.0` adds read-only filesystem list/glob/grep and backend-aware dispatch. No Hermes parity claim is made.
- `v0.6.0` does not support `native.fs.edit`, `native.fs.patch`, `native.git.*`, MCP tools, plugin tools, or skill executable tools.
- `v0.6.1` adds dry-run readiness, operator JSON readiness, and shell/path hardening. No Hermes parity claim is made.
- `v0.6.1` does not support MCP, credential pool, plugin-provided tools, executable skill tools, write/patch/git mutation, or long-session microcompact.
- `v0.6.1.5` adds long-session compression layering, checkpoint evidence, and bounded prompt-too-long retry evidence. No Hermes parity claim is made.
- `v0.6.1.5` does not support MCP, credential pool, provider profile workflow, plugin-provided tools, executable skill tools, write/patch/git mutation, hooks, subagents, browser, voice, image, or vision tools.
- `v0.6.2` adds MCP stdio read-only tool source pilot with service-owned config, readiness, registry normalization, and diagnostics. No Hermes parity claim is made.
- `v0.6.2` does not support MCP HTTP/SSE, OAuth, credential pool, remote marketplace, provider profile workflow, plugin-provided tools, executable skill tools, mutating MCP tools, write/patch/git mutation, hooks, subagents, browser, voice, image, or vision tools.
- `v0.6.3` adds a credential/profile/trust baseline with service-owned credential metadata, provider profiles, and external source trust snapshots. No Hermes parity claim is made.
- `v0.6.3` does not support no OAuth parity claims, MCP HTTP/SSE, remote marketplace, no plugin tool parity claims, provider/channel expansion, provider credential live validation, or write/patch/git mutation.
- `v0.6.4` adds a hook lifecycle governance baseline with typed hook vocabulary, service-owned hook registry, side-effect-free readiness, diagnostics, and audit-only observation. No Hermes parity claim is made.
- `v0.6.4` does not support no hook execution parity, no plugin tool parity, no write/patch/git parity, OAuth, MCP HTTP/SSE, remote marketplace, provider/channel expansion, provider or credential live validation, or subagent execution.
- `v0.6.5` adds MCP stdio hardening and local skills readiness/lifecycle closure. No Hermes parity claim is made.
- `v0.6.5` does not support no MCP HTTP/SSE, no OAuth, no remote marketplace, no plugin tools, no skill executable tools, no write/patch/git, no provider/channel expansion, no hook execution, or no subagent execution.
- `v0.6.6` adds a local plugin and skill executable tool pilot with service-owned readiness, registry projection, bounded execution evidence, and thin-client operator surfaces. No Hermes parity claim is made.
- `v0.6.6` does not support no remote marketplace, no OAuth, no MCP HTTP/SSE, no write/patch/git, no hook execution, no persistent plugin daemon runtime, no arbitrary script execution, no provider/channel expansion, no subagent execution, and no browser/computer/voice/image/vision tools.
- `v0.6.7` adds a previewed coder mutation baseline with `native.fs.edit`, `native.fs.patch`, readonly `native.git.status/log/diff/show`, approval preview, rollback hints, and bounded operator evidence. No Hermes parity claim is made.
- `v0.6.7` does not support no mutating Git, no remote SCM/PR, no automatic rollback, no package manager mutation, no AST-aware refactor, no arbitrary shell repair, no provider/channel expansion, no subagent execution, and no browser/computer/voice/image/vision tools.
- `v0.7.0` adds local tools ecosystem productization with local ecosystem snapshot, skill authoring diagnostics, stdio MCP operator workflow, executable source lifecycle evidence, and thin service-owned client surfaces. no Hermes/OpenHarness parity is claimed.
- `v0.7.0` does not support no MCP HTTP/SSE, no MCP OAuth, no remote marketplace, no subagent, no scheduler, no browser/computer, no provider/channel expansion, no automatic rollback, no package manager mutation, no AST-aware refactor, and no arbitrary shell repair.
- `v0.7.1` adds MCP HTTP/SSE transport expansion with transport-aware config, explicit HTTP/SSE check evidence, catalog normalization, visible-tool filtering, and thin service-owned client rendering. no Hermes/OpenHarness parity is claimed.
- `v0.7.1` does not support no MCP OAuth, no remote marketplace/registry/install, no automatic endpoint discovery, no subagent, no scheduler, no browser/computer, no provider/channel expansion, no automatic rollback, no package manager mutation, no AST-aware refactor, and no arbitrary shell repair.
- No Hermes parity claim is made for `v0.6.1`.
- 允许进入 `v0.3` 发布回归的兼容项仅限显式、可审计、已文档化的条目
