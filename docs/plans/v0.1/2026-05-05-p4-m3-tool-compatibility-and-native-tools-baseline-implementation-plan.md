# P4-M3 Tool Compatibility And Native Tools Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在 `P4-M2` compression / recovery 已落地的基础上，为 `zen-agent` 建立可注册、可查询、可执行的个人高频工具基线，并提供一个最小旧工具兼容 adapter，使尚未原生化的工具能力可以被稳定承接。

**Architecture:** `P4-M3` 不重做 Phase 3 的 tool activity / approval 状态机，也不扩展成通用插件平台。实现路径是：先把工具能力从硬编码 `tool:echo` 提升为 `ToolSpec + ToolRegistry + ToolExecutor` 合同，再实现少量高频原生工具，最后接入一个显式的 legacy compatibility adapter。`SubmitPrompt` 仍然是当前唯一正式工具 consumption path；CLI/TUI/gRPC 不新增工具管理 RPC，只通过现有 session/task/event surface 观察工具执行结果。

**Tech Stack:** Rust workspace, tokio, serde, serde_json, async-trait, anyhow, SQLite/sqlx only for existing tool call persistence, tonic, cargo test

## 当前代码基线

截至 `P4-M2` 已落地状态：

- `cargo test --workspace` 已通过，phase marker 当前是 `p4-m2`
- `crates/zen-agent-ports/src/tool_executor.rs` 只有 `ToolExecutorPort::execute_tool(ToolExecutionRequest)`
- `crates/zen-agent-adapters/src/tools/stub_tool_executor.rs` 只支持硬编码 `echo`
- `crates/zen-agent-app/src/session_runtime.rs` 只识别 `tool:echo <text>`，并直接把 `tool_name` 写死为 `echo`
- `ToolCallRecord`、`ToolCallStorePort`、SQLite tool call persistence、runtime events 已在 Phase 3 成立
- `P4-M2` 的 `SubmitPrompt -> memory -> compressed context -> tail transcript -> chat model` 路径已经成立，P4-M3 不应破坏它

因此，`P4-M3` 的真实缺口不是“让工具事件存在”，而是：

1. 工具注册与能力查询合同不存在
2. `ToolExecutorPort` 不携带 session/workspace/task 上下文
3. 高频工具还没有原生 Rust 实现
4. legacy compatibility adapter 不存在
5. `SubmitPrompt` 工具触发仍绑定 `tool:echo` 单一路径
6. 未注册工具的失败路径还没有被冻结，容易让 task 停留在错误生命周期
7. P4-M3 baseline 文档和 phase marker 尚未冻结

## P4-M3 约束摘要

- 只做个人高频工具路径，不做全量 Hermes 工具迁移
- 不新增 tool management gRPC / CLI / TUI surface
- 不引入插件市场、动态加载、WASM、MCP server 或 skills/context files
- 不实现 policy / budget / sandbox contract；这些属于 `P4-M4`
- 不让 compatibility adapter 变成长期主路径；它必须显式标识为 legacy/fallback
- 不改变 `runtime_events` 和 `tool_calls` 作为工具执行事实源的地位
- 不重开 approval state machine；需要审批的策略在 `P4-M4` 再正式化

## 推荐切片

推荐把 `P4-M3` 落成 6 个窄任务：

1. 用失败测试冻结工具注册、高频原生工具和兼容 adapter 的 contract
2. 在 domain/ports 建立 `ToolSpec`、registry 和上下文型 executor 合同
3. 在 adapters 实现 native 高频工具执行器与 legacy compatibility adapter
4. 在 app service 接入 registry-driven 工具执行路径，移除 `tool:echo` 硬编码
5. 冻结 phase marker、baseline 文档和外层 smoke
6. 跑统一回归并确认没有提前混入 P4-M4/P5 问题域

### Task 1: 冻结 P4-M3 工具兼容与原生工具失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/tool_registry_domain_smoke.rs`
- Create: `crates/zen-agent-ports/tests/tool_registry_ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`
- Create: `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`

**Step 1: 写 domain/ports 失败测试**

Representative domain test:

```rust
use zen_agent_domain::{ToolExecutionMode, ToolInputSchema, ToolSpec};

#[test]
fn tool_spec_freezes_name_mode_and_schema_contract() {
    let spec = ToolSpec::native(
        "native.echo",
        "Echo text for smoke testing",
        ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
    );

    assert_eq!(spec.name, "native.echo");
    assert_eq!(spec.execution_mode, ToolExecutionMode::Native);
    assert!(spec.input_schema.requires_field("text"));
    assert!(spec.is_high_frequency);
}
```

