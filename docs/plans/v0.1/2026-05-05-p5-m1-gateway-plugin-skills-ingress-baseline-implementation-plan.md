# P5-M1 Gateway Plugin Skills Ingress Baseline Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement this plan task-by-task.

**Goal:** 在已稳定的 `Phase 4` 个人运行时之上，建立 `gateway / plugin / skills` 的最小产品化接入基线，让外围能力可以通过稳定 contract 消费 `zen-agent-service`，但不重新成为运行时 owner。

**Architecture:** `P5-M1` 采用“service-owned runtime + static extension catalog + SQLite gateway binding + gRPC ingress surface”这条最短闭环。`gateway` 只负责把外部消息封装成 service 所拥有的会话/任务输入；`plugins` 只通过公开 control-plane contract 消费 service；`skills` 先落为静态 context block 注入和 catalog，而不是动态执行框架。整个里程碑明确延后真实多平台接入、文件系统扫描、动态加载、MCP/WASM/marketplace 和企业治理抽象。

**Tech Stack:** Rust workspace, tokio, tonic gRPC, serde, serde_json, sqlx/sqlite, clap, cargo test

## 当前代码基线

截至当前仓库实现状态，`p5-m1` 的真实前置条件已经成立：

- `crates/zen-agent-app/src/session_runtime.rs` 已经是单一运行时真相源，持有 session/task/runtime events/tool/approval/background job/memory/compression/policy/budget/sandbox 全部核心 orchestration
- `crates/zen-agent-app/src/prompt_assembly.rs` 已能拼接 system prompt、memory block、compressed context 和 transcript replay，但还不能注入独立的 skill context
- `crates/zen-agent-adapters/src/tools/registry.rs`、`src/tools/native_and_legacy_tool_executor.rs`、`src/policy/static_personal_policy.rs` 已冻结 `P4-M3/P4-M4` 的 tool / policy / sandbox contract
- `crates/zen-agent-adapters/src/sqlite/schema.rs` 和 `SqliteRuntimeStateStore` 已经是统一状态库入口，适合继续承载新的 gateway binding persistence
- `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` 当前只有 `HealthControl`、`RuntimeControl`、`SessionControl`、`ApprovalControl`、`TaskControl`，没有生态 catalog 或 gateway ingress product surface
- `bins/zen-agent-cli` 与 `bins/zen-agent-tui` 目前仍然是 session/task/transcript/status 薄客户端，没有 plugin/skills/gateway 管理命令或视图
- 仓库内还没有 `gateway`、`plugin`、`skills` 的 domain model、ports、adapters、SQLite binding store 或文档化 contract

因此，`P5-M1` 的真实缺口不是“再加一个工具”，而是：

1. 没有稳定的 extension catalog 来定义 gateway/plugin/skill 的公开 contract
2. 没有 gateway external thread 到 service session 的持久化绑定
3. 没有 skill context 的正式产品入口，当前只有 memory/context recovery
4. plugin 还没有被明确定义为“通过公开 control-plane 消费 service”的 contract
5. gRPC / CLI / phase marker / baseline 文档还没有体现 `Phase 5` 的外围接入姿态

## P5-M1 约束摘要

- 绝不能让 gateway/plugin 重新变成运行时 owner；运行时真相仍然只能在 `zen-agent-service`
- 不做 Slack/Telegram/Discord/IDE 等真实多平台 gateway 接入，只冻结一个通用 ingress contract
- 不做 plugin marketplace、动态加载、WASM、MCP server、远程 skill 下载或 provider marketplace
- 不做 profile/config migration、安装器、打包发布；这些留给后续 `P5-M2+`
- 不重开 `Phase 1-4` 已稳定的 session/task/tool/policy/budget/sandbox ownership 假设
- skill 只先做静态 catalog + context block 注入，不做独立脚本执行器或第二套 tool runtime
- plugin 的“可消费 service”应通过公开 control-plane contract 体现，而不是直接依赖内部 crate 或 SQLite schema

## 推荐切片

推荐把 `P5-M1` 压成 6 个窄任务：

1. 用失败测试冻结 extension catalog、gateway binding 和 skill context 注入的外显 contract
2. 在 domain / ports 建立 gateway、plugin、skill 和 gateway-session binding 的正式模型
3. 在 adapters 落地静态 extension catalog 和 SQLite gateway binding store
4. 在 app runtime 接入 gateway ingress 和 skill context prompt assembly
5. 暴露 gRPC / CLI 的 extension product surface，并证明 plugin 通过公开 control-plane 消费 service
6. 升级 phase marker、冻结 baseline 文档、回链 milestones/roadmap 并跑回归

额外执行约束：

- `P5-M1` 第一版不要引入文件系统扫描；catalog 先静态化，否则会先卡死在 workspace path / profile layout 设计上
- 如需新增 runtime event kind，必须在同一任务内同步更新 prompt assembly、transcript projection 相关测试和 gRPC watch event 断言
- gateway ingress 只能复用既有 session/task 提交流程，不允许旁路写表或跳过 `SessionRuntimeAppService`
- plugin contract 的最小证明是“catalog + 公开 RPC 能力说明 + thin client smoke test”，不是实现插件市场

