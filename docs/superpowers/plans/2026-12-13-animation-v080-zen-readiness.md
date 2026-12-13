# Animation-Agent v0.8.0 — Zen 侧就绪 Implementation Plan (v0.29.0)

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **建议版本号：`v0.29.0`（animation 集成就绪线）。** 当前 `Cargo.toml` 为 `0.26.0-rc.1`，`docs/plans/` 已推进到 `v0.28.2`；`v0.29.0` 是下一个未占用的功能线，最终版本号由发行流程确定。本计划不修改版本号文件。

**Goal:** 让 Zen 能可信地接入 animation-agent v0.8.0 的 M1（只读 CLI 的无凭据子集）与 M4（HTTP MCP 只读）阶段：MCP 只读判定正确、CLI 结构化结果不被摘要吞掉、兼容记录可导出、运维文档齐全。真实 BFF、凭据注入与 `anim doctor` 联调不在本期，随 v0.30.0 的 FixedProgram 契约交付。

**Architecture:** 不改动通用进程执行与 MCP 授权模型。三处收敛：MCP `readOnlyHint` 从布尔改为可区分「缺失 / 显式 false」；shell 输出压缩器识别 `animation.cli.result/v1` 并保留关键字段；MCP 目录增加规范摘要并通过既有 inspect 输出。CLI 仍走 `native.shell.run` + skill；因其环境为空，本期 M1 只验收无凭据本地只读冒烟，固定程序适配器与真实环境注入留到 v0.30.0（[FixedProgram 设计](../specs/2026-12-13-v0.30-fixed-program-cli-contract-design.md)）。

**Tech Stack:** Rust / Cargo、Tokio、SQLx / SQLite、Tonic / Protobuf、Clap、现有沙箱与审批链路、离线测试夹具。

**依据:** [Animation-Agent v0.8.0 集成设计](E:/taiyi-soft/tyagent-os/animation-agent/docs/v0.8/architecture/v0.8.0/2026-12-13-animation-agent-v0-8-0-zen-agent-integration-design.zh-CN.md)

## Global Constraints

- 不新增 MCP 写能力；HTTP/SSE 写工具继续不可见。
- `readOnlyHint` 缺失与显式 `false` 必须有不同语义；`operator_attest_read_only` 只能覆盖「缺失」。
- shell 输出的结构化 envelope 必须在压缩/摘要前保留；不得记录 secret、完整凭据或宿主绝对敏感路径。
- 兼容摘要不得包含工具输出、凭据或配置正文；只包含版本、digest、计数。
- 所有新字段对旧配置与旧快照向后兼容（`#[serde(default)]` 或 proto 可选字段）。
- 每任务先 RED 后 GREEN，单独提交本任务路径（`git add -- <paths>`，禁止 `git add -A`）。

## 不在 v0.29.0（明确后置）

1. **固定程序 CLI 适配器**（P0-1 的完整形态）：需要新的 closed-process 契约、argv 语法与 tool surface，先做设计评审，目标 v0.30.0（设计见 [FixedProgram 设计](../specs/2026-12-13-v0.30-fixed-program-cli-contract-design.md)）。v0.29.0 用 `native.shell.run` + skill 只跑**无凭据本地只读冒烟**；`native.shell.run` 的环境为空，`anim` 所需的配置目录、endpoint 与 token 无法安全注入，因此真实 BFF/凭据联调与 `anim doctor` 验收同样后置到 v0.30.0，v0.29.0 不得宣称完成真实 M1。每次调用一次人工批准的限制在文档中写明。
2. 团队版逐用户 MCP 委托、MCP 写工具幂等、lost-response 恢复：animation v0.8.0 已声明后置。
3. 图像/多模态 MCP 结果：按 animation 设计走媒体评估回退，不在本期。

## File Structure

| 层 | 文件 | 职责 |
| --- | --- | --- |
| 端口 | `crates/zen-agent-ports/src/mcp_client.rs` | `McpToolDescriptor` 增加 hint 原值 |
| 协议 | `crates/zen-agent-adapters/src/mcp_protocol.rs` | 解析 `annotations.readOnlyHint` 三态 |
| 快照 | `crates/zen-agent-domain/src/mcp.rs`、`crates/zen-agent-app/src/mcp/catalog_snapshot.rs` | 持久化 hint 原值、计算目录摘要 |
| 投影 | `crates/zen-agent-app/src/mcp/catalog_projection.rs` | attest 收紧、来源标签 |
| 压缩 | `crates/zen-agent-adapters/src/tools/output_compactor.rs` | animation envelope 保留 |
| 运维 | `crates/zen-agent-app/src/mcp/operator.rs`、`.../services/extensions/mcp_operator.rs` | `catalog_digest` 投影 |
| 协议/客户端 | `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`、`crates/zen-agent-client/src/{snapshots.rs,mapping.rs}`、`bins/zen-agent-service/src/grpc/ecosystem_event_mappers.rs` | 字段贯通 |
| CLI | `bins/zen-agent-cli/src/output/mod.rs` | inspect 输出 |
| 文档 | `docs/operations/` | MCP 本地 HTTP、审批信任、skill 安装 |

