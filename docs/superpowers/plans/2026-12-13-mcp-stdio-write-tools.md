# zen-personal MCP stdio 写工具 Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

> **状态：Deferred（2026-12-13）— 当前迭代不实施。**
> animation-agent 的 v0.8.0 集成首批是 HTTP MCP 只读查询（`animation_project_inspect` / `animation_run_show` / `animation_shot_inspect`），受控写入是后续扩展；且 `animation-agent-mcp` 尚未实现。HTTP 只读集成不需要本计划中的任何写入改动。
> 恢复条件：animation-agent 提供 stdio 写工具，且需要 Zen 在会话中写工作区。在那之前不要执行本计划。

**Goal:** 让 `zen-personal` 本地交互会话可以配置并执行本地 stdio MCP 的 `write_workspace` 工具，且只在显式 grant、逐次审批与 scope 子树挂载下生效。

**Architecture:** 静态授权放在 server TOML（`mutation_scope` + `[[mutation_grants]]`），在经批准的 `__connect` 会话流程中物化为 `McpToolGrant`；catalog 只投影“有效只读 ∪ 已授权写”；每次写调用复用既有 `mcp_approval_binding_digest` 单次审批；写 server 走专用 Docker 进程会话，只把 grant scope 子树以 rw 挂载。

**Tech Stack:** Rust / Cargo、Tokio、SQLx / SQLite、Tonic / Protobuf、Clap、现有 Docker 沙箱与 v0.20.0 审批权威存储、离线测试夹具。

**Spec:** [2026-12-13-mcp-stdio-write-tools-design.md](../specs/2026-12-13-mcp-stdio-write-tools-design.md)

## Global Constraints

- 只支持本地 stdio；HTTP/SSE 写工具永不投影。
- 只支持 `risk_class = "write_workspace"`；`vcs_mutation`、`write_external`、`unknown` 拒绝。
- `read_only` 缺省仍为 `true`；`read_only = false` 必须同时提供 `mutation_scope` 与至少一条 `[[mutation_grants]]`。
- 只有本地个人会话可物化 grant：`session.owner_id == UserId::local_single_user()` 且 `session.project_id.is_none()`；团队/远程/频道/调度/ACP/子代理一律 `mcp.mutation.personal_edition_required`。
- 写模式必须 Docker：`mcp.stdio.docker_required` 不得降级到原生后端。
- 审批不可替代 grant；无有效 grant 时审批不得放行。
- 每次写调用为 `Once`；不得复用 remembered approval；审批材料不得包含原始 payload、凭据或可重放 token。
- 审计与快照不得记录 secret、原始输入输出或宿主绝对路径。
- grant 必须绑定 `config_digest` 与 `policy_revision`；任一变化即 stale，恢复只能重新 `__connect`。
- 配置结构使用 `#[serde(deny_unknown_fields)]`；非法安全配置拒绝加载，不推断默认值。
- 每任务必须先 RED 后 GREEN，单独提交本任务相关路径（`git add -- <paths>`，禁止 `git add -A`）。

## Plan-time amendments（相对 spec 的三处修正）

写计划时核对了实现，spec 有三处需要同步修订（Task 0 执行）：

1. **物化时机：`__connect` 而非 `mcp check`。** `check_mcp_server_for_operator` 对 stdio 无条件返回 `mcp.stdio_session_context_required`（`mcp_operator.rs` 第 148–168 行），stdio 的目录与信任只在经批准的会话连接流程中可用。因此 stdio 写 grant 的物化点改为 `__connect` 执行成功后（两条路径：app-level bridge 与 session container），`mcp check` 对 stdio 保持现状。
2. **审批 scope：一期 `Once`。** 领域层 `validate_grant` 对 `ProcessOperationKind::McpStdioServer` 之类的开放式进程操作直接 `bail!("open-ended process operations are once-only")`（`approval_authority.rs` 第 462–474 行），不能为 MCP 写签发 Session grant。一期每次写调用一次审批；`trusted_workspace` 落地后由审批解决器自动批准每次 `Once`，不改变 MCP 侧。
3. **执行路径：写 server 强制走 app-level bridge。** 共享会话容器把整个 workspace rw 挂载，无法按 server 收窄 scope；`registered_tools_for_session` 对含 `mutation_grants` 的 config 强制走 `sandbox_process_bridge`，只读 server 维持现状。

## File Structure

| 层 | 文件 | 职责 |
| --- | --- | --- |
| 配置 | `crates/zen-agent-adapters/src/mcp_config.rs` | 新字段解析、校验矩阵、reason code 分类 |
| 配置测试 | `crates/zen-agent-adapters/tests/mcp_config_smoke.rs` | TOML 拒绝/接受矩阵 |
| 运维输入 | `crates/zen-agent-app/src/mcp/operator.rs` | `McpOperatorConfigInput` 新字段与 digest |
| 服务映射 | `bins/zen-agent-service/src/grpc.rs` | `McpServerConfig` → `McpOperatorConfigInput` |
| 存储 | `crates/zen-agent-ports/src/mcp_tool_grant_store.rs`、`crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs` | 整组替换 / 列出 grant |
| 域 | `crates/zen-agent-domain/src/tool_registry.rs` | grant 的 `config_digest` 绑定 |
| 物化 | 新建 `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs` | 纯规划器 + 物化调用 |
| 投影 | `crates/zen-agent-adapters/src/mcp_catalog.rs` | grant-aware 归一化 |
| 会话 | `crates/zen-agent-app/src/app/services/tool/container_dispatcher/{session_mcp.rs,process.rs,catalog_resolver.rs}` | connect 物化、筛选、路由 |
| 策略 | `crates/zen-agent-adapters/src/policy/toml_risk_policy.rs` | grant 写调用风险下限 |
| 审批 | `crates/zen-agent-app/src/app/services/tool/admission_gate.rs` | 解析 grant 并带入审批/审计 |
| 沙箱 | `crates/zen-agent-app/src/app/mcp_stdio_admission.rs` | scope 子树 rw 挂载 |
| 诊断 | `crates/zen-agent-app/src/mcp/operator.rs`、`.../services/extensions/mcp_operator.rs` | inspect 证据字段 |
| 文档 | `docs/operations/` | operator guide、known limitations、rollback |

---

## Milestone M0：契约修订（Task 0）

### Task 0: 修订 spec 的三处实现约束

**Files:**
- Modify: `docs/superpowers/specs/2026-12-13-mcp-stdio-write-tools-design.md`

**Interfaces:**
- Consumes: 无
- Produces: 与后续任务一致的设计措辞

- [ ] **Step 1: 修改 §6 标题与首段**

把「check 物化与失效链」改为「connect 物化与失效链」，首段替换为：

```markdown
stdio 的目录与信任只在经批准的会话连接（`mcp.<server>.__connect`）中可用，`mcp check` 对 stdio 保持 `mcp.stdio_session_context_required`。因此写 grant 的物化时机是 `__connect` 执行成功后，由同一事务写入 grant 与对账删除。
```

- [ ] **Step 2: 修改 §8 审批语义**

在 §8 开头加入：

```markdown
一期每次写调用使用 `Once` 审批：领域层把 `McpStdioServer` 视为开放式进程操作，禁止 reusable Session grant。`trusted_workspace` 落地后由审批解决器自动批准每次 `Once`；MCP 侧不改。
```

- [ ] **Step 3: 修改 §12 测试矩阵与验收门槛**

把「check 物化幂等」改为「connect 物化幂等」，把「`Session` 在 TTL 内复用」改为「`Once` 消费后不可重放；重复调用重新弹窗」。

- [ ] **Step 4: 提交**

```bash
git add -- docs/superpowers/specs/2026-12-13-mcp-stdio-write-tools-design.md
git commit -m "docs(mcp): align write-tool spec with stdio connect flow"
```

---

## Milestone M1：配置与存储契约

### Task 1: 配置解析与校验矩阵

**Files:**
- Modify: `crates/zen-agent-adapters/src/mcp_config.rs`
- Test: `crates/zen-agent-adapters/tests/mcp_config_smoke.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `McpServerConfig { mutation_scope: Option<String>, mutation_grants: Vec<McpMutationGrantConfig>, .. }`
  - `McpMutationGrantConfig { tool: String, risk_class: String, max_input_bytes: u64, max_output_bytes: u64, expires_at: Option<String> }`
  - reason codes：`mcp.config.mutation_grants_required`、`mcp.config.read_only_conflict`、`mcp.config.mutation_requires_stdio`、`mcp.config.mutation_risk_not_grantable`、`mcp.config.mutation_tool_not_allowlisted`、`mcp.config.mutation_grant_duplicate`、`mcp.config.mutation_scope_invalid`、`mcp.config.attest_conflicts_mutation`、`mcp.config.mutation_expiry_invalid`、`mcp.config.mutation_limit_invalid`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-adapters/tests/mcp_config_smoke.rs` 末尾追加：