### Task 1: 冻结 P5-M1 extension / gateway / skills 失败测试

**Files:**
- Create: `crates/zen-agent-domain/tests/gateway_plugin_skill_domain_smoke.rs`
- Create: `crates/zen-agent-ports/tests/extension_catalog_ports_smoke.rs`
- Create: `crates/zen-agent-ports/tests/gateway_binding_store_ports_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/static_extension_catalog_smoke.rs`
- Create: `crates/zen-agent-adapters/tests/sqlite_gateway_binding_smoke.rs`
- Create: `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: 写 domain 失败测试**

Create `crates/zen-agent-domain/tests/gateway_plugin_skill_domain_smoke.rs`:

```rust
use zen_agent_domain::{
    ExtensionAccessMode, GatewayDescriptor, GatewaySessionBindingRecord, PluginDescriptor,
    SkillContextBlock, SkillDescriptor,
};
use time::OffsetDateTime;
use uuid::Uuid;

#[test]
fn gateway_plugin_skill_descriptors_freeze_service_owned_contract() {
    let gateway = GatewayDescriptor::session_prompt_ingress(
        "gateway.loopback",
        "Loopback gateway ingress through control-plane RPC.",
    );
    let plugin = PluginDescriptor::control_plane_consumer(
        "plugin.control-plane-observer",
        vec!["GetSession".to_owned(), "WatchSessionEvents".to_owned()],
    );
    let skill = SkillDescriptor::static_context(
        "skill.safe-execution",
        "Keep tool usage aligned with personal runtime policy.",
        vec![SkillContextBlock::new("policy", "Respect approval and budget boundaries.")],
    );

    assert_eq!(gateway.access_mode, ExtensionAccessMode::GatewayIngress);
    assert_eq!(plugin.access_mode, ExtensionAccessMode::ControlPlaneGrpc);
    assert_eq!(skill.access_mode, ExtensionAccessMode::PromptContext);
    assert!(!gateway.may_be_runtime_owner);
    assert!(!plugin.may_be_runtime_owner);
    assert!(!skill.may_be_runtime_owner);
}

#[test]
fn gateway_session_binding_tracks_external_thread_to_session_contract() {
    let now = OffsetDateTime::now_utc();
    let binding = GatewaySessionBindingRecord::new(
        Uuid::nil(),
        "gateway.loopback",
        "thread-1",
        "session-1",
        "default",
        now,
    );

    assert_eq!(binding.gateway_name, "gateway.loopback");
    assert_eq!(binding.external_thread_id, "thread-1");
    assert_eq!(binding.session_id, "session-1");
    assert_eq!(binding.workspace_id, "default");
}
```

**Step 2: 写 ports 失败测试**

Create `crates/zen-agent-ports/tests/extension_catalog_ports_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_ports::ExtensionCatalogPort;

#[tokio::test]
async fn extension_catalog_lists_gateways_plugins_and_skills() -> Result<()> {
    let catalog = fake_catalog();

    let gateways = catalog.list_gateways().await?;
    let plugins = catalog.list_plugins().await?;
    let skills = catalog.list_skills().await?;

    assert_eq!(gateways[0].name, "gateway.loopback");
    assert_eq!(plugins[0].name, "plugin.control-plane-observer");
    assert_eq!(skills[0].name, "skill.safe-execution");
    Ok(())
}
```

Create `crates/zen-agent-ports/tests/gateway_binding_store_ports_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_domain::GatewaySessionBindingRecord;
use zen_agent_ports::GatewayBindingStorePort;

#[tokio::test]
async fn gateway_binding_store_round_trips_binding_by_gateway_and_thread() -> Result<()> {
    let store = fake_gateway_binding_store();
    let binding = GatewaySessionBindingRecord::test_binding(
        "gateway.loopback",
        "thread-1",
        "session-1",
    );

    store.upsert_binding(binding.clone()).await?;
    let fetched = store
        .get_binding("gateway.loopback", "thread-1")
        .await?
        .expect("binding should exist");

    assert_eq!(fetched.session_id, "session-1");
    Ok(())
}
```

Keep the fake implementations local to the test files, the same way earlier ports smoke tests do.

**Step 3: 写 adapters 失败测试**

Create `crates/zen-agent-adapters/tests/static_extension_catalog_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_adapters::StaticExtensionCatalog;
use zen_agent_ports::ExtensionCatalogPort;

#[tokio::test]
async fn p5_m1_static_catalog_exposes_loopback_gateway_plugin_and_skills() -> Result<()> {
    let catalog = StaticExtensionCatalog::for_p5_m1();

    assert_eq!(catalog.list_gateways().await?[0].name, "gateway.loopback");
    assert_eq!(catalog.list_plugins().await?[0].name, "plugin.control-plane-observer");
    assert_eq!(catalog.list_skills().await?[0].name, "skill.safe-execution");
    Ok(())
}
```

Create `crates/zen-agent-adapters/tests/sqlite_gateway_binding_smoke.rs`:

```rust
use anyhow::Result;
use zen_agent_adapters::SqliteRuntimeStateStore;
use zen_agent_domain::GatewaySessionBindingRecord;
use zen_agent_ports::GatewayBindingStorePort;