---

## Milestone M1：MCP 只读判定正确性

### Task 1: `readOnlyHint` 三态贯通

**Files:**
- Modify: `crates/zen-agent-ports/src/mcp_client.rs`
- Modify: `crates/zen-agent-adapters/src/mcp_protocol.rs`
- Modify: `crates/zen-agent-domain/src/mcp.rs`（`McpCatalogSanitizedToolDescriptor`）
- Modify: `crates/zen-agent-app/src/mcp/catalog_snapshot.rs`
- Modify: `crates/zen-agent-app/src/mcp/catalog_projection.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`
- Modify: `crates/zen-agent-app/src/app/sandbox_process_bridge.rs`
- Test: `crates/zen-agent-adapters/tests/mcp_protocol_smoke.rs`、`crates/zen-agent-adapters/tests/mcp_catalog_smoke.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `McpToolDescriptor { read_only: bool, read_only_hint: Option<bool>, .. }`
  - `McpCatalogSanitizedToolDescriptor { read_only: bool, read_only_hint: Option<bool>, .. }`（serde default）
  - 语义：`read_only_hint = None` 表示远端未声明；`Some(false)` 表示远端显式声明有副作用

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-adapters/tests/mcp_protocol_smoke.rs` 追加：

```rust
#[test]
fn mcp_tools_list_distinguishes_missing_and_explicit_write_hints() -> anyhow::Result<()> {
    use zen_agent_adapters::map_mcp_tools_list_result_for_test;
    let tools = map_mcp_tools_list_result_for_test(serde_json::json!({
        "tools": [
            {"name":"missing_hint","description":"x","inputSchema":{"type":"object"}},
            {"name":"explicit_write","description":"x","inputSchema":{"type":"object"},
             "annotations":{"readOnlyHint":false}},
            {"name":"read","description":"x","inputSchema":{"type":"object"},
             "annotations":{"readOnlyHint":true}}
        ]
    }))?;
    assert_eq!(tools[0].read_only_hint, None);
    assert!(!tools[0].read_only);
    assert_eq!(tools[1].read_only_hint, Some(false));
    assert!(!tools[1].read_only);
    assert_eq!(tools[2].read_only_hint, Some(true));
    assert!(tools[2].read_only);
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test mcp_protocol_smoke mcp_tools_list_distinguishes_missing_and_explicit_write_hints`
Expected: FAIL，字段 `read_only_hint` 不存在。

- [ ] **Step 3: 扩展端口与协议解析**

`crates/zen-agent-ports/src/mcp_client.rs`：

```rust
pub struct McpToolDescriptor {
    pub name: String,
    pub description: String,
    pub input_schema_json: String,
    /// 有效只读（`read_only_hint.unwrap_or(false)`），保持既有消费方语义。
    pub read_only: bool,
    /// 远端声明原值：None=未声明，Some(false)=显式有副作用。
    pub read_only_hint: Option<bool>,
}
```

`crates/zen-agent-adapters/src/mcp_protocol.rs` 的 `map_mcp_tools_list_result_for_test` 内：

```rust
            let annotations = tool.get("annotations");
            if let Some(annotations) = annotations {
                ensure!(
                    annotations.is_object(),
                    "mcp.operator.transport.protocol_invalid"
                );
            }
            let read_only_hint = match annotations.and_then(|value| value.get("readOnlyHint")) {
                None => None,
                Some(value) => Some(
                    value
                        .as_bool()
                        .ok_or_else(|| anyhow!("mcp.operator.transport.protocol_invalid"))?,
                ),
            };
            let read_only = read_only_hint.unwrap_or(false);
            Ok(McpToolDescriptor {
                name: required_catalog_string(tool, "name")?,
                description: optional_catalog_string(tool, "description")?.unwrap_or_default(),
                input_schema_json: schema.to_string(),
                read_only,
                read_only_hint,
            })
```

- [ ] **Step 4: 刷新所有 `McpToolDescriptor` 字面量**

对以下文件中的每个 `McpToolDescriptor { .. }` 字面量，在 `read_only` 后补一行：

```rust
                read_only_hint: None,
```

文件：
- `crates/zen-agent-adapters/src/mcp_catalog.rs`
- `crates/zen-agent-adapters/tests/{mcp_catalog_smoke.rs,mcp_tool_executor_smoke.rs,mcp_protocol_smoke.rs,mcp_external_contract.rs,mobile_bindings.rs,mcp_stdio_smoke.rs,mcp_http_smoke.rs,mcp_sse_smoke.rs}`
- `crates/zen-agent-app/src/mcp/{catalog_projection.rs,catalog_snapshot.rs}`
- `crates/zen-agent-app/src/app/sandbox_process_bridge.rs`（`ready_mcp_stdio_tools` 构造处）
- `crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`（`descriptors.retain` 后重置处）
- `crates/zen-agent-app/src/app/test_support/mcp.rs`
- `crates/zen-agent-app/tests/{mcp_operator_workflow_smoke.rs,mcp_authorization_workflow_smoke.rs,diagnostics_runtime_smoke.rs}`
- `crates/zen-agent-ports/tests/{mcp_client_port_smoke.rs,mcp_operator_ports_smoke.rs}`