```rust
fn write_server_config(dir: &std::path::Path, body: &str) -> anyhow::Result<()> {
    let mcp_dir = dir.join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(mcp_dir.join("patcher.toml"), body)?;
    Ok(())
}

#[test]
fn mcp_config_loader_accepts_stdio_write_grants() -> Result<()> {
    let dir = tempdir()?;
    write_server_config(
        dir.path(),
        r#"
server_id = "patcher"
transport = "stdio"
command = "bundle/server"
read_only = false
allowed_tool_names = ["write_file"]
mutation_scope = "src"

[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"
max_input_bytes = 65536
max_output_bytes = 65536
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&dir.path().join(".zen-agent").join("mcp"))?;
    assert!(report.errors.is_empty(), "{:?}", report.errors);
    let config = &report.configs[0];
    assert!(!config.read_only);
    assert_eq!(config.mutation_scope.as_deref(), Some("src"));
    assert_eq!(config.mutation_grants.len(), 1);
    assert_eq!(config.mutation_grants[0].tool, "write_file");
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_write_without_grants() -> Result<()> {
    let dir = tempdir()?;
    write_server_config(
        dir.path(),
        r#"
server_id = "patcher"
transport = "stdio"
command = "bundle/server"
read_only = false
allowed_tool_names = ["write_file"]
mutation_scope = "src"
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&dir.path().join(".zen-agent").join("mcp"))?;
    assert_eq!(
        report.errors[0].reason_code,
        "mcp.config.mutation_grants_required"
    );
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_mutation_scope_escape_and_http_write() -> Result<()> {
    for (scope, transport, expected) in [
        ("../outside", "stdio", "mcp.config.mutation_scope_invalid"),
        ("/abs", "stdio", "mcp.config.mutation_scope_invalid"),
        ("src", "http", "mcp.config.mutation_requires_stdio"),
    ] {
        let dir = tempdir()?;
        write_server_config(
            dir.path(),
            &format!(
                r#"
server_id = "patcher"
transport = "{transport}"
endpoint_url = "https://mcp.example.test/rpc"
read_only = false
allowed_tool_names = ["write_file"]
mutation_scope = "{scope}"

[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"
"#
            ),
        )?;
        let report =
            load_mcp_server_configs_from_dir(&dir.path().join(".zen-agent").join("mcp"))?;
        assert_eq!(report.errors[0].reason_code, expected, "{transport} {scope}");
    }
    Ok(())
}

#[test]
fn mcp_config_loader_rejects_ungrantable_risk_and_duplicate_grants() -> Result<()> {
    let cases = [
        (
            r#"[[mutation_grants]]
tool = "write_file"
risk_class = "vcs_mutation"
"#,
            "mcp.config.mutation_risk_not_grantable",
        ),
        (
            r#"[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"

[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"
"#,
            "mcp.config.mutation_grant_duplicate",
        ),
    ];
    for (grants, expected) in cases {
        let dir = tempdir()?;
        write_server_config(
            dir.path(),
            &format!(
                r#"
server_id = "patcher"
transport = "stdio"
command = "bundle/server"
read_only = false
allowed_tool_names = ["write_file"]
mutation_scope = "src"
{grants}
"#
            ),
        )?;
        let report =
            load_mcp_server_configs_from_dir(&dir.path().join(".zen-agent").join("mcp"))?;
        assert_eq!(report.errors[0].reason_code, expected);
    }
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test mcp_config_smoke mcp_config_loader_accepts_stdio_write_grants`
Expected: FAIL，字段 `mutation_scope` 不存在。

- [ ] **Step 3: 增加配置结构与校验**

在 `crates/zen-agent-adapters/src/mcp_config.rs` 的 `McpServerConfig` 中追加字段（放在 `read_only` 前）：

```rust
    pub mutation_scope: Option<String>,
    pub mutation_grants: Vec<McpMutationGrantConfig>,
```

新增公开结构：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpMutationGrantConfig {
    pub tool: String,
    pub risk_class: String,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
    pub expires_at: Option<String>,
}
```

在 `RawMcpServerConfig` 中追加：

```rust
    mutation_scope: Option<String>,
    mutation_grants: Option<Vec<RawMcpMutationGrantConfig>>,
```

新增 raw 结构与校验函数：

```rust
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawMcpMutationGrantConfig {
    tool: String,
    risk_class: String,
    max_input_bytes: Option<u64>,
    max_output_bytes: Option<u64>,
    expires_at: Option<String>,
}

fn validate_mutation_config(
    read_only: Option<bool>,
    transport: McpTransport,
    operator_attest_read_only: bool,
    raw_scope: Option<String>,
    raw_grants: Vec<RawMcpMutationGrantConfig>,
    allowed_tool_names: &[String],
    max_response_bytes: u64,
) -> Result<(Option<String>, Vec<McpMutationGrantConfig>)> {
    if read_only != Some(false) {
        if !raw_grants.is_empty() {
            return Err(anyhow!("mcp read_only conflict with mutation grants"));
        }
        return Ok((None, Vec::new()));
    }
    if raw_grants.is_empty() {
        return Err(anyhow!("mcp mutation grants required when read_only is false"));
    }
    if !matches!(transport, McpTransport::Stdio) {
        return Err(anyhow!("mcp mutation requires stdio transport"));
    }
    if operator_attest_read_only {
        return Err(anyhow!(
            "mcp operator_attest_read_only conflicts with mutation grants"
        ));
    }
    let scope = validate_mutation_scope(raw_scope.as_deref())?;
    let now = time::OffsetDateTime::now_utc();
    let mut seen = BTreeSet::new();
    let mut grants = Vec::with_capacity(raw_grants.len());
    for raw in raw_grants {
        let tool = raw.tool.trim();
        if !allowed_tool_names.iter().any(|name| name == tool) {
            return Err(anyhow!("mcp mutation tool is not allowlisted"));
        }
        if !seen.insert(tool.to_owned()) {
            return Err(anyhow!("mcp mutation grant tool duplicates"));
        }
        if raw.risk_class.trim() != "write_workspace" {
            return Err(anyhow!("mcp mutation risk_class is not grantable"));
        }
        let max_input_bytes = raw.max_input_bytes.unwrap_or(65_536);
        if max_input_bytes == 0 || max_input_bytes > 1_048_576 {
            return Err(anyhow!("mcp mutation max_input_bytes is invalid"));
        }
        let max_output_bytes = raw.max_output_bytes.unwrap_or(65_536);
        if max_output_bytes == 0 || max_output_bytes > max_response_bytes {
            return Err(anyhow!("mcp mutation max_output_bytes is invalid"));
        }
        let expires_at = match raw.expires_at.as_deref().map(str::trim) {
            Some(value) if !value.is_empty() => {
                let parsed = time::OffsetDateTime::parse(
                    value,
                    &time::format_description::well_known::Rfc3339,
                )
                .map_err(|_| anyhow!("mcp mutation expires_at is invalid"))?;
                if parsed <= now || parsed > now + time::Duration::days(90) {
                    return Err(anyhow!("mcp mutation expires_at is invalid"));
                }
                Some(value.to_owned())
            }
            _ => None,
        };
        grants.push(McpMutationGrantConfig {
            tool: tool.to_owned(),
            risk_class: "write_workspace".to_owned(),
            max_input_bytes,
            max_output_bytes,
            expires_at,
        });
    }
    grants.sort_by(|left, right| left.tool.cmp(&right.tool));
    Ok((Some(scope), grants))
}

fn validate_mutation_scope(scope: Option<&str>) -> Result<String> {
    let scope = scope
        .map(str::trim)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("mcp mutation_scope must be set"))?;
    if scope == "." {
        return Ok(".".to_owned());
    }
    if scope.len() > 512 || scope.contains('\\') || scope.contains(':') {
        return Err(anyhow!("mcp mutation_scope is invalid"));
    }
    let path = Path::new(scope);
    if path.is_absolute()
        || path
            .components()
            .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(anyhow!("mcp mutation_scope is invalid"));
    }
    Ok(scope.to_owned())
}
```

- [ ] **Step 4: 接入 `load_one`**

删除原有：

```rust
    if raw.read_only != Some(true) {
        return Err(anyhow!("mcp read_only must be true"));
    }
```

把 `let allowed_tool_names = raw.allowed_tool_names.unwrap_or_default();` 保留在原位置，并在 `max_response_bytes` 校验之后插入：

```rust
    let (mutation_scope, mutation_grants) = validate_mutation_config(
        raw.read_only,
        transport,
        raw.operator_attest_read_only.unwrap_or(false),
        raw.mutation_scope,
        raw.mutation_grants.unwrap_or_default(),
        &allowed_tool_names,
        max_response_bytes,
    )?;
```

在 `Ok(McpServerConfig { .. })` 中追加：

```rust
        mutation_scope,
        mutation_grants,