#[tokio::test]
async fn sqlite_gateway_binding_persists_across_reopen() -> Result<()> {
    let db_url = temp_sqlite_database_url("gateway-binding");

    let first = SqliteRuntimeStateStore::connect(&db_url).await?;
    first
        .upsert_binding(GatewaySessionBindingRecord::test_binding(
            "gateway.loopback",
            "thread-1",
            "session-1",
        ))
        .await?;
    drop(first);

    let reopened = SqliteRuntimeStateStore::connect(&db_url).await?;
    let binding = reopened
        .get_binding("gateway.loopback", "thread-1")
        .await?
        .expect("binding should exist");

    assert_eq!(binding.session_id, "session-1");
    Ok(())
}
```

**Step 4: 写 app runtime 失败测试**

Create `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs`:

```rust
use anyhow::Result;

#[tokio::test]
async fn gateway_ingress_creates_then_reuses_service_owned_session() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;

    let first = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-1".to_owned(),
            "hello from gateway".to_owned(),
            vec![],
        )
        .await?;
    let second = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-1".to_owned(),
            "second turn".to_owned(),
            vec![],
        )
        .await?;

    assert!(first.created_session);
    assert!(!second.created_session);
    assert_eq!(first.session_id, second.session_id);
    Ok(())
}

#[tokio::test]
async fn gateway_ingress_attaches_skill_context_before_model_call() -> Result<()> {
    let service = zen_agent_app::build_memory_aware_test_service().await?;

    let _ = service
        .submit_gateway_prompt(
            "gateway.loopback".to_owned(),
            "thread-2".to_owned(),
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

Add a lightweight app-only helper such as `captured_messages_for_test()` rather than parsing runtime events to infer prompt injection.

**Step 5: 写 gRPC / CLI 失败测试**

In `bins/zen-agent-service/tests/grpc_smoke.rs`, add:

```rust
#[tokio::test]
async fn grpc_list_extensions_returns_gateway_plugin_and_skill_catalog() -> Result<()> {
    let (endpoint, shutdown_tx, server_task) = spawn_test_server().await?;
    let mut extensions = ExtensionControlClient::connect(endpoint.clone()).await?;

    let reply = extensions
        .list_extensions(ListExtensionsRequest {})
        .await?
        .into_inner();

    assert_eq!(reply.gateways[0].name, "gateway.loopback");
    assert_eq!(reply.plugins[0].name, "plugin.control-plane-observer");
    assert_eq!(reply.skills[0].name, "skill.safe-execution");

    shutdown(shutdown_tx, server_task).await;
    Ok(())
}
```

In `bins/zen-agent-cli/tests/cli_smoke.rs`, add:

```rust
#[tokio::test]
async fn extensions_command_lists_gateway_plugin_skill_catalog() -> Result<()> {
    let (endpoint, _guard) = spawn_test_server_and_guard().await?;
    let output = zen_agent_cli::run_extensions_command(endpoint).await?;

    assert!(output.contains("gateway.loopback"));
    assert!(output.contains("plugin.control-plane-observer"));
    assert!(output.contains("skill.safe-execution"));
    Ok(())
}
```

Run: `cargo test -p zen-agent-domain --test gateway_plugin_skill_domain_smoke`  
Expected: FAIL because the new domain types do not exist yet.

Run: `cargo test -p zen-agent-ports --test extension_catalog_ports_smoke`  
Expected: FAIL because `ExtensionCatalogPort` does not exist yet.

Run: `cargo test -p zen-agent-adapters --test static_extension_catalog_smoke`  
Expected: FAIL because `StaticExtensionCatalog` does not exist yet.

Run: `cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke`  
Expected: FAIL because `submit_gateway_prompt()` and skill context support do not exist yet.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/tests/gateway_plugin_skill_domain_smoke.rs crates/zen-agent-ports/tests/extension_catalog_ports_smoke.rs crates/zen-agent-ports/tests/gateway_binding_store_ports_smoke.rs crates/zen-agent-adapters/tests/static_extension_catalog_smoke.rs crates/zen-agent-adapters/tests/sqlite_gateway_binding_smoke.rs crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "test: freeze p5 m1 extension gateway and skill contracts"
```

### Task 2: 建立 domain / ports 的 extension 与 gateway binding 合同

**Files:**
- Create: `crates/zen-agent-domain/src/extensions.rs`
- Create: `crates/zen-agent-domain/src/gateway.rs`
- Modify: `crates/zen-agent-domain/src/runtime_event.rs`
- Modify: `crates/zen-agent-domain/src/lib.rs`
- Create: `crates/zen-agent-ports/src/extension_catalog.rs`
- Create: `crates/zen-agent-ports/src/gateway_binding_store.rs`
- Modify: `crates/zen-agent-ports/src/lib.rs`
- Modify: `crates/zen-agent-domain/tests/gateway_plugin_skill_domain_smoke.rs`
- Modify: `crates/zen-agent-ports/tests/extension_catalog_ports_smoke.rs`
- Modify: `crates/zen-agent-ports/tests/gateway_binding_store_ports_smoke.rs`

**Step 1: 定义 extension domain types**

Create `crates/zen-agent-domain/src/extensions.rs`:

```rust
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExtensionAccessMode {
    GatewayIngress,
    ControlPlaneGrpc,
    PromptContext,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub may_be_runtime_owner: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub allowed_rpcs: Vec<String>,
    pub may_be_runtime_owner: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextBlock {
    pub title: String,
    pub content: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillDescriptor {
    pub name: String,
    pub description: String,
    pub access_mode: ExtensionAccessMode,
    pub context_blocks: Vec<SkillContextBlock>,
    pub may_be_runtime_owner: bool,
}
```

Add ergonomic constructors mirroring `ToolSpec::native(...)` so tests and adapters stay concise.

**Step 2: 定义 gateway binding 与 runtime payload**

Create `crates/zen-agent-domain/src/gateway.rs`:

```rust
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayBindingId(pub Uuid);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewaySessionBindingRecord {
    pub binding_id: GatewayBindingId,
    pub gateway_name: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub workspace_id: String,
    pub created_at: OffsetDateTime,
    pub updated_at: OffsetDateTime,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayIngressReceivedPayload {
    pub gateway_name: String,
    pub external_thread_id: String,
    pub session_id: String,
    pub task_id: String,
    pub binding_state: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SkillContextAttachedPayload {
    pub task_id: String,
    pub skill_name: String,
}
```

Keep `session_id` as `String` inside the binding record for `P5-M1`; do not over-generalize into multi-workspace routing yet.

**Step 3: 扩展 runtime event enum**

In `crates/zen-agent-domain/src/runtime_event.rs`, add:

```rust
GatewayIngressReceived,
SkillContextAttached,
```

plus payload exports and `as_str()` branches:

```rust
Self::GatewayIngressReceived => "GatewayIngressReceived",
Self::SkillContextAttached => "SkillContextAttached",
```

**Step 4: 暴露 ports**

Create `crates/zen-agent-ports/src/extension_catalog.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{GatewayDescriptor, PluginDescriptor, SkillDescriptor};

#[async_trait]
pub trait ExtensionCatalogPort: Send + Sync {
    async fn list_gateways(&self) -> Result<Vec<GatewayDescriptor>>;
    async fn get_gateway(&self, gateway_name: &str) -> Result<Option<GatewayDescriptor>>;
    async fn list_plugins(&self) -> Result<Vec<PluginDescriptor>>;
    async fn list_skills(&self) -> Result<Vec<SkillDescriptor>>;
    async fn get_skill(&self, skill_name: &str) -> Result<Option<SkillDescriptor>>;
}
```

Create `crates/zen-agent-ports/src/gateway_binding_store.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::GatewaySessionBindingRecord;

#[async_trait]
pub trait GatewayBindingStorePort: Send + Sync {
    async fn get_binding(
        &self,
        gateway_name: &str,
        external_thread_id: &str,
    ) -> Result<Option<GatewaySessionBindingRecord>>;

    async fn upsert_binding(
        &self,
        binding: GatewaySessionBindingRecord,
    ) -> Result<GatewaySessionBindingRecord>;
}
```

Update `crates/zen-agent-ports/src/lib.rs` to export the two new ports.

**Step 5: 跑 domain / ports 测试**

Run:

```bash
cargo test -p zen-agent-domain --test gateway_plugin_skill_domain_smoke
cargo test -p zen-agent-ports --test extension_catalog_ports_smoke
cargo test -p zen-agent-ports --test gateway_binding_store_ports_smoke
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-domain/src/extensions.rs crates/zen-agent-domain/src/gateway.rs crates/zen-agent-domain/src/runtime_event.rs crates/zen-agent-domain/src/lib.rs crates/zen-agent-ports/src/extension_catalog.rs crates/zen-agent-ports/src/gateway_binding_store.rs crates/zen-agent-ports/src/lib.rs crates/zen-agent-domain/tests/gateway_plugin_skill_domain_smoke.rs crates/zen-agent-ports/tests/extension_catalog_ports_smoke.rs crates/zen-agent-ports/tests/gateway_binding_store_ports_smoke.rs
git commit -m "feat: add p5 m1 extension and gateway binding contracts"
```

### Task 3: 落地静态 extension catalog 与 SQLite gateway binding store

**Files:**
- Create: `crates/zen-agent-adapters/src/extensions/mod.rs`
- Create: `crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs`
- Create: `crates/zen-agent-adapters/src/sqlite/gateway_binding_store.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/schema.rs`
- Modify: `crates/zen-agent-adapters/src/sqlite/mod.rs`
- Modify: `crates/zen-agent-adapters/src/lib.rs`
- Modify: `crates/zen-agent-adapters/tests/static_extension_catalog_smoke.rs`
- Modify: `crates/zen-agent-adapters/tests/sqlite_gateway_binding_smoke.rs`

**Step 1: 实现静态 extension catalog**

Create `crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs`:

```rust
use anyhow::Result;
use async_trait::async_trait;
use zen_agent_domain::{
    GatewayDescriptor, PluginDescriptor, SkillContextBlock, SkillDescriptor,
};
use zen_agent_ports::ExtensionCatalogPort;

#[derive(Debug, Clone)]
pub struct StaticExtensionCatalog {
    gateways: Vec<GatewayDescriptor>,
    plugins: Vec<PluginDescriptor>,
    skills: Vec<SkillDescriptor>,
}

impl StaticExtensionCatalog {
    pub fn for_p5_m1() -> Self {
        Self {
            gateways: vec![GatewayDescriptor::session_prompt_ingress(
                "gateway.loopback",
                "Loopback external ingress through control-plane RPC.",
            )],
            plugins: vec![PluginDescriptor::control_plane_consumer(
                "plugin.control-plane-observer",
                vec![
                    "GetSession".to_owned(),
                    "GetSessionTranscript".to_owned(),
                    "WatchSessionEvents".to_owned(),
                    "ListTasks".to_owned(),
                    "GetTask".to_owned(),
                ],
            )],
            skills: vec![
                SkillDescriptor::static_context(
                    "skill.safe-execution",
                    "Keep work aligned with policy, approval, and sandbox boundaries.",
                    vec![SkillContextBlock::new(
                        "skill.safe-execution",
                        "Prefer approved, budget-safe actions and surface blockers explicitly.",
                    )],
                ),
                SkillDescriptor::static_context(
                    "skill.workspace-research",
                    "Bias the assistant toward careful workspace-grounded reasoning.",
                    vec![SkillContextBlock::new(
                        "skill.workspace-research",
                        "Use existing workspace state and transcript evidence before guessing.",
                    )],
                ),
            ],
        }
    }
}
```

Implement `ExtensionCatalogPort` directly on this type.

**Step 2: 增加 SQLite schema**

In `crates/zen-agent-adapters/src/sqlite/schema.rs`, add:

```sql
CREATE TABLE IF NOT EXISTS gateway_session_bindings (
    binding_id TEXT PRIMARY KEY,
    gateway_name TEXT NOT NULL,
    external_thread_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    workspace_id TEXT NOT NULL,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    FOREIGN KEY(session_id) REFERENCES sessions(session_id),
    UNIQUE(gateway_name, external_thread_id)
);

CREATE INDEX IF NOT EXISTS idx_gateway_session_bindings_session_updated
ON gateway_session_bindings(session_id, updated_at DESC, binding_id DESC);
```

Do not add gateway config, secrets, webhook URLs, or multi-user routing columns in `P5-M1`.

**Step 3: 实现 gateway binding store**

Create `crates/zen-agent-adapters/src/sqlite/gateway_binding_store.rs` implementing `GatewayBindingStorePort` for `SqliteRuntimeStateStore`:

```rust
#[async_trait]
impl GatewayBindingStorePort for SqliteRuntimeStateStore {
    async fn get_binding(
        &self,
        gateway_name: &str,
        external_thread_id: &str,
    ) -> Result<Option<GatewaySessionBindingRecord>> {
        // SELECT ... WHERE gateway_name = ? AND external_thread_id = ?
    }

    async fn upsert_binding(
        &self,
        binding: GatewaySessionBindingRecord,
    ) -> Result<GatewaySessionBindingRecord> {
        // INSERT ... ON CONFLICT(gateway_name, external_thread_id) DO UPDATE
    }
}
```

Keep the key as `(gateway_name, external_thread_id)` only.

**Step 4: 导出 adapter**

Update `crates/zen-agent-adapters/src/lib.rs`:

```rust
mod extensions;
pub use extensions::StaticExtensionCatalog;
```

and update `src/sqlite/mod.rs` to include `mod gateway_binding_store;`.

**Step 5: 跑 adapters 测试**

Run:

```bash
cargo test -p zen-agent-adapters --test static_extension_catalog_smoke
cargo test -p zen-agent-adapters --test sqlite_gateway_binding_smoke
```

Expected: PASS.

**Step 6: Commit**

```bash
git add crates/zen-agent-adapters/src/extensions/mod.rs crates/zen-agent-adapters/src/extensions/static_extension_catalog.rs crates/zen-agent-adapters/src/sqlite/gateway_binding_store.rs crates/zen-agent-adapters/src/sqlite/schema.rs crates/zen-agent-adapters/src/sqlite/mod.rs crates/zen-agent-adapters/src/lib.rs crates/zen-agent-adapters/tests/static_extension_catalog_smoke.rs crates/zen-agent-adapters/tests/sqlite_gateway_binding_smoke.rs
git commit -m "feat: add static extension catalog and gateway binding store"
```

### Task 4: 把 gateway ingress 与 skill context 注入接到 app runtime

**Files:**
- Create: `crates/zen-agent-app/src/skill_context.rs`
- Modify: `crates/zen-agent-app/src/prompt_assembly.rs`
- Modify: `crates/zen-agent-app/src/session_runtime.rs`
- Modify: `crates/zen-agent-app/src/lib.rs`
- Modify: `crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs`
- Modify: `crates/zen-agent-app/tests/memory_context_smoke.rs`
- Modify: `crates/zen-agent-app/tests/transcript_smoke.rs`

**Step 1: 扩展 builder dependencies**

In `crates/zen-agent-app/src/session_runtime.rs`, extend `SessionRuntimeAppService` generics and fields with:

```rust
extension_catalog: K,
gateway_binding_store: G,
```

Bounds:

```rust
K: ExtensionCatalogPort,
G: GatewayBindingStorePort,
```

In `crates/zen-agent-app/src/lib.rs`, wire defaults:

```rust
StaticExtensionCatalog::for_p5_m1()
store.clone() // as GatewayBindingStorePort
```

Make sure every existing builder alias compiles after the generic expansion.

**Step 2: 增加 skill context rendering**

Create `crates/zen-agent-app/src/skill_context.rs`:

```rust
use zen_agent_domain::SkillContextBlock;

pub(crate) fn render_skill_context(blocks: &[SkillContextBlock]) -> String {
    if blocks.is_empty() {
        return String::new();
    }

    let mut rendered = String::from("\n\nLoaded skill blocks:\n");
    for block in blocks {
        rendered.push_str(&format!("- {}: {}\n", block.title, block.content));
    }
    rendered
}
```

Then change `assemble_turn_messages(...)` in `prompt_assembly.rs` to accept:

```rust
skill_blocks: &[SkillContextBlock],
```

and append `render_skill_context(skill_blocks)` into the system message before compressed context.

**Step 3: 抽出内部 prompt helper**

Refactor `submit_prompt()` into a shared helper, e.g.:

```rust
async fn submit_prompt_internal(
    &self,
    session: SessionRecord,
    prompt_text: String,
    skill_blocks: Vec<SkillContextBlock>,
    gateway_ingress: Option<(String, String, bool)>,
) -> Result<SubmitPromptResult>
```

This helper should own:

- optional `GatewayIngressReceived` runtime event emission
- normal `UserPromptSubmitted` event
- task creation and task transitions
- prompt assembly using skill blocks
- existing tool / approval / background job paths

Do not duplicate the whole `SubmitPrompt` body in a second method.

**Step 4: 增加 gateway ingress app method**

Add app snapshots:

```rust
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtensionsCatalogSnapshot {
    pub gateways: Vec<GatewaySnapshot>,
    pub plugins: Vec<PluginSnapshot>,
    pub skills: Vec<SkillSnapshot>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewaySubmitPromptResult {
    pub session_id: String,
    pub task_id: String,
    pub task_lifecycle_state: String,
    pub created_session: bool,
    pub applied_skills: Vec<String>,
}
```

Add methods:

```rust
pub async fn list_extensions(&self) -> Result<ExtensionsCatalogSnapshot>

pub async fn submit_gateway_prompt(
    &self,
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<GatewaySubmitPromptResult>
```

`submit_gateway_prompt()` should:

1. Resolve the gateway from `extension_catalog`
2. Resolve each skill by name; fail fast on unknown skill
3. Read `(gateway_name, external_thread_id)` binding
4. If absent, call `start_session()`-equivalent internal path and upsert a binding
5. Emit `GatewayIngressReceived` with `binding_state = "CREATED"` or `"REUSED"`
6. Emit one `SkillContextAttached` runtime event per attached skill before model completion
7. Call the shared internal prompt helper

**Step 5: 更新 replay / transcript 相关逻辑**

In `prompt_assembly.rs`, extend the ignore list so replay does not turn the new runtime events into user/assistant messages:

```rust
RuntimeEventKind::GatewayIngressReceived | RuntimeEventKind::SkillContextAttached => {}
```

In `transcript_smoke.rs`, assert the runtime event stream includes the new kinds while transcript projection still only shows user/assistant turns.

**Step 6: 跑 app 测试**

Run:

```bash
cargo test -p zen-agent-app --test gateway_plugin_skills_runtime_smoke
cargo test -p zen-agent-app --test memory_context_smoke
cargo test -p zen-agent-app --test transcript_smoke
```

Expected: PASS.

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/skill_context.rs crates/zen-agent-app/src/prompt_assembly.rs crates/zen-agent-app/src/session_runtime.rs crates/zen-agent-app/src/lib.rs crates/zen-agent-app/tests/gateway_plugin_skills_runtime_smoke.rs crates/zen-agent-app/tests/memory_context_smoke.rs crates/zen-agent-app/tests/transcript_smoke.rs
git commit -m "feat: add gateway ingress and skill context runtime path"
```

### Task 5: 暴露 gRPC / CLI 的 extension product surface

**Files:**
- Modify: `crates/zen-agent-proto/proto/zen_agent/control_plane.proto`
- Modify: `crates/zen-agent-proto/tests/proto_smoke.rs`
- Modify: `bins/zen-agent-service/src/grpc.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/src/client.rs`
- Modify: `bins/zen-agent-cli/src/lib.rs`
- Modify: `bins/zen-agent-cli/src/main.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`

**Step 1: 定义 proto 消息和 service**

Extend `crates/zen-agent-proto/proto/zen_agent/control_plane.proto` with:

```proto
message GatewayDescriptor {
  string name = 1;
  string description = 2;
}

message PluginDescriptor {
  string name = 1;
  string description = 2;
  repeated string allowed_rpcs = 3;
}

message SkillDescriptor {
  string name = 1;
  string description = 2;
  repeated string context_titles = 3;
}

message ListExtensionsRequest {}

message ListExtensionsReply {
  repeated GatewayDescriptor gateways = 1;
  repeated PluginDescriptor plugins = 2;
  repeated SkillDescriptor skills = 3;
}

message SubmitGatewayPromptRequest {
  string gateway_name = 1;
  string external_thread_id = 2;
  string prompt_text = 3;
  repeated string skill_names = 4;
}

message SubmitGatewayPromptReply {
  string session_id = 1;
  string task_id = 2;
  string task_lifecycle_state = 3;
  bool created_session = 4;
  repeated string applied_skills = 5;
}

service ExtensionControl {
  rpc ListExtensions(ListExtensionsRequest) returns (ListExtensionsReply);
  rpc SubmitGatewayPrompt(SubmitGatewayPromptRequest) returns (SubmitGatewayPromptReply);
}
```

Do not add install/remove/update plugin RPCs in `P5-M1`.

**Step 2: 在 gRPC server 接线**

In `bins/zen-agent-service/src/grpc.rs`:

- implement `ExtensionControl` for `ControlPlaneGrpc`
- map `list_extensions()` from app snapshot to proto reply
- map `submit_gateway_prompt()` to proto reply
- register `ExtensionControlServer::new(grpc.clone())` in `serve_with_listener_shutdown_and_database_url(...)`

Representative mapping:

```rust
let reply = self
    .session_runtime
    .submit_gateway_prompt(
        request.gateway_name,
        request.external_thread_id,
        request.prompt_text,
        request.skill_names,
    )
    .await
    .map_err(map_session_runtime_error)?;
```

**Step 3: 新增 CLI 命令**

In `bins/zen-agent-cli/src/main.rs`, add:

```rust
Extensions,
GatewaySend {
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    #[arg(long = "skill")]
    skill_names: Vec<String>,
},
```

In `bins/zen-agent-cli/src/client.rs`, add:

```rust
pub async fn list_extensions(endpoint: String) -> Result<ExtensionsCatalogSnapshot>
pub async fn submit_gateway_prompt(
    endpoint: String,
    gateway_name: String,
    external_thread_id: String,
    prompt_text: String,
    skill_names: Vec<String>,
) -> Result<GatewayPromptSnapshot>
```

In `bins/zen-agent-cli/src/lib.rs`, add renderers:

```rust
pub async fn run_extensions_command(endpoint: String) -> Result<String>
pub async fn run_gateway_send_command(...) -> Result<String>
```

Output should stay plain text and align with existing CLI style, for example:

```text
gateway: gateway.loopback
thread: thread-1
session_id: ...
created_session: true
task_state: COMPLETED
skills: skill.safe-execution
```

**Step 4: 跑 gRPC / CLI 测试**

Run:

```bash
cargo test -p zen-agent-proto --test proto_smoke
cargo test -p zen-agent-service --test grpc_smoke grpc_list_extensions_returns_gateway_plugin_and_skill_catalog -- --exact
cargo test -p zen-agent-service --test grpc_smoke grpc_gateway_submit_reuses_session_binding -- --exact
cargo test -p zen-agent-cli --test cli_smoke extensions_command_lists_gateway_plugin_skill_catalog -- --exact
```

Expected: PASS.

**Step 5: Commit**

```bash
git add crates/zen-agent-proto/proto/zen_agent/control_plane.proto crates/zen-agent-proto/tests/proto_smoke.rs bins/zen-agent-service/src/grpc.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/src/client.rs bins/zen-agent-cli/src/lib.rs bins/zen-agent-cli/src/main.rs bins/zen-agent-cli/tests/cli_smoke.rs
git commit -m "feat: expose extension catalog and gateway ingress control plane"
```

### Task 6: 冻结 p5-m1 phase marker、baseline 文档与里程碑回链

**Files:**
- Modify: `crates/zen-agent-app/src/service_shell.rs`
- Modify: `crates/zen-agent-app/tests/service_shell_smoke.rs`
- Modify: `bins/zen-agent-service/tests/grpc_smoke.rs`
- Modify: `bins/zen-agent-cli/tests/cli_smoke.rs`
- Modify: `bins/zen-agent-tui/tests/tui_smoke.rs`
- Create: `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`
- Modify: `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`
- Modify: `docs/plans/v0.1/2026-05-05-p5-m1-gateway-plugin-skills-ingress-baseline-implementation-plan.md`

**Step 1: 升 phase marker 到 `p5-m1`**

Update `ServiceShellAppService::version()` and `session_shell()`:

```rust
phase: "p5-m1".to_owned()
```

Add supported RPCs:

```rust
"ListExtensions".to_owned(),
"SubmitGatewayPrompt".to_owned(),
```

Do not add plugin install, gateway config, or skill filesystem management RPCs yet.

**Step 2: 更新 outer smoke tests**

Representative assertions:

```rust
assert_eq!(reply.phase, "p5-m1");
assert!(reply.supported_rpcs.contains(&"ListExtensions".to_owned()));
assert!(reply.supported_rpcs.contains(&"SubmitGatewayPrompt".to_owned()));
```

Update:

- `crates/zen-agent-app/tests/service_shell_smoke.rs`
- `bins/zen-agent-service/tests/grpc_smoke.rs`
- `bins/zen-agent-cli/tests/cli_smoke.rs`
- `bins/zen-agent-tui/tests/tui_smoke.rs`

The TUI change should remain status-only; no new extension dashboard is required in `P5-M1`.

**Step 3: 写 baseline 文档**

Create `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`:

```markdown
# Zen Agent Gateway Plugin Skills Ingress Baseline

## 目的

冻结 `P5-M1` 已成立的 gateway / plugin / skills 接入 contract，使后续 `P5-M2+` 可以在不重开运行时 ownership 的前提下继续做 diagnostics、packaging 和兼容收口。

## P5-M1 已成立范围

- `gateway.loopback` 形式的通用 gateway ingress contract
- gateway external thread 到 service session 的 SQLite binding
- 静态 extension catalog：gateway / plugin / skill 三类 descriptor
- plugin 通过公开 control-plane RPC 消费 service 的产品 contract
- skill 通过静态 context block 注入 prompt assembly 的产品 contract
- `ListExtensions` / `SubmitGatewayPrompt` gRPC 与 CLI baseline

## 执行合同

- gateway 只提交消息，不拥有 session/task/runtime state
- gateway thread binding 只映射到 service session，不引入租户/namespace
- plugin 只能通过公开 control-plane surface 消费 service
- skill 只能影响 prompt context，不绕过 tool/policy/budget/sandbox
- runtime event stream 可以观察 gateway ingress 与 skill attach 事实

## 明确延后项

- Slack/Telegram/Discord/IDE 实际 adapter
- 文件系统扫描的 skills/ plugins/ 目录
- marketplace / dynamic loading / MCP / WASM
- profile/config migration
- plugin install/update lifecycle
- 企业治理、多租户、命名空间
```

**Step 4: 回链里程碑和路线图**

In `docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md`, under `P5-M1`, add:

- implementation plan link: `docs/plans/v0.1/2026-05-05-p5-m1-gateway-plugin-skills-ingress-baseline-implementation-plan.md`
- baseline link: `docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`
- acceptance evidence: extension catalog tests, gateway binding persistence tests, gateway/skill runtime smoke tests, gRPC/CLI extension smoke tests

In `docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md`, under Phase 5 key milestone documents, add:

- `2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md`

**Step 5: 跑回归**

Run:

```bash
cargo test -p zen-agent-app --test service_shell_smoke
cargo test -p zen-agent-service --test grpc_smoke
cargo test -p zen-agent-cli --test cli_smoke
cargo test -p zen-agent-tui --test tui_smoke
cargo test --workspace
```

Expected: PASS with `p5-m1` phase marker and new extension surfaces.

**Step 6: 回写计划实际差异**

If implementation differs, update this plan with:

- actual static descriptor names
- actual helper names for shared prompt submission
- actual runtime event payload fields
- actual gateway binding table/index names
- any deferred item added to keep the slice narrow

**Step 7: Commit**

```bash
git add crates/zen-agent-app/src/service_shell.rs crates/zen-agent-app/tests/service_shell_smoke.rs bins/zen-agent-service/tests/grpc_smoke.rs bins/zen-agent-cli/tests/cli_smoke.rs bins/zen-agent-tui/tests/tui_smoke.rs docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md docs/architecture/v0.1/2026-05-04-zen-agent-phase-5-development-milestones.md docs/architecture/v0.1/2026-05-04-zen-agent-project-roadmap.md docs/plans/v0.1/2026-05-05-p5-m1-gateway-plugin-skills-ingress-baseline-implementation-plan.md
git commit -m "docs: freeze p5 m1 gateway plugin skills baseline"
```

## 完成定义

`P5-M1` 完成时，应同时满足：

- service phase marker 已进入 `p5-m1`
- 至少一个通用 gateway ingress contract 能把外部 thread 稳定映射到 service-owned session
- gateway binding 在 SQLite 中持久化并可跨 reopen 复用
- extension catalog 能枚举 gateway / plugin / skill 三类 descriptor
- skill context 能在 prompt assembly 中以正式 contract 注入，而不是测试特例
- plugin 的公开消费面被文档化并通过 gRPC / CLI smoke test 证明
- runtime event stream 能观察 gateway ingress 与 skill attach 事实
- `P4-M4` 的 policy / budget / sandbox contract 不被绕过
- baseline 文档、里程碑链接和路线图链接齐备

## 明确不在本计划中实现

- 实际 Slack / Telegram / Discord / 微信等多平台 gateway adapter
- 文件系统自动发现 `skills/` / `plugins/` 目录
- plugin marketplace、动态加载、WASM、MCP server
- profile/config migration 和安装/升级流程
- plugin sandbox、billing、usage accounting
- 多租户、namespace、team/operator control plane
- packaging / deployment / compatibility retirement

## 实际落地差异

- app runtime 最终新增了两个 app-level 查询/提交面：
  - `list_extensions()`
  - `submit_gateway_prompt(...)`
- `submit_prompt()` 最终通过共享 helper `submit_prompt_for_session(...)` 复用普通会话与 gateway ingress 路径。
- gateway / skill runtime facts 最终落成两个 runtime event kind：
  - `GatewayIngressReceived`
  - `SkillContextAttached`
- `gateway_session_bindings` 实际继续复用主 `SqliteRuntimeStateStore`，没有单独拆新的数据库或 sidecar store。
- CLI 除 `extensions` 外，额外补了 `gateway-send` 作为最小回归入口，用于证明 gateway ingress 可通过公开 control-plane 使用。