Representative ports test:

```rust
use anyhow::Result;
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[tokio::test]
async fn registry_lists_native_tools_before_legacy_fallbacks() -> Result<()> {
    let registry = fake_registry_with_native_and_legacy_tools();
    let tools = registry.list_tools(ToolSpecQuery::all()).await?;

    assert_eq!(tools[0].name, "native.echo");
    assert_eq!(tools[0].execution_mode.as_str(), "NATIVE");
    assert_eq!(tools[1].execution_mode.as_str(), "LEGACY_COMPAT");
    Ok(())
}
```

**Step 2: 写 adapters 失败测试**

Representative native executor test:

```rust
use anyhow::Result;
use zen_agent_adapters::NativeToolExecutor;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn native_echo_tool_returns_structured_json_output() -> Result<()> {
    let executor = NativeToolExecutor::for_p4_m3();
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "native.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["echoed_text"], "hello");
    assert_eq!(output["tool_mode"], "native");
    Ok(())
}
```

Representative legacy adapter test:

```rust
use anyhow::Result;
use zen_agent_adapters::LegacyToolCompatibilityExecutor;
use zen_agent_ports::{ToolExecutionContext, ToolExecutionRequest, ToolExecutorPort};

#[tokio::test]
async fn legacy_compatibility_adapter_maps_legacy_echo_to_native_shape() -> Result<()> {
    let executor = LegacyToolCompatibilityExecutor::for_p4_m3();
    let result = executor
        .execute_tool(ToolExecutionRequest {
            tool_name: "legacy.echo".to_owned(),
            input_json: serde_json::json!({ "text": "hello" }).to_string(),
            context: ToolExecutionContext::test_default(),
        })
        .await?;

    let output: serde_json::Value = serde_json::from_str(&result.output_json)?;
    assert_eq!(output["echoed_text"], "hello");
    assert_eq!(output["tool_mode"], "legacy_compat");
    assert_eq!(output["compatibility_adapter"], "p4-m3");
    Ok(())
}
```

**Step 3: 写 app runtime 失败测试**

Representative runtime test:

```rust
use anyhow::Result;

#[tokio::test]
async fn submit_prompt_executes_registered_native_tool_without_echo_hardcoding() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:native.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(reply.task_lifecycle_state, "COMPLETED");
    assert_eq!(tool_calls.len(), 1);
    assert_eq!(tool_calls[0].tool_name, "native.echo");
    assert!(tool_calls[0].output_json.as_deref().unwrap().contains("\"tool_mode\":\"native\""));
    Ok(())
}
```

Add a second app test:

```rust
#[tokio::test]
async fn submit_prompt_routes_legacy_tool_through_compatibility_adapter() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let reply = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:legacy.echo {\"text\":\"hello\"}".to_owned(),
        )
        .await?;
    let tool_calls = service.list_task_tool_calls(reply.task_id.clone()).await?;

    assert_eq!(tool_calls[0].tool_name, "legacy.echo");
    assert!(tool_calls[0]
        .output_json
        .as_deref()
        .unwrap()
        .contains("\"compatibility_adapter\":\"p4-m3\""));
    Ok(())
}
```

Add a third app test to freeze unsupported-tool failure semantics:

```rust
#[tokio::test]
async fn submit_prompt_marks_task_failed_when_tool_is_not_registered() -> Result<()> {
    let service = zen_agent_app::build_sqlite_backed_app_service().await?;
    let started = service.start_session().await?;

    let err = service
        .submit_prompt(
            started.session_id.clone(),
            "tool:unknown.tool {\"text\":\"hello\"}".to_owned(),
        )
        .await
        .expect_err("unknown tool should fail");

    assert!(err.to_string().contains("unsupported tool: unknown.tool"));

    let session = service
        .get_session(started.session_id.clone())
        .await?
        .expect("session should exist");
    let task_id = session.latest_task_id.expect("failed task id");
    let task = service
        .get_task(task_id)
        .await?
        .expect("failed task should persist");

    assert_eq!(task.lifecycle_state, "FAILED");
    assert_eq!(service.list_task_tool_calls(task.task_id.clone()).await?.len(), 0);
    Ok(())
}
```

**Step 4: 运行测试确认当前 contract 不存在**

Run: `cargo test -p zen-agent-domain --test tool_registry_domain_smoke`