```

- [ ] **Step 5: 接入 reason code 分类**

在 `classify_config_error` 的 `message.contains("read_only")` 分支之前，按顺序追加：

```rust
    } else if message.contains("mutation grants required") {
        "mcp.config.mutation_grants_required"
    } else if message.contains("mcp read_only conflict") {
        "mcp.config.read_only_conflict"
    } else if message.contains("mutation requires stdio") {
        "mcp.config.mutation_requires_stdio"
    } else if message.contains("mutation risk_class") {
        "mcp.config.mutation_risk_not_grantable"
    } else if message.contains("mutation tool is not allowlisted") {
        "mcp.config.mutation_tool_not_allowlisted"
    } else if message.contains("mutation grant tool duplicates") {
        "mcp.config.mutation_grant_duplicate"
    } else if message.contains("mutation_scope") {
        "mcp.config.mutation_scope_invalid"
    } else if message.contains("operator_attest_read_only conflicts") {
        "mcp.config.attest_conflicts_mutation"
    } else if message.contains("mutation expires_at") {
        "mcp.config.mutation_expiry_invalid"
    } else if message.contains("mutation max_input_bytes")
        || message.contains("mutation max_output_bytes")
    {
        "mcp.config.mutation_limit_invalid"
```

- [ ] **Step 6: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test mcp_config_smoke`
Expected: PASS（含既有 30+ 测试）。

- [ ] **Step 7: 提交**

```bash
git add -- crates/zen-agent-adapters/src/mcp_config.rs crates/zen-agent-adapters/tests/mcp_config_smoke.rs
git commit -m "feat(mcp): accept stdio mutation grants in server config"
```

### Task 2: 运维态配置与 digest

**Files:**
- Modify: `crates/zen-agent-app/src/mcp/operator.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`（`mcp_operator_config_catalog` 映射）
- Modify: `crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs:659`（`mcp_authorization_lifecycle_for_loaded_config`）
- Modify: `crates/zen-agent-app/src/app/services/extensions/mcp_registry.rs:241`
- Modify: 测试夹具：`crates/zen-agent-app/src/app/services/tool/tests.rs` 之外的所有 `McpOperatorConfigInput {` 字面量（`crates/zen-agent-app/src/mcp/operator.rs:302`、`mcp/catalog_projection.rs:134`、`mcp/catalog_snapshot.rs:220/280`、`app/sandbox_process_bridge_tests.rs:25`、`app/test_support/mcp.rs:99/158/210`、`app/test_support/runtime_test_builder.rs:1535`）
- Test: `crates/zen-agent-app/src/mcp/operator.rs` 测试模块

**Interfaces:**
- Consumes: Task 1 的 `McpServerConfig.mutation_scope/mutation_grants`
- Produces: `McpOperatorConfigInput { mutation_scope: Option<String>, mutation_grants: Vec<McpMutationGrantOperatorInput>, .. }`；`digest_mcp_config` 覆盖新字段

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-app/src/mcp/operator.rs` 的 `mod tests` 末尾追加：

```rust
    #[test]
    fn digest_mcp_config_changes_when_mutation_scope_or_grant_changes() {
        let mut config = sample_operator_config();
        config.read_only = false;
        config.mutation_scope = Some("src".to_owned());
        config.mutation_grants = vec![McpMutationGrantOperatorInput {
            tool: "write_file".to_owned(),
            risk_class: "write_workspace".to_owned(),
            max_input_bytes: 65_536,
            max_output_bytes: 65_536,
            expires_at: None,
        }];
        let d1 = digest_mcp_config(&config);
        config.mutation_scope = Some("docs".to_owned());
        let d2 = digest_mcp_config(&config);
        config.mutation_scope = Some("src".to_owned());
        config.mutation_grants[0].max_input_bytes = 1024;
        let d3 = digest_mcp_config(&config);
        assert_ne!(d1, d2);
        assert_ne!(d1, d3);
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib mcp::operator::tests::digest_mcp_config_changes_when_mutation_scope_or_grant_changes`
Expected: FAIL，字段不存在。

- [ ] **Step 3: 新增结构并扩展 digest/字面量**

在 `crates/zen-agent-app/src/mcp/operator.rs` 的 `McpOperatorConfigInput` 中追加：

```rust
    pub mutation_scope: Option<String>,
    pub mutation_grants: Vec<McpMutationGrantOperatorInput>,
```

新增结构：

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpMutationGrantOperatorInput {
    pub tool: String,
    pub risk_class: String,
    pub max_input_bytes: u64,
    pub max_output_bytes: u64,
    pub expires_at: Option<String>,
}
```

在 `digest_mcp_config` 的 `serde_json::json!` 中追加：

```rust
        "mutation_scope": config.mutation_scope,
        "mutation_grants": config.mutation_grants,
```

将结构体 derive 改为 `#[derive(Debug, Clone, Default, PartialEq, Eq)]`，便于测试字面量使用默认值；并在 `crates/zen-agent-app/src/lib.rs` 第 543 行的导出中加入 `McpMutationGrantOperatorInput`：

```rust
pub use mcp::operator::{
    digest_mcp_config, McpMutationGrantOperatorInput, McpOperatorConfigCatalogInput,
    McpOperatorConfigErrorInput, McpOperatorConfigInput,
};
```

- [ ] **Step 4: 更新所有字面量**

每个 `McpOperatorConfigInput { .. }` 字面量在 `oauth_registration` 之后追加：

```rust
            mutation_scope: None,
            mutation_grants: vec![],
```

`bins/zen-agent-service/src/grpc.rs` 的映射改为：

```rust
                    read_only: mcp.read_only,
                    operator_attest_read_only: mcp.operator_attest_read_only,
                    mutation_scope: mcp.mutation_scope.clone(),
                    mutation_grants: mcp
                        .mutation_grants
                        .iter()
                        .map(|grant| McpMutationGrantOperatorInput {
                            tool: grant.tool.clone(),
                            risk_class: grant.risk_class.clone(),
                            max_input_bytes: grant.max_input_bytes,
                            max_output_bytes: grant.max_output_bytes,
                            expires_at: grant.expires_at.clone(),
                        })
                        .collect(),
```

`extensions/mcp_operator.rs:659` 的同一个字面量使用同样两行，从 `config.mutation_scope.clone()` 与 `config.mutation_grants.iter().map(..)` 取值；`extensions/mcp_registry.rs:241` 使用 `None` 与 `vec![]`。

- [ ] **Step 5: 运行编译与测试**

Run: `cargo test -p zen-agent-app --lib mcp::operator::tests`
Expected: PASS。
Run: `cargo check -p zen-agent-service`
Expected: 通过。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/mcp/operator.rs crates/zen-agent-app/src/mcp/catalog_projection.rs crates/zen-agent-app/src/mcp/catalog_snapshot.rs crates/zen-agent-app/src/app/sandbox_process_bridge_tests.rs crates/zen-agent-app/src/app/test_support crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs crates/zen-agent-app/src/app/services/extensions/mcp_registry.rs bins/zen-agent-service/src/grpc.rs
git commit -m "feat(mcp): carry mutation grant config into operator input"
```

### Task 3: grant 存储的整组替换与列出

**Files:**
- Modify: `crates/zen-agent-ports/src/mcp_tool_grant_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs`
- Test: `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `McpToolGrantStorePort::replace_mcp_tool_grants(&self, server_id: &McpServerId, grants: Vec<McpToolGrant>) -> Result<()>`
  - `McpToolGrantStorePort::list_mcp_tool_grants(&self, server_id: &McpServerId) -> Result<Vec<McpToolGrant>>`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs` 的 grant 测试之后追加：

```rust
#[tokio::test]
async fn sqlite_mcp_tool_grant_replaces_whole_server_set() -> Result<()> {
    let db_url = temp_sqlite_database_url("mcp-tool-grant-replace");
    let store = SqliteRuntimeStateStore::connect(&db_url).await?;
    let server_id = McpServerId::new("patcher")?;
    let grant = |tool: &str| {
        McpToolGrant::mutation(
            server_id.clone(),
            tool.to_owned(),
            McpToolRiskClass::WriteWorkspace,
            Some("WORKSPACE_WRITE".to_owned()),
            "src",
            "no_external_access",
            4096,
            8192,
            "single_use",
            None,
            "policy-v1",
        )
    };
    store
        .replace_mcp_tool_grants(
            &server_id,
            vec![grant("mcp.patcher.write_file")?, grant("mcp.patcher.replace")?],
        )
        .await?;
    assert_eq!(store.list_mcp_tool_grants(&server_id).await?.len(), 2);

    store
        .replace_mcp_tool_grants(&server_id, vec![grant("mcp.patcher.write_file")?])
        .await?;
    let listed = store.list_mcp_tool_grants(&server_id).await?;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].normalized_tool_name(), "mcp.patcher.write_file");
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test sqlite_tool_approval_runtime_smoke sqlite_mcp_tool_grant_replaces_whole_server_set`
Expected: FAIL，方法不存在。

- [ ] **Step 3: 扩展端口**

在 `McpToolGrantStorePort` 中追加：

```rust
    async fn replace_mcp_tool_grants(
        &self,
        server_id: &McpServerId,
        grants: Vec<McpToolGrant>,
    ) -> Result<()>;

    async fn list_mcp_tool_grants(&self, server_id: &McpServerId) -> Result<Vec<McpToolGrant>>;
```

- [ ] **Step 4: 实现 SQLite 事务**

在 `crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs` 的 impl 中追加：

```rust
    async fn replace_mcp_tool_grants(
        &self,
        server_id: &McpServerId,
        grants: Vec<McpToolGrant>,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM mcp_tool_grants WHERE server_id = ?1")
            .bind(server_id.as_str())
            .execute(&mut *tx)
            .await?;
        let updated_at = time::OffsetDateTime::now_utc()
            .format(&time::format_description::well_known::Rfc3339)?;
        for grant in grants {
            sqlx::query(
                r#"
                INSERT INTO mcp_tool_grants(server_id, normalized_tool_name, grant_json, updated_at)
                VALUES (?1, ?2, ?3, ?4)
                "#,
            )
            .bind(grant.server_id().as_str())
            .bind(grant.normalized_tool_name())
            .bind(serde_json::to_string(&grant)?)
            .bind(&updated_at)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    async fn list_mcp_tool_grants(&self, server_id: &McpServerId) -> Result<Vec<McpToolGrant>> {
        let rows = sqlx::query(
            "SELECT grant_json FROM mcp_tool_grants WHERE server_id = ?1 ORDER BY normalized_tool_name",
        )
        .bind(server_id.as_str())
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter()
            .map(|row| serde_json::from_str(row.get::<&str, _>("grant_json")).map_err(Into::into))
            .collect()
    }
```

- [ ] **Step 5: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test sqlite_tool_approval_runtime_smoke`
Expected: PASS。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-ports/src/mcp_tool_grant_store.rs crates/zen-agent-adapters/src/sqlite/mcp_tool_grant_store.rs crates/zen-agent-adapters/tests/sqlite_tool_approval_runtime_smoke.rs
git commit -m "feat(mcp): replace and list mutation grants per server"
```

### Task 4: grant 的 config digest 绑定与规划器

**Files:**
- Modify: `crates/zen-agent-domain/src/tool_registry.rs`
- Create: `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool.rs`（注册模块）
- Test: 新建文件内 `#[cfg(test)]`

**Interfaces:**
- Consumes: Task 1/2 的配置；Task 3 的存储
- Produces:
  - `McpToolGrant::with_config_digest(self, digest: impl Into<String>) -> Result<Self>`、`config_digest(&self) -> Option<&str>`
  - `plan_mutation_grants(config, config_digest, policy_revision, edition, now, available_tools) -> Result<Vec<McpToolGrant>>`
  - `MutationGrantEdition::{PersonalLocal, TeamOrRemote}`

- [ ] **Step 1: 写失败测试**

在新建的 `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs` 末尾写测试：

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::operator::{McpMutationGrantOperatorInput, McpOperatorConfigInput};
    use std::collections::BTreeSet;
    use time::OffsetDateTime;

    fn config(grants: Vec<McpMutationGrantOperatorInput>) -> McpOperatorConfigInput {
        McpOperatorConfigInput {
            server_id: "patcher".to_owned(),
            read_only: false,
            mutation_scope: Some("src".to_owned()),
            mutation_grants: grants,
            ..McpOperatorConfigInput::default()
        }
    }

    fn grant(tool: &str) -> McpMutationGrantOperatorInput {
        McpMutationGrantOperatorInput {
            tool: tool.to_owned(),
            risk_class: "write_workspace".to_owned(),
            max_input_bytes: 65_536,
            max_output_bytes: 65_536,
            expires_at: None,
        }
    }

    #[test]
    fn plans_one_grant_per_configured_tool() -> anyhow::Result<()> {
        let available = BTreeSet::from(["write_file".to_owned(), "search".to_owned()]);
        let config_digest = crate::mcp::operator::format_sha256("patcher-config");
        let grants = plan_mutation_grants(
            &config(vec![grant("write_file")]),
            &config_digest,
            "trust-v1",
            MutationGrantEdition::PersonalLocal,
            OffsetDateTime::now_utc(),
            &available,
        )?;
        assert_eq!(grants.len(), 1);
        assert_eq!(grants[0].normalized_tool_name(), "mcp.patcher.write_file");
        assert_eq!(grants[0].workspace_scope(), Some("src"));
        assert_eq!(grants[0].approval_mode(), Some("single_use"));
        assert_eq!(grants[0].config_digest(), Some(config_digest.as_str()));
        Ok(())
    }

    #[test]
    fn team_edition_and_missing_tools_fail_closed() {
        let available = BTreeSet::from(["write_file".to_owned()]);
        let config = config(vec![grant("write_file")]);
        let config_digest = crate::mcp::operator::format_sha256("patcher-config");
        assert_eq!(
            plan_mutation_grants(
                &config,
                &config_digest,
                "trust-v1",
                MutationGrantEdition::TeamOrRemote,
                OffsetDateTime::now_utc(),
                &available,
            )
            .unwrap_err()
            .to_string(),
            "mcp.mutation.personal_edition_required"
        );
        assert_eq!(
            plan_mutation_grants(
                &config,
                &config_digest,
                "trust-v1",
                MutationGrantEdition::PersonalLocal,
                OffsetDateTime::now_utc(),
                &BTreeSet::new(),
            )
            .unwrap_err()
            .to_string(),
            "mcp.mutation.grant_tool_missing"
        );
    }
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib mcp_mutation`
Expected: FAIL，模块不存在。

- [ ] **Step 3: 领域层增加 config digest 绑定**

在 `crates/zen-agent-domain/src/tool_registry.rs` 的 `McpToolGrant` 中追加字段：

```rust
    #[serde(default, skip_serializing_if = "Option::is_none")]
    config_digest: Option<String>,
```

在 `McpToolGrant::new` 的 `Self { .. }` 中追加 `config_digest: None,`，并新增方法：

```rust
    pub fn config_digest(&self) -> Option<&str> {
        self.config_digest.as_deref()
    }

    pub fn with_config_digest(mut self, digest: impl Into<String>) -> Result<Self> {
        let digest = digest.into();
        ensure!(
            digest.len() == 71
                && digest.starts_with("sha256:")
                && digest[7..].bytes().all(|byte| byte.is_ascii_hexdigit()),
            "config digest must be a sha256 value"
        );
        self.config_digest = Some(digest);
        Ok(self)
    }
```

- [ ] **Step 4: 实现规划器**

创建 `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs`：

```rust
use std::collections::BTreeSet;

use anyhow::{ensure, Result};
use time::OffsetDateTime;
use zen_agent_domain::{McpServerId, McpToolGrant, McpToolRiskClass};

use crate::mcp::operator::McpOperatorConfigInput;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MutationGrantEdition {
    PersonalLocal,
    TeamOrRemote,
}

pub(crate) fn plan_mutation_grants(
    config: &McpOperatorConfigInput,
    config_digest: &str,
    policy_revision: &str,
    edition: MutationGrantEdition,
    now: OffsetDateTime,
    available_tools: &BTreeSet<String>,
) -> Result<Vec<McpToolGrant>> {
    if config.mutation_grants.is_empty() {
        return Ok(Vec::new());
    }
    ensure!(
        edition == MutationGrantEdition::PersonalLocal,
        "mcp.mutation.personal_edition_required"
    );
    let server_id = McpServerId::new(config.server_id.clone())?;
    let scope = config
        .mutation_scope
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow::anyhow!("mcp.config.mutation_scope_invalid"))?;
    let mut grants = Vec::with_capacity(config.mutation_grants.len());
    for entry in &config.mutation_grants {
        ensure!(
            available_tools.contains(&entry.tool),
            "mcp.mutation.grant_tool_missing"
        );
        ensure!(
            entry.risk_class == "write_workspace",
            "mcp.config.mutation_risk_not_grantable"
        );
        if let Some(expires_at) = entry.expires_at.as_deref() {
            let parsed =
                OffsetDateTime::parse(expires_at, &time::format_description::well_known::Rfc3339)?;
            ensure!(parsed > now, "mcp.tool.grant_expired");
        }
        let grant = McpToolGrant::mutation(
            server_id.clone(),
            server_id.normalized_tool_name(&entry.tool)?,
            McpToolRiskClass::WriteWorkspace,
            Some("WORKSPACE_WRITE".to_owned()),
            scope,
            "no_external_access",
            usize::try_from(entry.max_input_bytes)?,
            usize::try_from(entry.max_output_bytes)?,
            "single_use",
            entry.expires_at.clone(),
            policy_revision,
        )?
        .with_config_digest(config_digest)?;
        grants.push(grant);
    }
    grants.sort_by(|left, right| {
        left.normalized_tool_name()
            .cmp(right.normalized_tool_name())
    });
    Ok(grants)
}
```

在 `crates/zen-agent-app/src/app/services/tool.rs` 的模块声明中加入：

```rust
mod mcp_mutation;
```

- [ ] **Step 5: 运行测试确认通过**

Run: `cargo test -p zen-agent-app --lib mcp_mutation`
Expected: PASS。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-domain/src/tool_registry.rs crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs crates/zen-agent-app/src/app/services/tool.rs
git commit -m "feat(mcp): plan mutation grants with config digest binding"
```

### Milestone M1 验收门槛

- `cargo test -p zen-agent-adapters --test mcp_config_smoke` 全绿。
- `cargo test -p zen-agent-adapters --test sqlite_tool_approval_runtime_smoke` 全绿。
- `cargo test -p zen-agent-app --lib mcp_mutation` 全绿。
- 旧配置（无新字段）解析结果与 HEAD 一致：`cargo test -p zen-agent-adapters --test mcp_config_smoke` 既有用例不改动仍通过。

---

## Milestone M2：物化与投影

### Task 5: `__connect` 物化 grant

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/process.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool/admission_gate.rs`（新增 `materialize_mcp_mutation_grants`，或放在 `mcp_mutation.rs` 的 impl 中）
- Test: `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs` 单元测试 + `crates/zen-agent-app/tests/mcp_operator_workflow_smoke.rs`

**Interfaces:**
- Consumes: `plan_mutation_grants`、`McpToolGrantStorePort::replace_mcp_tool_grants`
- Produces: `ToolService::materialize_mcp_mutation_grants(&self, session, config, trust, available_raw_tool_names) -> Result<()>`；失败码 `mcp.mutation.personal_edition_required`、`mcp.mutation.grant_tool_missing`、`mcp.mutation.grant_store_unavailable`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs` 的测试模块追加：

```rust
    #[test]
    fn non_personal_session_is_rejected_before_store_write() {
        let local = zen_agent_domain::UserId::local_single_user().0;
        assert_eq!(
            edition_for_owner("user-123", false),
            MutationGrantEdition::TeamOrRemote
        );
        assert_eq!(
            edition_for_owner(&local, true),
            MutationGrantEdition::TeamOrRemote
        );
        assert_eq!(
            edition_for_owner(&local, false),
            MutationGrantEdition::PersonalLocal
        );
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib mcp_mutation`
Expected: FAIL，`edition_for_owner` 不存在。

- [ ] **Step 3: 增加 edition 辅助与物化方法**

在 `mcp_mutation.rs` 中加入：

```rust
pub(crate) fn edition_for_owner(owner_id: &str, project_present: bool) -> MutationGrantEdition {
    if owner_id == zen_agent_domain::UserId::local_single_user().0.as_str() && !project_present {
        MutationGrantEdition::PersonalLocal
    } else {
        MutationGrantEdition::TeamOrRemote
    }
}
```

在 `mcp_mutation.rs` 中加入 async 物化入口：

```rust
pub(crate) async fn materialize(
    store: &dyn zen_agent_ports::McpToolGrantStorePort,
    config: &McpOperatorConfigInput,
    config_digest: &str,
    policy_revision: &str,
    edition: MutationGrantEdition,
    available_tools: &BTreeSet<String>,
) -> Result<()> {
    let server_id = McpServerId::new(config.server_id.clone())?;
    if config.mutation_grants.is_empty() {
        // 配置删除 grant 后，重连即整组撤销。
        store
            .replace_mcp_tool_grants(&server_id, Vec::new())
            .await?;
        return Ok(());
    }
    let grants = plan_mutation_grants(
        config,
        config_digest,
        policy_revision,
        edition,
        OffsetDateTime::now_utc(),
        available_tools,
    )?;
    store.replace_mcp_tool_grants(&server_id, grants).await
}
```

在 `ToolService`（`admission_gate.rs`）中加入：

```rust
    pub(crate) async fn materialize_mcp_mutation_grants(
        &self,
        session: &zen_agent_domain::SessionRecord,
        config: &crate::mcp::operator::McpOperatorConfigInput,
        trust: &str,
        available_raw_tool_names: &std::collections::BTreeSet<String>,
    ) -> Result<()> {
        let Some(store) = self.deps.mcp_tool_grants.as_deref() else {
            if config.mutation_grants.is_empty() {
                return Ok(());
            }
            return Err(anyhow!("mcp.mutation.grant_store_unavailable"));
        };
        let config_digest = crate::mcp::operator::digest_mcp_config(config);
        let edition = super::mcp_mutation::edition_for_owner(
            session.owner_id.0.as_str(),
            session.project_id.is_some(),
        );
        super::mcp_mutation::materialize(
            store,
            config,
            &config_digest,
            trust,
            edition,
            available_raw_tool_names,
        )
        .await
    }
```

- [ ] **Step 4: 在两条 `__connect` 路径调用**

`process.rs` 的 `(ProcessOperationKind::McpStdioServer, ExecutionMode::ProcessSession)` 分支：在 `initialize_mcp_stdio_session(...)` 之后、返回前插入：

```rust
                let available = bridge
                    .ready_mcp_stdio_tools(&context, plan.tool_descriptor_digest())
                    .await?
                    .into_iter()
                    .filter_map(|tool| {
                        tool.name
                            .strip_prefix(&format!("mcp.{}.", context.server_id))
                            .map(str::to_owned)
                    })
                    .collect::<std::collections::BTreeSet<_>>();
                self.materialize_mcp_mutation_grants(&session, &config, &trust, &available)
                    .await?;
```

`session_mcp.rs` 的 `__connect` 分支：在 `descriptors` 收集完、`descriptors.retain(...)` 之前插入（并确保文件顶部有 `use std::collections::BTreeSet;`）：

```rust
                let available = descriptors
                    .iter()
                    .map(|descriptor| descriptor.name.clone())
                    .collect::<BTreeSet<_>>();
                self.materialize_mcp_mutation_grants(
                    session,
                    &config,
                    &trust,
                    &available,
                )
                .await?;
```

- [ ] **Step 5: 运行测试**

Run: `cargo test -p zen-agent-app --lib mcp_mutation`
Expected: PASS。
Run: `cargo check -p zen-agent-app`
Expected: 通过。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/app/services/tool/mcp_mutation.rs crates/zen-agent-app/src/app/services/tool/admission_gate.rs crates/zen-agent-app/src/app/services/tool/container_dispatcher/process.rs crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs
git commit -m "feat(mcp): materialize write grants on approved connect"
```

### Task 6: grant-aware catalog 归一化

**Files:**
- Modify: `crates/zen-agent-adapters/src/mcp_catalog.rs`
- Test: `crates/zen-agent-adapters/tests/mcp_catalog_smoke.rs`

**Interfaces:**
- Consumes: 无
- Produces:
  - `normalize_mcp_catalog_with_grants(input, mutation_tool_names: &BTreeSet<String>) -> Result<NormalizedMcpCatalog>`
  - 写工具 `ToolSpec`：`permission_level = Write`、`risk_class = WriteWorkspace`、`scope = ModelVisible`、`availability = Available`
  - 未授权写工具保持 `InternalOnly + Disabled`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-adapters/tests/mcp_catalog_smoke.rs` 末尾追加：

```rust
#[test]
fn mcp_catalog_grants_visibility_only_to_authorized_write_tools() -> Result<()> {
    use std::collections::BTreeSet;
    use zen_agent_adapters::normalize_mcp_catalog_with_grants;
    use zen_agent_domain::{ToolAvailability, ToolPermissionLevel, ToolRiskClass, ToolScope};

    let input = || McpCatalogInput {
        server_id: "patcher".to_owned(),
        display_name: "Patcher".to_owned(),
        transport: "stdio".to_owned(),
        enabled: true,
        connection_state: "ready".to_owned(),
        trust_state: Some("trusted".to_owned()),
        credential_refs: Vec::new(),
        resources: Vec::new(),
        tools: vec![
            McpToolDescriptor {
                name: "write_file".to_owned(),
                description: "Write".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
            },
            McpToolDescriptor {
                name: "replace".to_owned(),
                description: "Replace".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
            },
        ],
    };
    let catalog = normalize_mcp_catalog_with_grants(
        input(),
        &BTreeSet::from(["write_file".to_owned()]),
    )?;
    let write = catalog
        .source
        .tools
        .iter()
        .find(|tool| tool.name == "mcp.patcher.write_file")
        .expect("granted tool");
    assert_eq!(write.permission_level, ToolPermissionLevel::Write);
    assert_eq!(write.risk_class, Some(ToolRiskClass::WriteWorkspace));
    assert_eq!(write.scope, ToolScope::ModelVisible);
    assert_eq!(write.availability, ToolAvailability::Available);
    let hidden = catalog
        .source
        .tools
        .iter()
        .find(|tool| tool.name == "mcp.patcher.replace")
        .expect("ungranted tool");
    assert_eq!(hidden.scope, ToolScope::InternalOnly);
    assert_eq!(hidden.availability, ToolAvailability::Disabled);
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test mcp_catalog_smoke mcp_catalog_grants_visibility_only_to_authorized_write_tools`
Expected: FAIL，函数不存在。

- [ ] **Step 3: 实现 grant-aware 归一化**

在 `mcp_catalog.rs` 中把 `normalize_mcp_catalog` 改为委托：

```rust
pub fn normalize_mcp_catalog(input: McpCatalogInput) -> Result<NormalizedMcpCatalog> {
    normalize_mcp_catalog_with_grants(input, &std::collections::BTreeSet::new())
}

pub fn normalize_mcp_catalog_with_grants(
    input: McpCatalogInput,
    mutation_tool_names: &std::collections::BTreeSet<String>,
) -> Result<NormalizedMcpCatalog> {
    // 原函数体；tools.map 时传 granted:
    // let granted = mutation_tool_names.contains(&descriptor.name);
    // normalize_tool(&server_id, descriptor, available, sandbox_capability.clone(), granted)
}
```

`normalize_tool` 增加参数并改写判定：

```rust
fn normalize_tool(
    server_id: &McpServerId,
    descriptor: McpToolDescriptor,
    server_available: bool,
    sandbox_capability: String,
    mutation_granted: bool,
) -> Result<ToolSpec> {
    ensure!(
        descriptor.input_schema_json.len() <= 16 * 1024,
        "mcp.schema.too_large"
    );
    let read_only = descriptor.read_only;
    let visible = server_available && (read_only || mutation_granted);
    let risk_class = if mutation_granted {
        zen_agent_domain::ToolRiskClass::WriteWorkspace
    } else if sandbox_capability == "mcp_stdio" {
        zen_agent_domain::ToolRiskClass::ExecuteProcess
    } else {
        zen_agent_domain::ToolRiskClass::ExternalMutation
    };
    let mut spec = ToolSpec::native(
        server_id.normalized_tool_name(&descriptor.name)?,
        descriptor.description,
        ToolInputSchema::from_json_schema(serde_json::from_str(&descriptor.input_schema_json)?)?,
    )
    .with_backend(if sandbox_capability == "mcp_stdio" {
        ToolBackend::McpStdio
    } else {
        ToolBackend::Mcp
    })
    .with_risk_class(risk_class)
    .with_category(ToolCategory::Integration)
    .with_permission_level(if read_only {
        ToolPermissionLevel::Read
    } else {
        ToolPermissionLevel::Write
    })
    .with_toolset(server_id.source_name())
    .with_required_sandbox_capabilities(vec![sandbox_capability])
    .with_requires_approval_hint(true)
    .with_max_result_bytes(Some(64 * 1024))
    .with_default_compaction_rule("mcp_tool_result_summary")
    .with_concurrency_safe(false);
    spec.source = ToolSource::Mcp;
    if visible {
        spec = spec.with_scope(ToolScope::ModelVisible);
    } else {
        spec = spec
            .with_scope(ToolScope::InternalOnly)
            .with_availability(ToolAvailability::Disabled);
    }
    Ok(spec)
}
```

在 `crates/zen-agent-adapters/src/lib.rs` 的 `mcp_catalog` 导出中追加 `normalize_mcp_catalog_with_grants`。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test mcp_catalog_smoke`
Expected: PASS（既有只读用例不变）。

- [ ] **Step 5: 提交**

```bash
git add -- crates/zen-agent-adapters/src/mcp_catalog.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/mcp_catalog_smoke.rs
git commit -m "feat(mcp): project granted write tools into the catalog"
```

### Task 7: 会话连接投影与写配置校验

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs`
- Modify: `crates/zen-agent-app/src/app/services/tool/container_dispatcher/catalog_resolver.rs`
- Test: `crates/zen-agent-app/tests/mcp_operator_workflow_smoke.rs`（新增用例）或 `crates/zen-agent-app/src/app/services/tool/tests.rs`

**Interfaces:**
- Consumes: Task 5 物化、Task 6 归一化
- Produces: `__connect` 后 `entry.tools` 含已授权写工具；写 config 强制走 bridge

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-app/src/app/services/tool/tests.rs` 末尾追加：

```rust
#[test]
fn write_config_routes_to_bridge_even_with_session_workspace() {
    assert!(crate::app::services::tool::requires_bridge_route(true, 1));
    assert!(crate::app::services::tool::requires_bridge_route(false, 0));
    assert!(!crate::app::services::tool::requires_bridge_route(true, 0));
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib write_config_routes_to_bridge_even_with_session_workspace`
Expected: FAIL，函数不存在。

- [ ] **Step 3: 实现路由判定并接入**

在 `catalog_resolver.rs` 中加入：

```rust
pub(crate) fn requires_bridge_route(
    session_workspace_present: bool,
    mutation_grant_count: usize,
) -> bool {
    mutation_grant_count > 0 || !session_workspace_present
}
```

在 `crates/zen-agent-app/src/app/services/tool.rs` 中导出：

```rust
pub(crate) use self::catalog_resolver::requires_bridge_route;
```

在 `registered_tools_for_session` 中把：

```rust
                if self.session_workspace.is_some() {
                    tools.extend(
                        self.ready_session_mcp_tools(session, &config, &trust)
                            .await?,
                    );
                } else if let Some(bridge) = &self.deps.sandbox_process_bridge {
```

改为：

```rust
                if self.session_workspace.is_some()
                    && !requires_bridge_route(
                        true,
                        config.mutation_grants.len(),
                    )
                {
                    tools.extend(
                        self.ready_session_mcp_tools(session, &config, &trust)
                            .await?,
                    );
                } else if let Some(bridge) = &self.deps.sandbox_process_bridge {
```

若写 config 且 bridge 为 `None`，该 server 不投影任何工具（现有 `if let` 分支自然跳过）。

- [ ] **Step 4: 修改 `__connect` 内的筛选与归一化**

在 `session_mcp.rs` 的 `__connect` 分支中（确保文件顶部有 `use std::collections::BTreeSet;`），把：

```rust
                descriptors.retain(|t| {
                    config.allowed_tool_names.contains(&t.name)
                        && !matches!(t.name.as_str(), "__connect" | "__disconnect")
                        && (t.read_only || config.operator_attest_read_only)
                });
                for descriptor in &mut descriptors {
                    descriptor.read_only = true;
                }
                let catalog = zen_agent_adapters::normalize_mcp_catalog(McpCatalogInput {
```

改为：

```rust
                let mutation_tools = config
                    .mutation_grants
                    .iter()
                    .map(|grant| grant.tool.clone())
                    .collect::<BTreeSet<_>>();
                descriptors.retain(|t| {
                    config.allowed_tool_names.contains(&t.name)
                        && !matches!(t.name.as_str(), "__connect" | "__disconnect")
                        && (t.read_only
                            || config.operator_attest_read_only
                            || mutation_tools.contains(&t.name))
                });
                let catalog = zen_agent_adapters::normalize_mcp_catalog_with_grants(
                    McpCatalogInput {
```

并把该调用结尾的 `})?;` 改为 `},
                    &mutation_tools,
                )?;`。

同时把 `execute_session_mcp` 中的配置校验：

```rust
        ensure_mcp(
            config.enabled
                && config.transport == "stdio"
                && config.read_only
                && config.credential_env_keys.is_empty()
```

改为：

```rust
        ensure_mcp(
            config.enabled
                && config.transport == "stdio"
                && (config.read_only || !config.mutation_grants.is_empty())
                && config.credential_env_keys.is_empty()
```

- [ ] **Step 5: 运行测试**

Run: `cargo test -p zen-agent-app --lib write_config_routes_to_bridge_even_with_session_workspace`
Expected: PASS。
Run: `cargo check -p zen-agent-app`
Expected: 通过。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs crates/zen-agent-app/src/app/services/tool/container_dispatcher/catalog_resolver.rs crates/zen-agent-app/src/app/services/tool/tests.rs
git commit -m "feat(mcp): show granted write tools and route them to the bridge"
```

### Milestone M2 验收门槛

- 写 config 在 `__connect` 后能被 `ready_session_mcp_tools` / `ready_mcp_stdio_tools` 返回，且 `permission_level = Write`。
- 未授权写工具仍 `InternalOnly + Disabled`。
- 只读 server 的投影结果与 HEAD 一致（Task 6 既有测试不改动通过）。

---

## Milestone M3：策略与审批

### Task 8: 修正 grant 写调用的风险下限

**Files:**
- Modify: `crates/zen-agent-adapters/src/policy/toml_risk_policy.rs:171-184`
- Test: `crates/zen-agent-adapters/tests/team_risk_policy.rs`

**Interfaces:**
- Consumes: `ToolPolicyRequest.mcp_risk_class/mcp_grant_verified`（已存在）
- Produces: `Mcp/McpStdio + write_workspace + grant_verified` 的风险下限为 `WriteWorkspace`，不是 `ExecuteProcess/ExternalMutation`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-adapters/tests/team_risk_policy.rs` 末尾追加：

```rust
#[tokio::test]
async fn granted_mcp_workspace_write_keeps_its_risk_floor() -> anyhow::Result<()> {
    use zen_agent_domain::{PolicyDecisionOutcome, ToolPolicyRequest};
    let mut request = ToolPolicyRequest::for_tool(
        "ws".to_owned(),
        "session".to_owned(),
        "task".to_owned(),
        "mcp.patcher.write_file".to_owned(),
        1,
    );
    request.mcp_risk_class = Some("write_workspace".to_owned());
    request.mcp_grant_verified = true;
    // 该测试只验证下限抬升逻辑，不关心完整策略配置：
    let risk = zen_agent_adapters::mcp_write_risk_floor(&request);
    assert_eq!(risk, Some(zen_agent_domain::ToolRiskClass::WriteWorkspace));
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test team_risk_policy granted_mcp_workspace_write_keeps_its_risk_floor`
Expected: FAIL，函数不存在。

- [ ] **Step 3: 提取纯函数并接入**

在 `toml_risk_policy.rs` 中加入：

```rust
pub fn mcp_write_risk_floor(
    request: &zen_agent_domain::ToolPolicyRequest,
) -> Option<zen_agent_domain::ToolRiskClass> {
    (request.mcp_grant_verified
        && request.mcp_risk_class.as_deref() == Some("write_workspace")
        && matches!(
            request.registered_backend,
            Some(zen_agent_domain::ToolBackend::Mcp | zen_agent_domain::ToolBackend::McpStdio)
        ))
    .then_some(zen_agent_domain::ToolRiskClass::WriteWorkspace)
}
```

把 `evaluate_tool_request` 中的：

```rust
        let floor = match backend {
            ToolBackend::Mcp => Risk::ExternalMutation,
            ToolBackend::McpStdio
            | ToolBackend::LocalPluginExecutable
            | ToolBackend::LocalSkillExecutable => Risk::ExecuteProcess,
            _ if request.tool_name == "native.shell.run" => Risk::ExecuteProcess,
            _ => Risk::ReadWorkspace,
        };
```

改为：

```rust
        let floor = if let Some(risk) = mcp_write_risk_floor(&request) {
            risk
        } else {
            match backend {
                ToolBackend::Mcp => Risk::ExternalMutation,
                ToolBackend::McpStdio
                | ToolBackend::LocalPluginExecutable
                | ToolBackend::LocalSkillExecutable => Risk::ExecuteProcess,
                _ if request.tool_name == "native.shell.run" => Risk::ExecuteProcess,
                _ => Risk::ReadWorkspace,
            }
        };
```

在 `crates/zen-agent-adapters/src/lib.rs` 导出 `mcp_write_risk_floor`。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test team_risk_policy`
Expected: PASS。

- [ ] **Step 5: 提交**

```bash
git add -- crates/zen-agent-adapters/src/policy/toml_risk_policy.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/team_risk_policy.rs
git commit -m "fix(mcp): keep granted workspace writes at the workspace risk floor"
```

### Task 9: 审批绑定携带 grant scope，校验 stale，且强制 Once

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/tool/admission_gate.rs`
- Modify: `crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs`
- Test: `crates/zen-agent-app/src/app/services/tool/tests.rs`

**Interfaces:**
- Consumes: `resolve_mcp_mutation_grant`、`McpToolGrant`
- Produces:
  - `resolve_mcp_mutation_grant` 返回 `(verified, reason, risk, Option<McpToolGrant>)`
  - `McpMutationApprovalMetadata.preview_summary_json` 含 `workspace_scope`、`risk_class`
  - 审批合法 scope 仅 `Once`，否则 `mcp.tool.approval_scopes_unavailable`

- [ ] **Step 1: 写失败测试**

在 `crates/zen-agent-app/src/app/services/tool/tests.rs` 末尾追加：

```rust
#[test]
fn mcp_mutation_preview_includes_grant_scope() {
    let metadata = super::admission_gate::build_mcp_mutation_approval_metadata(
        "ws",
        "mcp.patcher.write_file",
        r#"{"path":"src/main.rs","content":"x"}"#,
        Some("src"),
    )
    .expect("metadata");
    assert!(metadata
        .preview_summary_json
        .contains("\"workspace_scope\":\"src\""));
    assert!(metadata
        .preview_summary_json
        .contains("\"risk_class\":\"write_workspace\""));
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib mcp_mutation_preview_includes_grant_scope`
Expected: FAIL，函数参数数量不匹配。

- [ ] **Step 3: 让 grant 解析返回 grant 并检查 stale**

把 `resolve_mcp_mutation_grant` 的签名改为：

```rust
    pub(crate) async fn resolve_mcp_mutation_grant(
        &self,
        workspace_id: &str,
        normalized_tool_name: &str,
        input_json: &str,
    ) -> Result<(
        bool,
        Option<String>,
        Option<McpToolRiskClass>,
        Option<zen_agent_domain::McpToolGrant>,
    )>
```

并把所有 `return Ok((...))` 改为四元组（无 grant 时最后一个元素为 `None`，有 grant 时为 `Some(grant.clone())`）。在 `Ok((true, None, Some(grant.risk_class())))` 之前加入 stale 校验：

```rust
        let (config, trust) = self
            .stdio_config(workspace_id, grant.server_id().as_str())
            .await
            .map_err(|_| anyhow!("mcp.tool.grant_stale"))?;
        let config_digest = crate::mcp::operator::digest_mcp_config(&config);
        if grant.config_digest() != Some(config_digest.as_str())
            || grant.policy_revision() != Some(trust.as_str())
        {
            return Ok((
                false,
                Some("mcp.tool.grant_stale".to_owned()),
                Some(grant.risk_class()),
                Some(grant.clone()),
            ));
        }
```

两个调用点（`admission_gate.rs` 第 625 行与第 646 行）改为解构四元组，并把 grant 保存在 `resolved_grant`：

```rust
                let (verified, reason, grant_risk, grant) = self
                    .resolve_mcp_mutation_grant(&session.workspace_id, &tool_name, &input_json)
                    .await?;
                resolved_grant = grant;
```

`resolved_grant` 声明为 `let mut resolved_grant: Option<zen_agent_domain::McpToolGrant> = None;`，放在 `policy_request` 构造之前。

- [ ] **Step 4: 扩展预览摘要**

把 `build_mcp_mutation_approval_metadata` 改为接收可选 scope：

```rust
pub(crate) fn build_mcp_mutation_approval_metadata(
    workspace_id: &str,
    normalized_tool_name: &str,
    input_json: &str,
    workspace_scope: Option<&str>,
) -> Result<McpMutationApprovalMetadata> {
```

在 `let preview = build_mcp_mutation_preview(&sanitized_input_json)?;` 之后插入：

```rust
    let mut preview_summary: serde_json::Value = serde_json::from_str(&preview.summary_json)?;
    if let Some(scope) = workspace_scope {
        preview_summary["workspace_scope"] = serde_json::json!(scope);
        preview_summary["risk_class"] = serde_json::json!("write_workspace");
    }
    let preview_summary_json = serde_json::to_string(&preview_summary)?;
```

并把返回结构中的 `preview_summary_json: preview.summary_json` 改为 `preview_summary_json`。

调用点改为：

```rust
                let metadata = build_mcp_mutation_approval_metadata(
                    &session.workspace_id,
                    &tool_prompt.requested_tool_name,
                    &tool_prompt.input_json,
                    resolved_grant
                        .as_ref()
                        .and_then(|grant| grant.workspace_scope()),
                )?;
```

- [ ] **Step 5: 强制 Once 的显式断言**

在 `policy_tool_approval_handoff.rs` 的 `request_policy_tool_approval` 中，`record.validate(&self.ttl_policy)?;` 之后加入：

```rust
        if input.mcp_approval_binding_digest.is_some()
            && record.legal_scopes != BTreeSet::from([ApprovalScope::Once])
        {
            bail!("mcp.tool.approval_scopes_unavailable");
        }
```

- [ ] **Step 6: 运行测试**

Run: `cargo test -p zen-agent-app --lib mcp_mutation_preview_includes_grant_scope`
Expected: PASS。
Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`
Expected: PASS。

- [ ] **Step 7: 提交**

```bash
git add -- crates/zen-agent-app/src/app/services/tool/admission_gate.rs crates/zen-agent-app/src/app/policy_tool_approval_handoff.rs crates/zen-agent-app/src/app/services/tool/tests.rs
git commit -m "feat(mcp): bind grant scope into mutation approval preview"
```

### Milestone M3 验收门槛

- grant 写调用的 policy 决策为 `RequireApproval`，风险类为 `WorkspaceWrite`，不带 `ExecuteProcess` 附加要求。
- 审批绑定包含 `workspace_scope` 与 `risk_class`；合法 scope 仅 `Once`。
- 无 grant 的 MCP 写调用稳定 deny，不被审批放行。

---

## Milestone M4：沙箱执行

### Task 10: scope 子树 rw 挂载

**Files:**
- Modify: `crates/zen-agent-app/src/app/mcp_stdio_admission.rs`
- Test: 同文件 `#[cfg(test)] mod tests`

**Interfaces:**
- Consumes: `McpOperatorConfigInput.mutation_scope/mutation_grants`
- Produces: `StdioDescriptor.workspace_mounts: Vec<MountRule>`；写模式挂载 `<workspace>/<scope>` → `/workspace/<scope>` RW

- [ ] **Step 1: 写失败测试**

在 `mcp_stdio_admission.rs` 的测试模块追加：

```rust
    #[test]
    fn write_mode_mounts_only_the_granted_scope() {
        let workspace = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(workspace.path().join("bundle")).unwrap();
        std::fs::create_dir_all(workspace.path().join("src")).unwrap();
        std::fs::write(workspace.path().join("src/main.rs"), b"x").unwrap();
        let mut config = crate::app::sandbox_process_bridge_tests::stdio_test_config();
        config.read_only = false;
        config.mutation_scope = Some("src".to_owned());
        config.mutation_grants = vec![crate::mcp::operator::McpMutationGrantOperatorInput {
            tool: "write_file".to_owned(),
            risk_class: "write_workspace".to_owned(),
            max_input_bytes: 1024,
            max_output_bytes: 1024,
            expires_at: None,
        }];
        let mounts = mutation_mounts(&config, workspace.path()).unwrap();
        assert_eq!(mounts.len(), 1);
        assert_eq!(mounts[0].target(), "/workspace/src");
        assert_eq!(mounts[0].access(), MountAccess::ReadWrite);
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib write_mode_mounts_only_the_granted_scope`
Expected: FAIL，函数不存在。

- [ ] **Step 3: 实现挂载构造**

在 `mcp_stdio_admission.rs` 中加入：

```rust
pub(crate) fn mutation_mounts(
    config: &McpOperatorConfigInput,
    workspace: &Path,
) -> Result<Vec<MountRule>> {
    let scope = config
        .mutation_scope
        .as_deref()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| anyhow!("mcp.config.mutation_scope_invalid"))?;
    let workspace = std::fs::canonicalize(workspace)?;
    let source = if scope == "." {
        workspace.clone()
    } else {
        std::fs::canonicalize(workspace.join(scope))?
    };
    ensure!(
        source.starts_with(&workspace),
        "mcp.config.mutation_scope_invalid"
    );
    let target = if scope == "." {
        "/workspace".to_owned()
    } else {
        format!("/workspace/{}", scope.replace('\\', "/").trim_start_matches("./"))
    };
    let digest = SecurityDigest::parse({
        let mut hasher = Sha256::new();
        hasher.update(digest_mcp_config(config).as_bytes());
        format!("sha256:{:x}", hasher.finalize())
    })?;
    let display = source.to_string_lossy().replace('\\', "/");
    let binding = ResourceBinding::new(display, ResourceIdentity::session_container(digest))?;
    Ok(vec![MountRule::new(
        binding,
        &target,
        MountAccess::ReadWrite,
        None,
        None,
    )?])
}
```

- [ ] **Step 4: 接入 `StdioDescriptor` 与 `prepare`**

`StdioDescriptor` 增加：

```rust
    pub workspace_mounts: Vec<MountRule>,
```

在 `descriptor` 返回前构造：

```rust
    let workspace_mounts = if config.mutation_grants.is_empty() {
        vec![MountRule::new(
            binding(&root, tree.clone())?,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )?]
    } else {
        mutation_mounts(config, workspace)?
    };
```

注意：`binding(&root, tree)` 已被用于 `root` 字段，`tree` 需在移动前 clone；`workspace` 参数在函数开头已被 canonicalize，可直接传给 `mutation_mounts`。

`prepare` 中把固定挂载：

```rust
        mounts: vec![MountRule::new(
            descriptor.root,
            "/workspace",
            MountAccess::ReadOnly,
            None,
            None,
        )?],
```

改为：

```rust
        mounts: descriptor.workspace_mounts.clone(),
```

并在 `working_directory: descriptor.root.clone()` 使用 clone。

- [ ] **Step 5: 运行测试**

Run: `cargo test -p zen-agent-app --lib write_mode_mounts_only_the_granted_scope`
Expected: PASS。
Run: `cargo test -p zen-agent-app --lib mcp_stdio_admission`
Expected: PASS（既有只读 descriptor 测试）。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/app/mcp_stdio_admission.rs
git commit -m "feat(mcp): mount only the granted scope for write servers"
```

### Milestone M4 验收门槛

- 只读 config 的挂载仍是 `/workspace` RO，测试不变。
- 写 config 的挂载集合等于 `mutation_scope` 子树，且 `network=none`、read-only rootfs 不变。
- `working_directory` 与 bundle 绑定逻辑不变。

---

## Milestone M5：诊断与文档

### Task 11: inspect 证据与 reason code

**Files:**
- Modify: `crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs`（`build_mcp_check_evidence` / `snapshot_for_mcp_config`）
- Modify: `crates/zen-agent-domain/src/mcp.rs`（`McpOperatorReasonCode` 增补）
- Test: `crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs` 内的证据测试或 `crates/zen-agent-app/tests/mcp_operator_workflow_smoke.rs`

**Interfaces:**
- Consumes: Task 2 配置字段
- Produces: `mcp inspect` 的 `latest_check.evidence_json` 含 `mutation_scope`、`mutation_grants` 摘要；reason code 常量可检索

- [ ] **Step 1: 写失败测试**

在 `mcp_operator.rs` 的测试模块追加：

```rust
    #[test]
    fn mutation_evidence_summary_is_redacted_and_scoped() {
        let config = McpOperatorConfigInput {
            server_id: "patcher".to_owned(),
            mutation_scope: Some("src".to_owned()),
            mutation_grants: vec![McpMutationGrantOperatorInput {
                tool: "write_file".to_owned(),
                risk_class: "write_workspace".to_owned(),
                max_input_bytes: 1024,
                max_output_bytes: 2048,
                expires_at: Some("2027-01-01T00:00:00Z".to_owned()),
            }],
            ..McpOperatorConfigInput::default()
        };
        let summary = mutation_evidence_summary(&config);
        assert!(summary.contains("\"mutation_scope\":\"src\""));
        assert!(summary.contains("\"tool\":\"write_file\""));
        assert!(!summary.contains("secret"));
    }
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-app --lib mutation_evidence_summary_is_redacted_and_scoped`
Expected: FAIL。

- [ ] **Step 3: 实现摘要并接入证据**

在 `crates/zen-agent-app/src/mcp/operator.rs` 中加入：

```rust
pub fn mutation_evidence_summary(config: &McpOperatorConfigInput) -> String {
    let grants = config
        .mutation_grants
        .iter()
        .map(|grant| {
            serde_json::json!({
                "tool": grant.tool,
                "risk_class": grant.risk_class,
                "max_input_bytes": grant.max_input_bytes,
                "max_output_bytes": grant.max_output_bytes,
                "expires_at": grant.expires_at,
            })
        })
        .collect::<Vec<_>>();
    serde_json::json!({
        "mutation_scope": config.mutation_scope,
        "mutation_grants": grants,
        "read_only": config.read_only,
    })
    .to_string()
}
```

在 `build_mcp_check_evidence`（`mcp_operator.rs` 第 731 行起）构造 evidence JSON 时，对 `config.mutation_grants` 非空的情况加入：

```rust
            "mutation": serde_json::from_str::<serde_json::Value>(
                &crate::mcp::operator::mutation_evidence_summary(config),
            )?,
```

- [ ] **Step 4: 增补 reason code**

在 `McpOperatorReasonCode` 枚举中加入：

```rust
    MutationPersonalEditionRequired,
    MutationGrantToolMissing,
```

并在 `as_str` 中加入：

```rust
            Self::MutationPersonalEditionRequired => "mcp.mutation.personal_edition_required",
            Self::MutationGrantToolMissing => "mcp.mutation.grant_tool_missing",
```

- [ ] **Step 5: 运行测试**

Run: `cargo test -p zen-agent-app --lib mutation_evidence_summary_is_redacted_and_scoped`
Expected: PASS。
Run: `cargo test -p zen-agent-app --test mcp_operator_workflow_smoke`
Expected: PASS 或仅既有 Docker 可选用例 skip。

- [ ] **Step 6: 提交**

```bash
git add -- crates/zen-agent-app/src/mcp/operator.rs crates/zen-agent-app/src/app/services/extensions/mcp_operator.rs crates/zen-agent-domain/src/mcp.rs
git commit -m "feat(mcp): expose mutation grants in check evidence"
```

### Task 12: 运维文档

**Files:**
- Modify: `docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md`
- Create: `docs/operations/2026-12-13-zen-agent-mcp-write-known-limitations.md`
- Create: `docs/operations/2026-12-13-zen-agent-mcp-write-rollback-boundary.md`

**Interfaces:**
- Consumes: Task 1–11 的最终字段与 reason code
- Produces: operator 可照做的配置、验证、回滚步骤

- [ ] **Step 1: 在 operator guide 增加「写工具」章节**

加入以下内容（原样）：

```markdown
## Local stdio write tools (zen-personal only)

Set `read_only = false`, an exact `mutation_scope`, and one exact `[[mutation_grants]]` entry per tool with `risk_class = "write_workspace"`. Prefixes never grant write access.

1. Configure the server, then start (or reuse) a session and approve `mcp.<server>.__connect`.
2. On a successful connect, grants are materialized and bound to the current config digest and trust revision.
3. Each write call prompts with a redacted preview and a single-use approval. Approval cannot replace a missing or expired grant.
4. Changing the config, trust, or grant expiry makes the grant stale; reconnect to materialize again.

Team mode, HTTP/SSE, mobile, channel, scheduler, ACP, and subagents never see write tools.
```

- [ ] **Step 2: 创建 known limitations**

```markdown
# MCP stdio write tools — known limitations

1. Only `write_workspace` is grantable; `vcs_mutation` and `write_external` are rejected.
2. Write mode requires Docker; native sandbox backends cannot run write MCP servers.
3. `mutation_scope` is server-wide; all tools of one server share the same writable subtree.
4. Each write call requires a single-use approval; Session reuse is not available until the approval authority defines a closed MCP workspace-write grant.
5. No automatic rollback: failed tools may leave partial writes. Use git status as the rollback hint.
6. Remote `readOnlyHint` is not authoritative; operator declarations win, and hint conflicts are reported only in diagnostics.
```

- [ ] **Step 3: 创建 rollback boundary**

```markdown
# MCP stdio write tools — rollback boundary

Forward-only rollback:

1. Set `read_only = true` or delete `[[mutation_grants]]`, then restart/reconnect.
2. The next successful `__connect` replaces the server's grant set with an empty set.
3. Existing sessions lose write visibility immediately because the config digest changes.
4. Downgrading to a release without these fields fails closed: `deny_unknown_fields` rejects the new config.
5. No automatic revert of already-applied workspace writes; use the repository state to restore.
```

- [ ] **Step 4: 提交**

```bash
git add -- docs/operations/2026-06-23-zen-agent-mcp-operator-guide.md docs/operations/2026-12-13-zen-agent-mcp-write-known-limitations.md docs/operations/2026-12-13-zen-agent-mcp-write-rollback-boundary.md
git commit -m "docs(mcp): document personal stdio write tools and rollback"
```

---

## Milestone M6：端到端与回归

### Task 13: 纯链路 E2E（离线）

**Files:**
- Create: `crates/zen-agent-adapters/tests/mcp_write_chain_smoke.rs`（适配器层：config → planner → catalog → policy 决策）
- Test: 该文件

**Interfaces:**
- Consumes: Task 1、4、6、8 的公开函数
- Produces: 一条不依赖 Docker/第三方服务的离线验收链

- [ ] **Step 1: 写失败测试**

创建 `crates/zen-agent-adapters/tests/mcp_write_chain_smoke.rs`：

```rust
use std::collections::BTreeSet;

use anyhow::Result;
use zen_agent_adapters::{
    load_mcp_server_configs_from_dir, mcp_write_risk_floor, normalize_mcp_catalog_with_grants,
    McpCatalogInput,
};
use zen_agent_domain::{ToolPolicyRequest, ToolRiskClass};
use zen_agent_ports::McpToolDescriptor;

#[test]
fn write_chain_from_toml_to_policy_decision() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mcp_dir = dir.path().join(".zen-agent").join("mcp");
    std::fs::create_dir_all(&mcp_dir)?;
    std::fs::write(
        mcp_dir.join("patcher.toml"),
        r#"
server_id = "patcher"
transport = "stdio"
command = "bundle/server"
read_only = false
allowed_tool_names = ["write_file"]
mutation_scope = "src"

[[mutation_grants]]
tool = "write_file"
risk_class = "write_workspace"
"#,
    )?;
    let report = load_mcp_server_configs_from_dir(&mcp_dir)?;
    let config = &report.configs[0];
    assert!(!config.read_only);

    let catalog = normalize_mcp_catalog_with_grants(
        McpCatalogInput {
            server_id: config.server_id.clone(),
            display_name: config.display_name.clone(),
            transport: config.transport.clone(),
            enabled: true,
            connection_state: "ready".to_owned(),
            trust_state: Some("trusted".to_owned()),
            credential_refs: Vec::new(),
            tools: vec![McpToolDescriptor {
                name: "write_file".to_owned(),
                description: "Write".to_owned(),
                input_schema_json: r#"{"type":"object"}"#.to_owned(),
                read_only: false,
            }],
            resources: Vec::new(),
        },
        &BTreeSet::from(["write_file".to_owned()]),
    )?;
    let tool = &catalog.source.tools[0];
    assert_eq!(tool.permission_level, zen_agent_domain::ToolPermissionLevel::Write);

    let mut request = ToolPolicyRequest::for_tool(
        "ws".to_owned(),
        "session".to_owned(),
        "task".to_owned(),
        tool.name.clone(),
        1,
    );
    request.mcp_risk_class = Some("write_workspace".to_owned());
    request.mcp_grant_verified = true;
    request.registered_backend = Some(tool.backend.clone());
    assert_eq!(
        mcp_write_risk_floor(&request),
        Some(ToolRiskClass::WriteWorkspace)
    );
    Ok(())
}
```

- [ ] **Step 2: 运行测试确认失败**

Run: `cargo test -p zen-agent-adapters --test mcp_write_chain_smoke`
Expected: FAIL，`mcp_write_risk_floor` 未导出或字段不匹配。

- [ ] **Step 3: 补齐导出与字段名**

按实际编译错误修正：确保 `mcp_write_risk_floor` 在 `lib.rs` 导出；`ToolPolicyRequest` 的字段若为 `registered_backend` 以外的名字，以 `crates/zen-agent-domain/src/policy.rs` 为准；`ToolRiskClass::WriteWorkspace` 若不存在则以实际枚举变体为准。

- [ ] **Step 4: 运行测试确认通过**

Run: `cargo test -p zen-agent-adapters --test mcp_write_chain_smoke`
Expected: PASS。

- [ ] **Step 5: 提交**

```bash
git add -- crates/zen-agent-adapters/tests/mcp_write_chain_smoke.rs
git commit -m "test(mcp): cover the write-tool chain offline"
```

### Task 14: 回归门禁

**Files:**
- Test: 既有测试套件（不改代码，只跑）

**Interfaces:**
- Consumes: 全部前置任务
- Produces: 发布前证据清单

- [ ] **Step 1: 只读 MCP 回归**

Run: `cargo test -p zen-agent-adapters --test mcp_config_smoke --test mcp_catalog_smoke --test mcp_tool_executor_smoke --test mcp_stdio_smoke --test mcp_http_smoke --test mcp_sse_smoke`
Expected: 全 PASS。

- [ ] **Step 2: 团队与版本边界回归**

Run: `cargo test -p zen-agent-adapters --test team_risk_policy --test team_fs_write_policy_probe`
Expected: 全 PASS。
Run: `cargo test -p zen-agent-core --test v0200_m1_security_profile_config`
Expected: 全 PASS。

- [ ] **Step 3: 应用层回归**

Run: `cargo test -p zen-agent-app --test mcp_operator_workflow_smoke --test tool_approval_runtime_smoke --test policy_budget_sandbox_runtime_smoke`
Expected: 全 PASS。

- [ ] **Step 4: 记录 Docker live gate（人工）**

在具备 Docker 的个人版环境执行：

```bash
zen mcp check patcher
```

（stdio 会返回 `mcp.stdio_session_context_required`，这是预期；写路径由会话 `__connect` 触发。）

启动会话并批准 `mcp.patcher.__connect`，然后让模型调用 `mcp.patcher.write_file`，确认：

1. 首次调用弹出带 `workspace_scope` 的预览；
2. 批准后写入落在 `<workspace>/src`；
3. 再次调用重新弹窗（`Once` 已消费）；
4. 把 `mutation_scope` 改为 `docs` 并重连后，旧写工具不可见。

把结果记录到 `docs/plans/v0.29.0/mcp-write-live-validation.md`。

- [ ] **Step 5: 提交证据**

```bash
git add -- docs/plans/v0.29.0/mcp-write-live-validation.md
git commit -m "docs(mcp): record personal write-tool live validation"
```

---

## Self-Review

**Spec coverage**

| Spec 章节 | 对应任务 |
| --- | --- |
| §3 版本边界 | Task 4（edition gate）、Task 5（物化前判定） |
| §5 配置契约 | Task 1 |
| §6 物化与失效链 | Task 5（connect 物化）、Task 9（stale/过期） |
| §7 可见性投影 | Task 6、Task 7 |
| §8 审批与信任联动 | Task 8、Task 9 |
| §9 沙箱执行 | Task 10 |
| §10 审计诊断 | Task 11 |
| §11 失效迁移 | Task 12 |
| §12 测试矩阵 | Task 13、Task 14 |
| §13 已知限制 | Task 12 |

**已知偏差（一期接受）**

1. 物化点从 `mcp check` 改为 `__connect`（Task 0 已修订 spec）。
2. 审批仅 `Once`；Session 复用留待审批权威新增封闭的 MCP workspace-write grant（Task 12 known limitations 已记录）。
3. 诊断只通过 `latest_check.evidence_json` 暴露 grant，不新增 proto 字段；TUI 面板增强留待后续版本。

**Placeholder 扫描**

- 无 TBD/TODO；Task 13 Step 3 的“按实际编译错误修正”限定为字段名对齐，不是功能占位。
- 所有新增函数、结构、reason code 均在前置任务定义。