编译错误会逐项指出遗漏；以 `cargo check -p zen-agent-app` 为准。

- [ ] **Step 5: 持久化 hint 原值**

`crates/zen-agent-domain/src/mcp.rs` 的 `McpCatalogSanitizedToolDescriptor` 追加：

```rust
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only_hint: Option<bool>,
```

`crates/zen-agent-app/src/mcp/catalog_snapshot.rs` 的 `sanitize_tool_descriptor` 返回：

```rust
    Some(McpCatalogSanitizedToolDescriptor {
        name: name.to_owned(),
        description,
        input_schema_json,
        read_only: tool.read_only,
        read_only_hint: tool.read_only_hint,
    })
```

`catalog_projection.rs` 构造 `McpToolDescriptor` 时透传 `tool.read_only_hint`。

- [ ] **Step 6: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test mcp_protocol_smoke --test mcp_catalog_smoke`
Expected: PASS。

- [ ] **Step 7: 提交**

```bash
git add -- crates/zen-agent-ports/src/mcp_client.rs crates/zen-agent-adapters/src/mcp_protocol.rs crates/zen-agent-adapters/src/mcp_catalog.rs crates/zen-agent-domain/src/mcp.rs crates/zen-agent-app/src/mcp crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs crates/zen-agent-app/src/app/sandbox_process_bridge.rs crates/zen-agent-app/src/app/test_support/mcp.rs crates/zen-agent-adapters/tests crates/zen-agent-app/tests crates/zen-agent-ports/tests
git commit -m "feat(mcp): distinguish missing and explicit read-only hints"
```

### Task 2: attest 只覆盖缺失 hint，并修正来源标签

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/catalog_projection.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`
- Modify: `crates/zen-agent-app/src/app/sandbox_process_bridge.rs`
- Test: `catalog_projection.rs` 的 `#[cfg(test)] mod tests`

**Interfaces:**
- Consumes: Task 1 的 `read_only_hint`
- Produces:
  - `effective_read_only = tool.read_only || (config.operator_attest_read_only && tool.read_only_hint.is_none())`
  - 两条 stdio 会话投影路径同样只对缺失 hint 应用 attest
  - `read_only_source` 新增取值 `remote_explicit_write`

- [ ] **Step 1: 写失败测试**

在 `catalog_projection.rs` 测试模块追加：

```rust
    #[test]
    fn attest_never_overrides_an_explicit_write_hint() {
        let mut config = base_config("animation");
        config.transport = "http".to_owned();
        config.operator_attest_read_only = true;
        config.allowed_tool_names = vec!["animation_run_show".to_owned()];
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "animation_run_show".to_owned(),
                description: "run".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: Some(false),
            }],
            Some("trusted"),
        )
        .expect("project");
        assert!(tools.is_empty());
        assert_eq!(
            read_only_source_label(&config, &[
                zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                    name: "animation_run_show".to_owned(),
                    description: "run".to_owned(),
                    input_schema_json: r#"{"type":"object"}"#.to_owned(),
                    read_only: false,
                    read_only_hint: Some(false),
                }
            ]),
            "remote_explicit_write"
        );
    }

    #[test]
    fn attest_still_covers_a_missing_hint() {
        let mut config = base_config("animation");
        config.operator_attest_read_only = true;
        config.allowed_tool_names = vec!["animation_project_inspect".to_owned()];
        let tools = project_snapshot_tools_for_config(
            &config,
            &[zen_agent_domain::McpCatalogSanitizedToolDescriptor {
                name: "animation_project_inspect".to_owned(),
                description: "project".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
                read_only_hint: None,
            }],
            Some("trusted"),
        )
        .expect("project");
        assert_eq!(tools.len(), 1);
        assert_eq!(tools[0].permission_level, ToolPermissionLevel::Read);
    }
```

测试辅助结构体补上 `read_only_hint: None`，并把既有 `sanitized_tool` 构造器改为：

```rust
    fn sanitized_tool(
        name: &str,
        read_only: bool,
    ) -> zen_agent_domain::McpCatalogSanitizedToolDescriptor {
        zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: name.to_owned(),
            description: "tool".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only,
            read_only_hint: if read_only { Some(true) } else { None },
        }
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib attest_never_overrides_an_explicit_write_hint`
Expected: FAIL，显式 false 仍被投影为只读。

- [ ] **Step 3: 收紧 attest**

`project_snapshot_tools_for_config` 中：

```rust
    let tools = snapshot_tools
        .iter()
        .filter(|tool| {
            let attest_applies = config.operator_attest_read_only && tool.read_only_hint.is_none();
            let effective_read_only = tool.read_only || attest_applies;
            allowed.contains(tool.name.as_str())
                && (effective_read_only || allow_mutation_projection)
        })
        .map(|tool| {
            let attest_applies = config.operator_attest_read_only && tool.read_only_hint.is_none();
            McpToolDescriptor {
                name: tool.name.clone(),
                description: tool.description.clone(),
                input_schema_json: tool.input_schema_json.clone(),
                read_only: tool.read_only || attest_applies,
                read_only_hint: if attest_applies { Some(true) } else { tool.read_only_hint },
            }
        })
        .collect::<Vec<_>>();
```