Expected: FAIL because `ToolSpec`, `ToolExecutionMode`, and `ToolInputSchema` do not exist.

Run: `cargo test -p zen-agent-ports --test tool_registry_ports_smoke`

Expected: FAIL because `ToolRegistryPort`, `ToolSpecQuery`, and context-aware request shape do not exist.

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: FAIL because `NativeToolExecutor` does not exist.

Run: `cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke`

Expected: FAIL because `LegacyToolCompatibilityExecutor` does not exist.

Run: `cargo test -p zen-agent-app --test tool_registry_runtime_smoke`

Expected: FAIL because `SubmitPrompt` only supports `tool:echo <text>` and does not yet freeze unsupported-tool failure behavior.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/tests/tool_registry_domain_smoke.rs crates/zen-agent-ports/tests/tool_registry_ports_smoke.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs
git commit -m "test: freeze p4 m3 tool compatibility contract"
```

### Task 2: 建立 tool spec、registry 与上下文型 executor 合同

**Files:**
- Create: `crates/zen-agent-domain/src/tool_registry.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-domain/tests/tool_registry_domain_smoke.rs`
- Create: `crates/zen-agent-ports/src/tool_registry.rs`
- Modify: `crates/zen-agent-ports/src/tool_executor.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Create: `crates/zen-agent-ports/tests/tool_registry_ports_smoke.rs`
- Modify: `crates/zen-agent-adapters/src/tools/stub_tool_executor.rs`
- Modify: `crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs`

**Step 1: 在 domain 定义最小 tool spec**

Recommended shape:

```rust
// crates/zen-agent-domain/src/tool_registry.rs
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ToolExecutionMode {
    Native,
    LegacyCompat,
}

impl ToolExecutionMode {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Native => "NATIVE",
            Self::LegacyCompat => "LEGACY_COMPAT",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputSchema {
    pub required_fields: Vec<ToolInputField>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolInputField {
    pub name: String,
    pub value_type: String,
}

impl ToolInputSchema {
    pub fn object(fields: Vec<(String, String)>) -> Self {
        Self {
            required_fields: fields
                .into_iter()
                .map(|(name, value_type)| ToolInputField { name, value_type })
                .collect(),
        }
    }

    pub fn requires_field(&self, name: &str) -> bool {
        self.required_fields.iter().any(|field| field.name == name)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolSpec {
    pub name: String,
    pub description: String,
    pub execution_mode: ToolExecutionMode,
    pub input_schema: ToolInputSchema,
    pub is_high_frequency: bool,
}

impl ToolSpec {
    pub fn native(name: impl Into<String>, description: impl Into<String>, input_schema: ToolInputSchema) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::Native,
            input_schema,
            is_high_frequency: true,
        }
    }

    pub fn legacy_compat(name: impl Into<String>, description: impl Into<String>, input_schema: ToolInputSchema) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            execution_mode: ToolExecutionMode::LegacyCompat,
            input_schema,
            is_high_frequency: false,
        }
    }
}
```

**Step 2: 在 ports 定义 registry port 和上下文型 execution request**

Recommended shape:

```rust
// crates/zen-agent-ports/src/tool_registry.rs
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::ToolSpec;

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ToolSpecQuery {
    pub high_frequency_only: bool,
}

impl ToolSpecQuery {
    pub fn all() -> Self {
        Self { high_frequency_only: false }
    }
}

#[async_trait]
pub trait ToolRegistryPort: Send + Sync {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>>;
    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>>;
}
```

Update executor request:

```rust
// crates/zen-agent-ports/src/tool_executor.rs
use anyhow::Result;
use async_trait::async_trait;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionContext {
    pub workspace_id: String,
    pub session_id: String,
    pub task_id: String,
}

impl ToolExecutionContext {
    pub fn test_default() -> Self {
        Self {
            workspace_id: "default".to_owned(),
            session_id: "00000000-0000-0000-0000-000000000000".to_owned(),
            task_id: "00000000-0000-0000-0000-000000000000".to_owned(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionRequest {
    pub tool_name: String,
    pub input_json: String,
    pub context: ToolExecutionContext,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolExecutionResult {
    pub output_json: String,
}

#[async_trait]
pub trait ToolExecutorPort: Send + Sync {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult>;
}
```

**Step 3: 更新现有 `StubToolExecutor` 和测试，避免编译断裂**

Temporary compatibility during this task:

```rust
ToolExecutionRequest {
    tool_name: "echo".to_owned(),
    input_json: serde_json::json!({ "text": "hello" }).to_string(),
    context: ToolExecutionContext::test_default(),
}
```

`StubToolExecutor` 可以继续支持 `"echo"`，但后续 Task 3/4 会把正式主路径迁移到 `"native.echo"` 和 `"legacy.echo"`，同时把 `echo` 仅作为 legacy alias 保留在 compatibility adapter 内。

**Step 4: 跑 domain/ports/adapters 基础测试**

Run: `cargo test -p zen-agent-domain --test tool_registry_domain_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-ports --test tool_registry_ports_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test stub_tool_executor_smoke`

Expected: PASS with the new request context shape.

**Step 5: Commit**

```bash
git add crates/zen-agent-domain/src/tool_registry.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-domain/tests/tool_registry_domain_smoke.rs crates/zen-agent-ports/src/tool_registry.rs crates/zen-agent-ports/src/tool_executor.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-ports/tests/tool_registry_ports_smoke.rs crates/zen-agent-adapters/src/tools/stub_tool_executor.rs crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs
git commit -m "feat: add tool registry and context-aware execution contracts"
```

### Task 3: 实现原生高频工具执行器与 legacy compatibility adapter

**Files:**
- Create: `crates/zen-agent-adapters/src/tools/native_tool_executor.rs`
- Create: `crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs`
- Create: `crates/zen-agent-adapters/src/tools/registry.rs`
- Modify: `crates/zen-agent-adapters/src/tools/mod.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Create: `crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/tool_registry_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs`

**Step 1: 实现 `NativeToolExecutor`**

Recommended implementation:

```rust
// crates/zen-agent-adapters/src/tools/native_tool_executor.rs
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

#[derive(Debug, Default, Clone)]
pub struct NativeToolExecutor;

impl NativeToolExecutor {
    pub fn for_p4_m3() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
struct EchoInput {
    text: String,
}

#[async_trait]
impl ToolExecutorPort for NativeToolExecutor {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        match request.tool_name.as_str() {
            "native.echo" => {
                let input: EchoInput = serde_json::from_str(&request.input_json)?;
                Ok(ToolExecutionResult {
                    output_json: serde_json::json!({
                        "echoed_text": input.text,
                        "tool_mode": "native",
                        "workspace_id": request.context.workspace_id,
                    })
                    .to_string(),
                })
            }
            other => Err(anyhow!("unsupported native tool: {other}")),
        }
    }
}
```

`native.echo` 是 P4-M3 的第一个原生高频工具，用来证明 registry/executor/app wiring。不要在本任务中加入文件系统、shell、web、git 等真实副作用工具；这些需要 P4-M4 policy/sandbox 后再开放。

**Step 2: 实现 `LegacyToolCompatibilityExecutor`**

Recommended implementation:

```rust
// crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs
use anyhow::{anyhow, Result};
use async_trait::async_trait;
use serde::Deserialize;
use zen_agent_ports::{ToolExecutionRequest, ToolExecutionResult, ToolExecutorPort};

#[derive(Debug, Default, Clone)]
pub struct LegacyToolCompatibilityExecutor;

impl LegacyToolCompatibilityExecutor {
    pub fn for_p4_m3() -> Self {
        Self
    }
}

#[derive(Debug, Deserialize)]
struct EchoInput {
    text: String,
}

#[async_trait]
impl ToolExecutorPort for LegacyToolCompatibilityExecutor {
    async fn execute_tool(&self, request: ToolExecutionRequest) -> Result<ToolExecutionResult> {
        match request.tool_name.as_str() {
            "legacy.echo" | "echo" => {
                let input: EchoInput = serde_json::from_str(&request.input_json)?;
                Ok(ToolExecutionResult {
                    output_json: serde_json::json!({
                        "echoed_text": input.text,
                        "tool_mode": "legacy_compat",
                        "compatibility_adapter": "p4-m3",
                    })
                    .to_string(),
                })
            }
            other => Err(anyhow!("unsupported legacy tool: {other}")),
        }
    }
}
```

**Step 3: 实现静态 registry**

Recommended implementation:

```rust
// crates/zen-agent-adapters/src/tools/registry.rs
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{ToolInputSchema, ToolSpec};
use zen_agent_ports::{ToolRegistryPort, ToolSpecQuery};

#[derive(Debug, Default, Clone)]
pub struct StaticToolRegistry {
    tools: Vec<ToolSpec>,
}