`read_only_source_label` 改为：

```rust
    let remote_hint_count = relevant.iter().filter(|tool| tool.read_only).count();
    let explicit_write_count = relevant
        .iter()
        .filter(|tool| tool.read_only_hint == Some(false))
        .count();
    let missing_hint_count = relevant.len() - remote_hint_count - explicit_write_count;
    if missing_hint_count == 0 && explicit_write_count == 0 {
        "remote_hint".to_owned()
    } else if remote_hint_count == 0 && missing_hint_count == 0 {
        "remote_explicit_write".to_owned()
    } else if remote_hint_count == 0 && config.operator_attest_read_only && explicit_write_count == 0 {
        "operator_attested".to_owned()
    } else if config.operator_attest_read_only && explicit_write_count == 0 {
        "mixed".to_owned()
    } else {
        "none".to_owned()
    }
```

- [ ] **Step 4: 同步收紧两条 stdio 会话投影路径**

`crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`：

```rust
                descriptors.retain(|t| {
                    config.allowed_tool_names.contains(&t.name)
                        && !matches!(t.name.as_str(), "__connect" | "__disconnect")
                        && (t.read_only
                            || (config.read_only
                                && config.operator_attest_read_only
                                && t.read_only_hint.is_none()))
                });
                for descriptor in &mut descriptors {
                    if config.read_only
                        && config.operator_attest_read_only
                        && descriptor.read_only_hint.is_none()
                    {
                        descriptor.read_only = true;
                        descriptor.read_only_hint = Some(true);
                    }
                }
```

`crates/zen-agent-app/src/app/sandbox_process_bridge.rs`（`ready_mcp_stdio_tools` 内同样的 `retain` / 强制只读循环）采用同一段逻辑。

- [ ] **Step 5: 运行测试**

Run: `cargo test -p zen-agent-app --lib catalog_projection`
Expected: PASS。
Run: `cargo check -p zen-agent-app`
Expected: 通过。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/mcp/catalog_projection.rs crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs crates/zen-agent-app/src/app/sandbox_process_bridge.rs
git commit -m "fix(mcp): restrict operator attest to missing read-only hints"
```

---

## Milestone M2：CLI 结构化输出

### Task 3: 保留 animation CLI envelope

**Files:**
- Modify: `crates/zen-agent-adapters/src/tools/output_compactor.rs`
- Test: 同文件 `#[cfg(test)] mod tests`

**Interfaces:**
- Consumes: `native.shell.run` 的输出 JSON（`stdout`/`exit_status`/`stdout_truncated`）
- Produces: 当 `stdout` 是 `animation.cli.result/v1` 时，压缩结果为 `summary_kind = "animation_cli_envelope"`，保留 `status`、`context`、`data`、`first_blocker`、`error`、`next_actions`、`exit_status`

- [ ] **Step 1: 写失败测试**

在 `output_compactor.rs` 测试模块追加（沿用既有 `project` 辅助函数的三参数签名）：

```rust
    #[test]
    fn animation_cli_envelope_survives_shell_compaction() -> Result<()> {
        let envelope = serde_json::json!({
            "schemaVersion": "animation.cli.result/v1",
            "status": "ok",
            "context": {"completedThrough": "story"},
            "data": {"projectId": "project_7", "runId": null},
            "firstBlocker": null,
            "error": null,
            "nextActions": ["pipeline status"]
        });
        let output = serde_json::json!({
            "exit_code": 0,
            "stdout": envelope.to_string(),
            "stderr": "",
            "stdout_truncated": false,
            "stderr_truncated": false
        })
        .to_string();
        let projected = project(
            "native.shell.run",
            &output,
            zen_agent_domain::ContextReductionPolicy {
                new_reduction_stages_enabled: true,
                tool_result_budget_bytes: 16,
                deterministic_tool_rules_enabled: true,
                ..zen_agent_domain::ContextReductionPolicy::default()
            },
        )?
        .projected_output_json;
        assert!(projected.contains("\"summary_kind\":\"animation_cli_envelope\""));
        assert!(projected.contains("project_7"));
        assert!(projected.contains("\"completedThrough\":\"story\""));
        Ok(())
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --lib animation_cli_envelope_survives_shell_compaction`
Expected: FAIL，输出进入 shell head/tail 摘要。

- [ ] **Step 3: 实现 envelope 保留**

在 `output_compactor.rs` 中新增：

```rust
fn animation_cli_envelope(parsed: &serde_json::Value) -> Option<String> {
    let stdout = parsed.get("stdout")?.as_str()?;
    let envelope: serde_json::Value = serde_json::from_str(stdout).ok()?;
    let schema = envelope
        .get("schemaVersion")
        .or_else(|| envelope.get("schema_version"))?
        .as_str()?;
    if !schema.starts_with("animation.cli.result/v") {
        return None;
    }
    Some(
        serde_json::json!({
            "summary_kind": "animation_cli_envelope",
            "schema_version": schema,
            "status": envelope.get("status"),
            "context": envelope.get("context"),
            "data": envelope.get("data"),
            "first_blocker": envelope.get("firstBlocker"),
            "error": envelope.get("error"),
            "next_actions": envelope.get("nextActions"),
            "exit_code": parsed.get("exit_code"),
            "stderr": parsed.get("stderr"),
            "stdout_truncated": parsed.get("stdout_truncated"),
        })
        .to_string(),
    )
}
```

在 `compact_output` 的 shell 分支中，`let parsed: serde_json::Value = serde_json::from_str(original_output_json)?;` 之后、`shell.duplicate_successful_command` 判断之前插入：

```rust
    if let Some(envelope) = animation_cli_envelope(&parsed) {
        return Ok((ToolOutputCompactionRule::JsonFieldPrune, envelope));
    }
```

- [ ] **Step 4: 运行测试**

Run: `cargo test -p zen-agent-adapters --lib animation_cli_envelope_survives_shell_compaction`
Expected: PASS。
Run: `cargo test -p zen-agent-adapters --lib output_compactor`
Expected: PASS（既有 shell 摘要用例不变）。

- [ ] **Step 5: 提交**

```bash
git add -- crates/zen-agent-adapters/src/tools/output_compactor.rs
git commit -m "feat(tools): preserve animation CLI result envelopes in shell output"
```

---

## Milestone M3：兼容记录