impl StaticToolRegistry {
    pub fn for_p4_m3() -> Self {
        Self {
            tools: vec![
                ToolSpec::native(
                    "native.echo",
                    "Echo text through the native Rust tool path.",
                    ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
                ),
                ToolSpec::legacy_compat(
                    "legacy.echo",
                    "Compatibility adapter for legacy echo-style tool calls.",
                    ToolInputSchema::object(vec![("text".to_owned(), "string".to_owned())]),
                ),
            ],
        }
    }
}

#[async_trait]
impl ToolRegistryPort for StaticToolRegistry {
    async fn list_tools(&self, query: ToolSpecQuery) -> Result<Vec<ToolSpec>> {
        let tools = self
            .tools
            .iter()
            .filter(|tool| !query.high_frequency_only || tool.is_high_frequency)
            .cloned()
            .collect();
        Ok(tools)
    }

    async fn get_tool(&self, tool_name: &str) -> Result<Option<ToolSpec>> {
        Ok(self.tools.iter().find(|tool| tool.name == tool_name).cloned())
    }
}
```

**Step 4: 跑 adapters 测试**

Run: `cargo test -p zen-agent-adapters --test native_tool_executor_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-adapters --test tool_registry_smoke`

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-adapters/src/tools/native_tool_executor.rs crates/zen-agent-adapters/src/tools/legacy_tool_compatibility_executor.rs crates/zen-agent-adapters/src/tools/registry.rs crates/zen-agent-adapters/src/tools/mod.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/native_tool_executor_smoke.rs crates/zen-agent-adapters/tests/legacy_tool_compatibility_smoke.rs crates/zen-agent-adapters/tests/tool_registry_smoke.rs crates/zen-agent-adapters/tests/stub_tool_executor_smoke.rs
git commit -m "feat: add native and legacy tool adapters"
```

### Task 4: 接入 registry-driven tool execution 到 app service

**Files:**
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Create: `crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/compression_recovery_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`

**Step 1: 给 `SessionRuntimeAppService` 注入 registry**

Current struct shape includes:

```rust
pub struct SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, X, M> {
    // ...
    tool_executor: X,
    chat_model: M,
}
```

Change it to include `R: ToolRegistryPort`:

```rust
pub struct SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M> {
    // ...
    context_projection_store: P,
    tool_registry: R,
    tool_executor: X,
    chat_model: M,
}
```

Update `new()`, type aliases, builders, and trait bounds in `crates/zen-agent-app/src/lib.rs` to pass `StaticToolRegistry::for_p4_m3()`.

**Step 2: Replace hard-coded parser with registry-friendly parser, but keep legacy `echo` shaping isolated**

Recommended parser shape:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedToolPrompt {
    requested_tool_name: String,
    input_json: String,
}

fn parse_tool_prompt(prompt_text: &str) -> Option<ParsedToolPrompt> {
    let rest = prompt_text.strip_prefix("tool:")?.trim();
    let (tool_name, raw_input) = rest.split_once(' ').unwrap_or((rest, ""));
    let input = raw_input.trim();

    let input_json = match tool_name {
        "echo" | "legacy.echo" => {
            if input.is_empty() {
                return None;
            }
            if input.starts_with('{') {
                input.to_owned()
            } else {
                serde_json::json!({ "text": input }).to_string()
            }
        }
        _ => {
            if input.is_empty() {
                "{}".to_owned()
            } else if input.starts_with('{') {
                input.to_owned()
            } else {
                return None;
            }
        }
    };

    Some(ParsedToolPrompt {
        requested_tool_name: tool_name.to_owned(),
        input_json,
    })
}
```

This keeps `tool:native.echo {"text":"hello"}` as the preferred shape, while preserving `tool:echo hello` and `tool:legacy.echo hello` only as legacy adapter sugar. Do not make `{ "text": ... }` wrapping the default for arbitrary future tools.

**Step 3: Route execution through registry**

Inside `submit_prompt()`, replace:

```rust
if let Some(echo_text) = parse_tool_echo_prompt(&prompt_text) {
    return self.execute_tool_prompt(..., echo_text).await;
}
```

with:

```rust
if let Some(tool_prompt) = parse_tool_prompt(&prompt_text) {
    return self
        .execute_tool_prompt(
            session,
            prior_runtime_event_count,
            user_prompt_sequence_no,
            prompt_text,
            executing_task,
            task_events,
            tool_prompt,
        )
        .await;
}
```

`execute_tool_prompt()` must:

- call `self.tool_registry.get_tool(&tool_prompt.requested_tool_name).await?`
- if absent, transition the already-created task to `FAILED`, persist no `ToolCallRecord`, and return `unsupported tool: <name>`
- persist `ToolCallRecord.tool_name` as the originally requested tool name; do not silently rewrite `echo` to `legacy.echo` in persistence
- pass `ToolExecutionContext { workspace_id, session_id, task_id }`
- keep existing `ToolCallRequested -> ToolCallStarted -> ToolCallCompleted -> AssistantTurnCompleted` runtime event order
- keep `runtime_event_count` math unchanged for a successful inline tool call

Representative executor call:

```rust
let execution = self
    .tool_executor
    .execute_tool(ToolExecutionRequest {
        tool_name: tool_call.tool_name.clone(),
        input_json: tool_call.input_json.clone(),
        context: ToolExecutionContext {
            workspace_id: session.workspace_id.clone(),
            session_id: session.session_id.0.to_string(),
            task_id: waiting_task.task_id.0.to_string(),
        },
    })
    .await?;