### Task 4: MCP 目录摘要贯通

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/catalog_snapshot.rs`（新增 `digest_mcp_catalog`）
- Modify: `crates/zen-agent-app/src/mcp/operator.rs`（invalid-config snapshot）
- Modify: `crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs`（snapshot 投影）
- Modify: `crates/zen-agent-domain/src/mcp.rs`（`McpServerOperatorSnapshot`）
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `bins/zen-agent-service/src/grpc/ecosystem_event_mappers.rs`
- Modify: `crates/zen-agent-client/src/{snapshots.rs,mapping.rs}`
- Modify: `bins/zen-agent-cli/src/output/mod.rs`
- Test: `crates/zen-agent-app/src/mcp/catalog_snapshot.rs` 单元测试

**Interfaces:**
- Consumes: `McpCatalogSnapshot.tools`
- Produces:
  - `digest_mcp_catalog(tools: &[McpCatalogSanitizedToolDescriptor]) -> String`
  - `McpServerOperatorSnapshot.catalog_digest: String`（proto 字段 31）
  - `zen mcp inspect` 输出 `catalog_digest`

- [ ] **Step 1: 写失败测试**

在 `catalog_snapshot.rs` 测试模块追加：

```rust
    #[test]
    fn catalog_digest_is_stable_across_tool_order() {
        let tool = |name: &str| zen_agent_domain::McpCatalogSanitizedToolDescriptor {
            name: name.to_owned(),
            description: "d".to_owned(),
            input_schema_json: r#"{"type":"object"}"#.to_owned(),
            read_only: true,
            read_only_hint: Some(true),
        };
        let left = digest_mcp_catalog(&[tool("b"), tool("a")]);
        let right = digest_mcp_catalog(&[tool("a"), tool("b")]);
        assert_eq!(left, right);
        assert!(left.starts_with("sha256:"));
        assert_ne!(left, digest_mcp_catalog(&[tool("a")]));
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib catalog_digest_is_stable_across_tool_order`
Expected: FAIL，函数不存在。

- [ ] **Step 3: 实现摘要函数**

在 `catalog_snapshot.rs` 中：

```rust
pub fn digest_mcp_catalog(tools: &[McpCatalogSanitizedToolDescriptor]) -> String {
    let mut entries = tools
        .iter()
        .map(|tool| {
            serde_json::json!({
                "name": tool.name,
                "input_schema_json": tool.input_schema_json,
                "read_only": tool.read_only,
                "read_only_hint": tool.read_only_hint,
            })
        })
        .collect::<Vec<_>>();
    entries.sort_by(|left, right| {
        left["name"]
            .as_str()
            .unwrap_or_default()
            .cmp(right["name"].as_str().unwrap_or_default())
    });
    format_sha256(&serde_json::to_string(&entries).unwrap_or_default())
}
```

- [ ] **Step 4: 贯通 snapshot 字段**

领域结构 `McpServerOperatorSnapshot` 追加：

```rust
    #[serde(default)]
    pub catalog_digest: String,
```

`mcp/operator.rs` 的 invalid-config 快照填 `catalog_digest: String::new()`；`extensions/mcp_operator.rs` 的 `snapshot_for_mcp_config` 使用已有的 `catalog` 变量：

```rust
        catalog_digest: catalog
            .as_ref()
            .map(|snapshot| crate::mcp::catalog_snapshot::digest_mcp_catalog(&snapshot.tools))
            .unwrap_or_default(),
```

proto：

```protobuf
  string catalog_digest = 31;
```

`ecosystem_event_mappers.rs` 与 `client/mapping.rs` 各加一行字段映射；`client/snapshots.rs` 结构体加 `pub catalog_digest: String`；`output/mod.rs` 的 `format_mcp_server_inspect` 增加：

```rust
            "  catalog_digest: {catalog_digest}\n",
```

并传 `catalog_digest = empty_as_none(&server.catalog_digest)`。

同时在 `bins/zen-agent-cli/src/dispatch/mcp.rs` 的 `McpCommand::List` JSON payload 中补三个字段，供兼容记录直接采集：

```rust
                    "config_digest": server.config_digest,
                    "catalog_digest": server.catalog_digest,
                    "tool_count": server.latest_check.as_ref().map(|check| check.tool_count),
```

- [ ] **Step 5: 运行测试与编译**

Run: `cargo test -p zen-agent-app --lib catalog_digest_is_stable_across_tool_order`
Expected: PASS。
Run: `cargo build -p zen-agent-proto`
Expected: proto 重新生成成功。
Run: `cargo check -p zen-agent-service -p zen-agent-cli -p zen-agent-client`
Expected: 通过（测试夹具字面量按编译错误补 `catalog_digest: String::new()`）。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/mcp crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs crates/zen-agent-domain/src/mcp.rs crates/zen-agent-proto/proto/zen_agent/control_plane.proto bins/zen-agent-service/src/grpc/ecosystem_event_mappers.rs crates/zen-agent-client/src crates/zen-agent-cli/src/output/mod.rs crates/zen-agent-proto/tests crates/zen-agent-domain/tests bins/zen-agent-cli/tests
git commit -m "feat(mcp): expose a stable catalog digest for compatibility records"
```

### Task 5: 兼容记录文档

**Files:**
- Create: `docs/operations/2026-12-13-zen-agent-animation-compat-record.md`

**Interfaces:**
- Consumes: Task 4 的 `catalog_digest`、`zen ops status --json`、`zen mcp list --json`、`zen skill packages inspect`、`zen skill lifecycle list/export-package` 输出
- Produces: 可复制的兼容记录采集命令与字段说明

- [ ] **Step 1: 写文档**

````markdown
# Zen ↔ Animation 兼容记录（v0.29.0）

每次升级任一端后采集并归档以下字段。记录只包含版本、digest 与计数，不含工具输出、凭据或配置正文。

以下命令块只含只读采集命令，均在 Zen 仓根目录执行。`<animation-repo>` 指 Animation 仓根目录（本记录固定为 `E:\taiyi-soft\tyagent-os\animation-agent`）；`<text>` 指写进服务端记录的操作备注（本记录固定为 `v0.8.0 compat record`）。会写盘的 `export-package` 不在命令块内，见下文「Alternative: server-recorded content_hash」。

```powershell
zen ops status --json
zen mcp list --json
zen skill packages inspect animation-cli --json
zen skill lifecycle list --json
git -C <animation-repo> rev-parse HEAD
```

| 字段 | 来源 | 用途 |
| --- | --- | --- |
| `zen_version` | `zen ops status --json` → `data.runtime.crate_version` | 两端兼容组合的 Zen 版本 |
| `mcp.config_digest` / `mcp.catalog_digest` / `mcp.tool_count` | `zen mcp list --json` → `data.servers[]`（`tool_count` 在首次 check 前为 `null`） | 配置变更、目录摘要与工具数 |
| `skill.name` / `skill.version` | `zen skill packages inspect <skill-name> --json` | animation-cli 技能版本 |
| `skill.digest` | 主来源：技能包目录逐文件 SHA-256 清单，写入证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256；次选：`zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` → `content_hash`（仅在服务端存在 ACTIVE 版本时可用，只覆盖 name + version + SKILL.md） | 技能包内容比对 |
| `animation.cli.version` / `animation.contract.version` | Animation 仓的 `anim --version` / `anim --json doctor` 输出 | CLI 与契约版本（本仓无法验证） |

## skill.digest 采集

文档记录的安装方式是把 `animation-agent-cli/skills/animation-cli/` 复制或软链到 `<workspace>/.zen-agent/skills/animation-cli/`，不经过 Zen 包生命周期，服务端没有对应 registry entry。因此主来源是本地逐文件 SHA-256 清单：它对任何安装方式都可复现，并且能覆盖链接引用的文件。

在 Animation 仓根目录执行，清单直接写进 Zen 侧证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256：

```powershell
$skillDir = 'animation-agent-cli/skills/animation-cli'            # 相对 Animation 仓根目录
$evidenceDir = 'E:\taiyi-soft\zen-agent\docs\plans\v0.29.0'       # Zen 侧证据目录
$manifest = Join-Path $evidenceDir 'skill-files.sha256'           # 纯文本清单
New-Item -ItemType Directory -Force $evidenceDir | Out-Null
Get-ChildItem -Recurse -File $skillDir | Sort-Object FullName | ForEach-Object { $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(); $rel = $_.FullName.Substring((Resolve-Path $skillDir).Path.Length + 1).Replace('\','/'); "$h  $rel" } | Set-Content -Encoding ascii $manifest
(Get-FileHash $manifest -Algorithm SHA256).Hash.ToLower()
```

- 清单记录技能包目录下的每一个文件（含 `linked_files` 引用的 `references/common.md` 等链接文件），按相对路径排序，每行 `<sha256>  <relative-path>`。
- 清单固定用 `-Encoding ascii` 写出，避免 Windows PowerShell 5.1 与 PowerShell 7 默认编码不同导致清单哈希无法复现；若技能包内含非 ASCII 路径，需在同一 PowerShell 版本下重算。
- 清单只留在证据目录：若临时生成在 Animation 仓根目录，先移入 `docs/plans/v0.29.0/` 再记录哈希；不要把它提交进 Animation 仓。
- 可同时记录 Animation 仓发布提交 SHA（`git -C <animation-repo> rev-parse HEAD`），它只标识发布快照、不覆盖包内容。

### Alternative: server-recorded content_hash

只有技能包经过 Zen 包生命周期（`zen skill lifecycle import` / `import-package`）时，服务端才有可导出的 registry entry；复制或软链安装不创建 entry，因此这条路径对它不可用。

- 用 `zen skill lifecycle list --json` 找 entry id：输出逐行含 `skill_registry_entry_id:`（该命令是文本渲染，`--json` 模式下整段位于 `data.text`）。
- 目标 entry 必须有 ACTIVE 版本；没有激活版本时报 `skill registry entry has no active version`。
- `zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` 把包导出到 workspace skills 目录，默认目标 `exported/<stable_name>`；重复导出时需给 `--target <dir>` 或 `--overwrite`，否则报 `skill package export target already exists`。该命令写盘，不只是读取。
- `content_hash` 只覆盖 name + version + SKILL.md（形如 `sha256:<hex>`），**不含链接文件**；候选导入的版本用另一种格式 `candidate:<id>:v<n>:<blocks>`。
- 导出的 SKILL.md 由 `render_exported_skill_md` 重新生成（含 operator note 与生成时间），因此对导出文件重算 SHA-256 不会还原出同一个 `content_hash`。
- 命令输出为文本；`--json` 模式下整段位于 `data.text`，`content_hash:` 是其中一行。

字段来源代码位置（表中字段名不变）：`crate_version` ← `bins/zen-agent-cli/src/output/mod.rs`（`data.runtime.crate_version`）；skill `version` ← `bins/zen-agent-cli/src/dispatch/skills.rs`（`inspect` payload）；`content_hash` ← `bins/zen-agent-cli/src/output/mod.rs`（`format_skill_package_export`）。

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与 `docs/plans/v0.29.0/`（Zen 仓）。Zen 侧该目录当前不存在，先执行 `New-Item -ItemType Directory -Force docs/plans/v0.29.0`，或改用已有的发布证据目录（如 `docs/plans/v0.28.2/`）。
````

提交的文档在 brief 之外多了「采集验证备注」小节与字段源码位置一行；brief 的命令列表只约束必需字段，这些说明性补充不改变字段集合。

- [ ] **Step 2: 验证命令存在**

Run: `cargo run -p zen-agent-cli -- ops status --json`、`cargo run -p zen-agent-cli -- mcp list --json`、`cargo run -p zen-agent-cli -- skill packages inspect animation-cli --json`
Expected: 三条命令均被 clap 解析；`mcp list` 的 `data.servers[]` 每项含 `config_digest`、`catalog_digest`、`tool_count`，`ops status` 的 `data.runtime.crate_version` 与 `skill packages inspect` 的 `data.version` 需服务可达才能取值。

- [ ] **Step 3: 提交**

```bash
git add -- docs/operations/2026-12-13-zen-agent-animation-compat-record.md
git commit -m "docs(mcp): add animation compatibility record procedure"
```

---

## Milestone M4：运维文档

### Task 6: 本地 HTTP MCP 配置与 attest 指引

**Files:**
- Modify: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`

**Interfaces:**
- Consumes: 现有 `allow_localhost`、`allow_insecure_http`、`operator_attest_read_only`
- Produces: 可照做的本地 HTTP MCP 接入章节

- [ ] **Step 1: 追加章节**

```markdown
## Local HTTP MCP (loopback)

Local services may use plaintext loopback only when both flags are explicit:

```toml
server_id = "animation"
transport = "http"
endpoint_url = "http://127.0.0.1:18080/mcp"
allow_localhost = true
allow_insecure_http = true
read_only = true
allowed_tool_names = ["animation_project_inspect", "animation_run_show", "animation_shot_inspect"]
operator_attest_read_only = true   # only when the server omits readOnlyHint
```

- `operator_attest_read_only` never overrides an explicit `readOnlyHint: false`; such tools stay invisible.
- `read_only_source` reports `remote_hint`, `operator_attested`, `mixed`, `remote_explicit_write`, or `none`.
- Create trust with `--transport http --allow-network-egress --credential-scope mcp --permission read`, then run `zen mcp check <server-id>` and `zen mcp inspect <server-id>`.
```

- [ ] **Step 2: 提交**

```bash
git add -- docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md
git commit -m "docs(mcp): document loopback HTTP MCP and attest limits"
```

### Task 7: 审批信任与 skill 安装指引

**Files:**
- Create: `docs/operations/2026-12-13-personal-approval-trust-guide.md`
- Modify: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`（skill 安装小节）

**Interfaces:**
- Consumes: 已落地的 workspace-session grant 行为、`supervised` 默认值
- Produces: animation 设计引用的审批信任指南（当前行为版）

- [ ] **Step 1: 创建审批信任指南**

````markdown
# 个人版审批信任指南（当前行为）

> 对应动画集成文档引用的审批信任说明；`trusted_workspace` 自动批准档尚未发布，本文只描述已落地行为。

## 默认行为

- 个人版默认 `approval.preset = supervised`。
- 工作区文件写入（`native.fs.write/edit/patch`）首次弹出审批，可选 `Once` 或 `Session`。
- 选择 `Session` 后，同一会话/工作区在 TTL 内复用 grant，不再弹窗。
- 通用进程（`native.shell.run`）与 MCP stdio 永远是 `Once`，不复用 remembered approval；`trusted_workspace` 发布前不存在自动批准。
- 团队、远程、频道、调度、ACP 与子代理不继承任何信任。

## 操作

1. 首次写入时选择 `Session`；`zen approve` 界面会显示作用域与 TTL。
2. 用会话状态查看当前 grant；撤销后下一次写入重新弹窗。
3. 配置变更、trust 撤销或 TTL 到期后，旧 grant 不再生效。

## 未发布能力

`trusted_workspace`（首次写入也免审批）与结构化进程信任仍在设计/计划阶段，未在运行时提供。
````

- [ ] **Step 2: 在 MCP guide 增加 skill 安装小节**

````markdown
## Installing the animation-cli skill

Ensure `SKILL.md` has `name`, `description`, `version`, and `category` — the Animation repo currently omits `version` and `category`, so the package is invalid until fixed — then copy or symlink `animation-agent-cli/skills/animation-cli/` into `<workspace>/.zen-agent/skills/animation-cli/` and verify with `zen skill packages inspect animation-cli --json` (its `data.version`). For the digest, use the local per-file manifest from the compatibility record; if a server-recorded hash is needed, follow that record's import → activate → export-package sequence. The catalog list JSON carries no `version`/`digest` field. Keep referenced files (for example `references/common.md`) inside the package directory; relative references outside the package are rejected.
````

- [ ] **Step 3: 提交**

```bash
git add -- docs/operations/2026-12-13-personal-approval-trust-guide.md docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md
git commit -m "docs(approval): publish personal approval trust guide for animation integration"
```

---

## 验收门槛（v0.29.0）

- [ ] `cargo test -p zen-agent-adapters --test mcp_protocol_smoke --test mcp_catalog_smoke` 全绿。
- [ ] `cargo test -p zen-agent-app --lib catalog_projection` 全绿。
- [ ] `cargo test -p zen-agent-adapters --lib output_compactor` 全绿。
- [ ] `cargo test -p zen-agent-app --lib catalog_digest_is_stable_across_tool_order` 全绿。
- [ ] `cargo check -p zen-agent-service -p zen-agent-cli -p zen-agent-client` 通过。
- [ ] 只读 MCP 回归：`cargo test -p zen-agent-adapters --test mcp_user_flow` 或既有 `mcp_operator_workflow_smoke` 通过。
- [ ] 手工验证：对本地 animation MCP 执行 `zen mcp check/inspect`，`read_only_source` 与 `catalog_digest` 正确；显式 `readOnlyHint: false` 的工具在开 attest 时仍不可见。
- [ ] 手工验证：用本地夹具命令（无需 BFF/凭据）输出 `animation.cli.result/v1`，经 `native.shell.run` 返回后，模型可见输出包含 `status`/`data`/`nextActions`，不出现 head/tail 摘要。
- [ ] 真实 `anim --json doctor`、配置目录与凭据注入、BFF 只读联调不在本期验收；随 v0.30.0 FixedProgram 契约单独取证，v0.29.0 不宣称完成真实 M1。

## Self-Review

**Spec coverage（P0 条目）**

| P0 | 任务 |
| --- | --- |
| 固定程序 CLI 适配器 | 不在 v0.29.0；由 shell + skill 覆盖无凭据只读冒烟，v0.30.0 按 [FixedProgram 设计](../specs/2026-12-13-v0.30-fixed-program-cli-contract-design.md) 实施 |
| MCP hint 三态 / attest 收紧 | Task 1、Task 2 |
| 兼容记录 | Task 4、Task 5 |
| 本地 HTTP MCP 文档 | Task 6 |
| 技能跨仓加载 | Task 7（安装与 digest 验证） |
| CLI 结构化输出 | Task 3 |

**Placeholder 扫描**

- 无 TBD/TODO；Task 4 的“按编译错误补字面量”限定为机械字段补齐，不是功能占位。
- 所有新增字段、函数、reason code 均在前置步骤定义。

**类型一致性**

- `read_only_hint: Option<bool>` 在端口、协议、快照、投影、测试夹具中同名同型。
- `catalog_digest: String` 在领域、proto、service mapper、client、CLI 中同名同型。