```

**Step 4: Update the app service builders**

`crates/zen-agent-app/src/lib.rs` should export/use:

```rust
use zen_agent_adapters::{NativeAndLegacyToolExecutor, StaticToolRegistry};
```

If implementing a combined executor is simpler than injecting two executor fields, add this adapter in Task 3:

```rust
#[derive(Debug, Default, Clone)]
pub struct NativeAndLegacyToolExecutor {
    native: NativeToolExecutor,
    legacy: LegacyToolCompatibilityExecutor,
}
```

Route `native.*` to native and `legacy.*` / `echo` to legacy. This keeps app wiring simple and avoids making the app service own compatibility dispatch logic.

`StaticToolRegistry::list_tools()` should only expose the canonical public names (`native.echo`, `legacy.echo`). `get_tool("echo")` may resolve through the legacy alias for compatibility, but the alias must remain a fallback path rather than a first-class listed tool.

**Step 5: Update existing tool smoke tests**

Keep the existing Phase 3 test for backwards compatibility:

```rust
service.submit_prompt(started.session_id.clone(), "tool:echo hello world".to_owned()).await?;
```

Expected:

- task completes
- `tool_calls[0].tool_name == "echo"` because persistence records the originally requested tool name
- output JSON contains `"tool_mode":"legacy_compat"`
- output JSON contains `"compatibility_adapter":"p4-m3"`

Add new P4-M3 preferred path:

```rust
service
    .submit_prompt(
        started.session_id.clone(),
        "tool:native.echo {\"text\":\"hello\"}".to_owned(),
    )
    .await?;
```

Expected:

- `tool_calls[0].tool_name == "native.echo"`
- output JSON contains `"tool_mode":"native"`

**Step 6: Confirm compression/recovery still works with tool turns on the existing projection-read contract**

Add a regression to `crates/zen-agent-app/tests/compression_recovery_smoke.rs`:

```rust
#[tokio::test]
async fn reopened_submit_reuses_persisted_projection_after_tool_turn_without_full_event_replay() -> Result<()> {
    let db_url = temp_sqlite_database_url("p4-m3-tool-recovery");
    let service = zen_agent_app::build_memory_aware_test_service_with_database_url(&db_url).await?;
    let started = service.start_session().await?;

    for turn in 0..4 {
        service
            .submit_prompt(started.session_id.clone(), format!("turn-{turn}"))
            .await?;
    }
    service
        .submit_prompt(started.session_id.clone(), "tool:native.echo {\"text\":\"hello\"}".to_owned())
        .await?;
    drop(service);

    let reopened =
        zen_agent_app::build_projection_read_test_service_with_database_url(&db_url).await?;
    let captured = reopened
        .submit_prompt_and_capture_messages(started.session_id.clone(), "follow-up".to_owned())
        .await?;

    assert!(captured[0].content.contains("COMPRESSED CONTEXT"));
    assert!(captured.iter().any(|item| item.content.contains("tool:native.echo")));
    assert!(captured.iter().any(|item| item.content.contains("stub-tool") || item.content.contains("echoed")));
    Ok(())
}
```

Do not validate this by reopening the plain SQLite-backed service and scanning transcript strings. `P4-M2` froze the stronger contract that reopen prefers persisted projection over full event replay. This test should therefore reuse the existing projection-read spy builder and only assert replayed user/assistant transcript surfaces; `ToolCall*` events remain backend facts and are not required to appear as standalone transcript rows.

**Step 7: Run app and outer tests**

Run: `cargo test -p zen-agent-app --test tool_registry_runtime_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-app --test tool_approval_runtime_smoke`

Expected: PASS with legacy compatibility preserved.

Run: `cargo test -p zen-agent-app --test compression_recovery_smoke`

Expected: PASS with P4-M2 behavior preserved.

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_submit_prompt_streams_tool_activity_for_tool_prompt -- --exact`

Expected: PASS.

**Step 8: Commit**

```bash
git add crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/tool_registry_runtime_smoke.rs crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs crates/zen-agent-app/tests/compression_recovery_smoke.rs bins/zen-agent-service/tests/grpc_smoke bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs
git commit -m "feat: route tool prompts through registered executors"
```

### Task 5: 冻结 P4-M3 phase marker 与 baseline 文档

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`

**Step 1: 把 service phase marker 从 `p4-m2` 升到 `p4-m3`**

Update `ServiceShellAppService::for_phase4_ready()` or the current phase-producing function so status/version reports:

```rust
phase: "p4-m3".to_owned()
```

Do not add new supported RPCs in this task. P4-M3 is an internal tool execution baseline, not a new control-plane management surface.

**Step 2: Update outer smoke tests**

Representative assertions:

```rust
assert_eq!(reply.phase, "p4-m3");
assert!(output.contains("p4-m3"));
```

Keep existing `supported_rpcs` assertions unchanged. If a test currently assumes the list changes by phase, explicitly assert the list is stable.

**Step 3: Create baseline document**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md` with:

```markdown
# Zen Agent Tool Compatibility And Native Tools Baseline

## 目的

冻结 `P4-M3` 已成立的 tool compatibility / native tool contract，使后续 `P4-M4+` 在明确边界上继续硬化 policy、budget 与 sandbox。

## P4-M3 已成立范围

- tool spec、registry 与 context-aware execution request 已成立
- `native.echo` 作为第一个原生高频工具路径成立
- legacy compatibility adapter 可以承接 `legacy.echo` / `echo` 兼容路径
- `SubmitPrompt` 可以通过 registry 驱动工具执行，而不是硬编码 `tool:echo`
- tool call persistence 与 runtime event surface 继续沿用 Phase 3 合同

## 工具执行合同

- 当前唯一正式 consumption path 是 `SubmitPrompt -> tool registry -> tool executor`
- tool execution context 必须携带 `workspace_id`、`session_id`、`task_id`
- native tool 优先于 legacy compatibility adapter
- compatibility adapter 必须在 output 中显式标记 `compatibility_adapter`

## 明确延后项

- policy / budget / sandbox contract
- destructive filesystem / shell / network tools
- tool approval policy 自动判定
- plugin marketplace / dynamic loading / MCP server
- full Hermes tool migration
- tool management gRPC / CLI / TUI surface
```

**Step 4: Link plan and baseline from Phase 4 milestones**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md`, update `P4-M3` with:

- implementation plan link
- baseline link
- acceptance evidence noting tool adapter integration tests and high-frequency smoke tests

**Step 5: Run outer tests**

Run: `cargo test -p zen-agent-app --test service_shell_smoke`

Expected: PASS.

Run: `cargo test -p zen-agent-service --test grpc_smoke grpc_version_reports_workspace_version -- --exact`

Expected: PASS with `p4-m3`.

Run: `cargo test -p zen-agent-cli --test cli_smoke status_command_reports_runtime_snapshot -- --exact`

Expected: PASS with `p4-m3`.

Run: `cargo test -p zen-agent-tui --test tui_smoke status_screen_renders_control_plane_snapshot -- --exact`

Expected: PASS with `p4-m3`.

**Step 6: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-4-development-milestones.md
git commit -m "docs: freeze p4 m3 tool compatibility baseline"
```

### Task 6: 跑统一回归并确认未提前混入 P4-M4 / P5

**Files:**
- Modify: `docs/plans/v0.1/2026-05-05-p4-m3-tool-compatibility-and-native-tools-baseline-implementation-plan.md`

**Step 1: 跑格式和编译检查**

Run:

```bash
cargo fmt --check
cargo check --workspace
```

Expected: PASS.

**Step 2: 跑定向回归**

Run:

```bash
cargo test -p zen-agent-domain --test tool_registry_domain_smoke
cargo test -p zen-agent-ports --test tool_registry_ports_smoke
cargo test -p zen-agent-adapters --test native_tool_executor_smoke
cargo test -p zen-agent-adapters --test legacy_tool_compatibility_smoke
cargo test -p zen-agent-adapters --test tool_registry_smoke
cargo test -p zen-agent-app --test tool_registry_runtime_smoke
cargo test -p zen-agent-app --test tool_approval_runtime_smoke
cargo test -p zen-agent-app --test compression_recovery_smoke
cargo test -p zen-agent-app --test resume_interrupt_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
```

Expected: PASS with native and legacy tool paths covered, while P4-M2 compression/recovery remains stable.

**Step 3: 跑全量回归**

Run: `cargo test --workspace`

Expected: PASS.

**Step 4: grep 自检没有提前混入后续阶段问题域**

Run:

```bash
rg -n "sandbox|budget|allowlist|denylist|policy|approval policy|plugin|mcp|wasm|dynamic loading|marketplace|shell|filesystem|network" crates bins
rg -n "sandbox|budget|policy|plugin|mcp|wasm|dynamic loading|marketplace" docs/architecture docs/plans
```

Expected:

- `policy / budget / sandbox` 在实现代码中不应出现，在文档中只应出现在 P4-M4/P5 roadmap 或 defer 说明中
- `shell / filesystem / network` 不应出现在 P4-M3 executor 实现中
- `plugin / mcp / wasm / dynamic loading / marketplace` 不应出现在实现代码中

**Step 5: 回写计划文档中的实际差异**

如果实现过程中新增了组合 executor、调整了 parser 名称、或 tool call 兼容语义发生变化，必须更新本计划中的真实路径、测试命令和 defer 项。

实际落地差异：

- 已新增 `crates/zen-agent-adapters/src/tools/native_and_legacy_tool_executor.rs`，用于把 `native.*`、`legacy.*` 和 legacy alias `echo` 的分发留在 adapter 层，避免 app service 拥有兼容分发逻辑。
- `StaticToolRegistry::list_tools()` 只列出 canonical 工具名：`native.echo`、`legacy.echo`；`get_tool("echo")` 只作为 legacy alias 解析。
- `execute_tool_prompt()` 在未注册工具时会先把当前 task 转为 `FAILED`，不创建 `ToolCallRecord`，再返回 `unsupported tool: <name>`。
- Task 6 回归中发现 background scheduler 在并行 gRPC smoke 下可能抢在 `BackgroundJobScheduled` runtime event 之前执行刚创建的 pending job，导致 session event sequence 冲突；已在 `register_background_prompt()` 中把初始 `due_at` 设为远未来，scheduled event 写入后再 arm 到 `now`。
- `cargo fmt` 对 P4-M2 compression/projection 相关文件产生了 rustfmt-only 变更，以保证 `cargo fmt --check` 可复现通过。

**Step 6: Commit**

```bash
git add docs/plans/v0.1/2026-05-05-p4-m3-tool-compatibility-and-native-tools-baseline-implementation-plan.md
git commit -m "docs: finalize p4 m3 implementation plan"
```

## 完成定义

`P4-M3` 完成时，应同时满足：

- tool spec、registry 与 context-aware executor 合同成立
- 至少一条 native 高频工具路径可通过 `SubmitPrompt` 执行
- legacy compatibility adapter 可承接旧工具名称，且输出显式标记兼容层
- 未注册工具会把当前 task 明确落到 `FAILED`，而不是停留在 `PLANNED` / `EXECUTING`
- tool call persistence、runtime events、task lifecycle 继续沿用 Phase 3 合同
- P4-M2 memory/compression/recovery 回归不退化
- `p4-m3` phase marker、baseline 文档和回归证据齐备

## 明确不在本计划中实现

- policy / budget / sandbox contract
- destructive filesystem、shell、network 工具
- approval policy 自动判定
- 新增 tool management gRPC / CLI / TUI surface
- 插件市场、动态加载、WASM、MCP server
- skills/context files 注入
- 全量 Hermes 工具迁移
- 多用户、租户、企业级 tool governance

Plan complete and saved to `docs/plans/v0.1/2026-05-05-p4-m3-tool-compatibility-and-native-tools-baseline-implementation-plan.md`. Two execution options:

**1. Subagent-Driven (this session)** - I dispatch fresh subagent per task, review between tasks, fast iteration

**2. Parallel Session (separate)** - Open new session with executing-plans, batch execution with checkpoints

**Which approach?**
