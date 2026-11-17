# `zen-agent` 整体框架设计与功能模块架构审评报告

**审评日期**：2026-11-17  
**审评范围**：`zen-agent` 全工作区（20 个 Cargo 成员包：13 个 `crates/*`、7 个 `bins/*`）  
**审评重点**：整体分层架构质量、是否存在过度设计与过度实现（Over-Engineering）、跨模块功能重复与职责重叠、收敛与重构路线图

---

## 📋 执行摘要

**核心结论：`zen-agent` 存在严重的过度设计（Over-Engineering）、仪式性抽象膨胀（Ceremonial Abstraction Bloat）以及跨版本的“地质沉积式”功能重叠。**

作为一个以**单机本地 SQLite + Loopback 守护进程**为核心运行形态的个人/小团队 Agent 系统，项目当前膨胀到了 **20 个 Workspace 包（13 个 Crate + 7 个 Binary）、1,095 个源码文件（约 35.8 万行生产代码）、895 个测试文件（约 31.6 万行测试代码，总计 ~67.4 万行 Rust/Proto 代码）以及 2,035 份 Markdown 设计/计划文档**。由于生成的异步状态机与 Clap AST 过于庞大，服务端 `bins/zen-agent-service/src/main.rs:61-70` 与 CLI `bins/zen-agent-cli/src/entry.rs:44-51, 120-127` 甚至必须手动派生 **16 MiB 栈空间的线程**才能避免启动即栈溢出（Stack Overflow）。

造成这一现象的根本原因并非业务复杂度本身，而是 **`v0.1` 至 `v0.23` 共 20+ 个小版本、上百个 Milestone（M1–M6）的演进过程中，每次迭代都通过新增概念、新增表、新增 Trait、新增 Shadow/Canary 门禁和适配层来“包裹”旧实现，却几乎从不彻底删除和合并旧机制**；同时，重达 10,421 行的架构源码字符串断言测试 `crates/zen-agent-app/tests/runtime_architecture_smoke.rs` 反向锁死了重构过程中的临时脚手架。

---

## 📊 一、整体框架画像与五维架构评分

### 1.1 工作区规模分布（生产代码 vs 测试代码）

| 包名 (Crate / Bin) | 生产源码文件 | 生产代码行数 | 测试文件 | 测试代码行数 | 架构定位与主要问题 |
|---|---:|---:|---:|---:|---|
| `crates/zen-agent-app` | 377 | 141,811 | 273 | 123,581 | **超级巨石 Crate（占生产代码 40%）**，内部叠床架屋达 6 层转发 |
| `crates/zen-agent-adapters` | 224 | 81,016 | 184 | 64,205 | 单体适配器包，`sqlite/` 目录独占 84 个文件（3.6 万行） |
| `crates/zen-agent-domain` | 83 | 36,445 | 77 | 20,969 | 领域模型层，混入大量 Wire 投影、版本化策略与精细状态枚举 |
| `bins/zen-agent-service` | 40 | 22,126 | 63 | 33,212 | 守护进程入口，仅 gRPC DTO 映射就占 ~1.1 万行 |
| `bins/zen-agent-cli` | 107 | 17,697 | 123 | 16,332 | CLI 客户端，含 31 个未展开 `$d` 的空壳脚本生成文件 |
| `crates/zen-agent-client` | 36 | 16,946 | 18 | 4,733 | 客户端 SDK，`mapping.rs` (173KB) + `snapshots.rs` (133KB) 占 70% |
| `crates/zen-agent-tui-app` | 59 | 13,980 | 56 | 16,616 | Ratatui 终端界面实现，含单文件 3,544 行的 `reducer.rs` |
| `crates/zen-agent-ports` | 86 | 7,427 | 50 | 10,500 | 定义了 **126 个 `pub trait`**（含 79 个细粒度 `*StorePort`） |
| `bins/zen-agent-acp` | 22 | 5,422 | 59 | 10,687 | Agent Client Protocol 适配进程 |
| `crates/zen-agent-proto` | 2 | 4,493 | 1 | 3,977 | 单一 `control_plane.proto` 定义 **209 个 RPC、612 个 Message** |
| `crates/zen-agent-presentation` | 14 | 3,601 | 7 | 1,740 | CLI/TUI 二次视图投影层 |
| `crates/zen-agent-core` | 7 | 1,681 | 10 | 1,401 | 名义上的 Core，实则 84% 是 `local_profile.rs` 配置解析 |
| `crates/zen-agent-llm-bridge` | 9 | 1,411 | 20 | 2,658 | `taiyi-llm-*` 到 `ChatModelPort` 的桥接层 |
| `bins/zen-agent-channeld` | 9 | 1,027 | 7 | 1,051 | **空壳守护进程**：`serve` 启动后仅等待 `ctrl_c()`，未启动任何监听或轮询 |
| `crates/zen-agent-http` | 11 | 1,010 | 13 | 2,457 | Mobile HTTP 路由层，与 `service/src/team_sessions.rs` 路由冲突 |
| `bins/zen-agent-sandbox-init` | 2 | 894 | 1 | 774 | 容器 PID 1 初始化进程，同时被作为库依赖链入 `app` 与 `adapters` |
| `crates/zen-agent-sandbox-protocol` | 1 | 720 | 1 | 255 | 自定义容器二进制帧协议 |
| `bins/zen-agent-document-worker` | 5 | 584 | 3 | 232 | 单一 Typst 模板渲染与 PDF/PNG 校验进程 |
| `crates/zen-agent-channel-composition` | 2 | 188 | 1 | 213 | 仅含 1 个结构体 `ChannelTransportRegistry` 的多余包装 Crate |
| `bins/zen-agent-tui` | 4 | 46 | 4 | 227 | `autobins = false`，无 `main.rs`，仅 23 行转发函数 |

### 1.2 文档膨胀统计

`docs/` 目录下共沉积了 **2,035 份 Markdown 文档**：
- `docs/plans/`：**1,204** 份
- `docs/operations/`：**382** 份
- `docs/architecture/`：**321** 份
- `docs/superpowers/`：**123** 份
- 其他：**5** 份

### 1.3 五维审评得分

| 审评维度 | 评分 | 核心评价 |
|---|---|---|
| **1. 架构设计 (Architecture)** | **4.5 / 10** | 宏观上采用 Hexagonal（Domain → Ports → Adapters → App → Service），但微观上严重退化为**空转转发链**、**巨型上帝服务**与**跨层反向依赖** |
| **2. 性能优化 (Performance)** | **5.0 / 10** | 热路径存在大量冗余 SQL 查询、全表扫描后内存过滤、每条记忆写入双写 FTS + `COUNT(*)`、历史回读多次重复鉴权与 SHA-256 重算、16MiB 线程栈开销 |
| **3. 可观测性 (Observability)** | **6.5 / 10** | 事件溯源（`runtime_events`）与诊断快照极度详尽，但**可观测性本身严重过度设计**（仅上下文证据就有 50KB Wire 投影，诊断烟雾测试单文件达 298KB） |
| **4. 可测试性 (Testability)** | **5.0 / 10** | 测试数量极其庞大（31.6 万行），但大量测试依赖 `zen-agent-app/src/lib.rs` 暴露的百余个 `*_for_test` 内部函数，且用 `fs::read_to_string` 对源码做字符串匹配，严重阻碍重构 |
| **5. 代码质量 (Code Quality)** | **5.5 / 10** | Rust 类型安全与错误处理规范较好，但代码重复率极高（5 层 DTO 映射、5 套内存句柄缓存、4 套审批词汇表），且残留大量未完成重构桩文件与假实现 |

---

## 🔍 二、过度设计与过度实现的五大核心症状

### 2.1 单一 SQLite 实例被拆成 71 个 Store Trait 并装箱 47+ 次

- **Port Trait 碎片化**：`crates/zen-agent-ports/src/` 在 86 个文件中定义了 **126 个 `pub trait`**，其中 **79 个是持久化 `*StorePort` / `*LedgerPort` / `*Reader`**：
  - 会话技能被拆成 4 个 Store Trait（`SkillAttachmentProposalStorePort`、`SessionSkillStateStorePort`、`SessionSkillConfirmationStorePort`、`SessionSkillOperationsStorePort`）
  - 记忆被拆成 5 个 Store Trait（`MemoryStorePort`、`MemoryEvidenceStorePort`、`MemoryFtsMaintenancePort`、`MemoryVectorIndexPort`、`MemoryDepositionStorePort`）
  - 上下文与压缩被拆成 6 个 Store Trait（`ContextGuardStorePort` [仅 1 个方法]、`ContextProjectionStorePort`、`WorkspaceReductionPolicyStorePort`、`ReductionMetricsStorePort`、`CanaryPromotionStorePort`、`WorkspaceFrontierRuntimePolicyStorePort`）
  - 通道被拆成 6 个 Store Trait、MCP 被拆成 6+ 个 Store Trait、学习与技能被拆成 6+ 个 Store Trait。
- **单一实现者**：生产环境中唯一实现这些 Store 的是包裹 `sqlx::SqlitePool` 的同一个结构体 `SqliteRuntimeStateStore`（`crates/zen-agent-adapters/src/sqlite/mod.rs:105-109`），它在 84 个文件中实现了 **71 个 `*Port` Trait**，而 `crates/zen-agent-adapters/src/sqlite/schema.rs` 单文件内联了 **4,036 行（140 KB）** 的 SQL DDL 与迁移逻辑。
- **装配爆炸**：在 `crates/zen-agent-app/src/app/runtime_builder.rs:1581-1794` 中：
  1. `build_sqlite_runtime_architecture_with_tooling` 将同一个 `store: SqliteRuntimeStateStore` 克隆成 `Arc::new(store.clone())` **16 次**塞入 `RuntimeOptions`（其中 `TeamWorkspaceStoreBundle::from_store` 内部又将其克隆为 7 个 Trait Object 字段）。
  2. 随后调用拥有 **24 个泛型参数**（`<S, E, T, TE, TC, AR, BJ, N, CG, P, W, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>`）和 **33 个函数参数**的 `build_runtime_architecture`，把同一个 `&store` 作为参数连续传入 **19 次**（`&store, &store, &store, ...`）。
  3. 在 `build_runtime_architecture` 内部（`runtime_builder.rs:1978-2030`），这些引用再次被克隆并装箱为 `RuntimeDependencyHandles`（`app/composition.rs:448-496`）上的 **47 个独立 `Arc<dyn *Port>` 字段**，最后分发给 14 个 `*ServiceDeps` 结构体。

### 2.2 `zen-agent-app` 内部 6 层透传（单次调用历经 10 跳与 5 层 1 行转发）

在 `crates/zen-agent-app/src/`（377 个文件，141,811 行）内部，每一个业务域被同时拆散在 **6 套平行的模块层级**中：

1. **顶层领域目录 `src/<domain>/`**：如 `src/session/`（19,869 行）、`src/extensions/`（9,338 行）、`src/channel/`（6,271 行）、`src/memory/`（4,421 行）、`src/task/`（3,079 行）、`src/stewardship/`（2,104 行）等。每个目录下包含 `api.rs`、`snapshot.rs`、`workflow/*.rs` 以及 `service.rs`（定义公开门面 `<Domain>AppService<'a>` 和内部 `<Domain>RuntimeBoundary` Trait）。
2. **内部边界适配层 `src/app/boundaries/*.rs`**（9 个文件，3,897 行）：将 `<Domain>RuntimeBoundary` 实现在 `RuntimeArchitecture` 上，几乎每个方法都是 **1 行原样转发**：
   ```rust
   async fn list_extensions(&self) -> anyhow::Result<ExtensionsCatalogSnapshot> {
       RuntimeArchitecture::list_extensions(self).await
   }
   ```
3. **组合与固有委托层 `src/app/composition/*.rs` + `src/app/runtime_architecture_*_delegates.rs`**（10 个文件，6,467 行）：在 `RuntimeArchitecture` 上定义固有方法，再次 **1 行转发**给 `self.services.<domain>` 或 `self.coordinator`。其中 `app/runtime_architecture_learning_delegates.rs`（通过 `include!` 引入）顶着 `#[allow(dead_code)]`，包含 **28 个完全无人调用的死方法**。
4. **运行协调器层 `src/app/coordinator.rs`**（216 行）：包裹 `Arc<RuntimeServices>`，提供 19 个 **1 行转发**方法，外加一个硬编码常量方法 `pub(crate) const fn business_command_count(&self) -> usize { 9 }`。
5. **内部跨服务契约层 `src/app/contracts.rs`**（1,125 行，文件头 `#![allow(dead_code)]`）：定义 **36 个内部 `pub(crate) trait`**（其中 `PromptSubmitExecutor` 单个 Trait 就有 30+ 个方法）。
6. **内部上帝服务层 `src/app/services/<domain>.rs`**：
   - `app/services/task.rs`：**4,371 行（184.7 KB）**
   - `app/services/extensions.rs`：**4,349 行（179.4 KB）**
   - `app/services/prompt_context.rs`：**3,227 行（137.0 KB）**
   - `app/services/stewardship.rs`：**2,482 行（104.5 KB）**
   - `app/services/memory.rs`：**1,777 行（71.2 KB）**
   - `app/services/channel.rs`：**1,662 行（64.8 KB）**
   - `app/services/knowledge.rs`：**1,597 行（68.3 KB）**
   - `app/services/learning.rs`：**1,594 行（63.0 KB）**

**具体调用链追踪（以 `StartSession` 为例）**：
```mermaid
flowchart TD
    S1["1. ControlPlaneGrpc::start_session<br/>(bins/zen-agent-service/src/grpc/session_skill_control.rs:775)"]
    S2["2. ZenAgentApp::session()<br/>(crates/zen-agent-app/src/app/runtime.rs:66)<br/>将 &RuntimeArchitecture 同时作为 2 个 dyn Trait 传入"]
    S3["3. SessionAppService::start_session_with_input<br/>(crates/zen-agent-app/src/session/service.rs:205)<br/>【1行转发 + dyn SessionAppRuntimeBoundary 动态分发】"]
    S4["4. <RuntimeArchitecture as SessionAppRuntimeBoundary>::start_session_with_input<br/>(crates/zen-agent-app/src/app/boundaries/session.rs:29)<br/>【1行转发】"]
    S5["5. RuntimeArchitecture::start_session_with_input<br/>(crates/zen-agent-app/src/app/composition/accessors_and_sessions.rs:254)<br/>【1行转发】"]
    S6["6. RuntimeCoordinator::start_session_with_input<br/>(crates/zen-agent-app/src/app/coordinator.rs:40)<br/>【1行转发】"]
    S7["7. SessionService::start_session_with_input<br/>(crates/zen-agent-app/src/app/services/session.rs:131)<br/>【真正执行业务逻辑 + 3次 dyn StorePort 动态分发】"]
    S8["8. <SqliteRuntimeStateStore as SessionStorePort>::create_session<br/>(crates/zen-agent-adapters/src/sqlite/session_store.rs:149)"]
    S1 --> S2 --> S3 --> S4 --> S5 --> S6 --> S7 --> S8
```

### 2.3 架构测试反向绑架生产代码（为了凑数字而写假逻辑）

为什么 `session_runtime.rs` 删除后，上述 5 层中间迁移脚手架没有被清理？
因为全仓最大的文件 `crates/zen-agent-app/tests/runtime_architecture_smoke.rs`（**10,421 行 / 410.7 KB**）使用 `fs::read_to_string` 读取源码文件做子串断言：
- 强制要求 `contracts.rs`、`boundaries/*.rs`、`composition/*.rs`、`services/*.rs` 中存在特定方法签名字符串；
- 在 `runtime_service_dependency_counts_match_m1_design`（`runtime_architecture_smoke.rs:5842`）中硬编码断言每个 Service 的 `dependency_count()` 返回值；
- 导致 `SessionService::dependency_count()`（`app/services/session.rs:112-124`）在 `SessionServiceDeps` 已有 10 个字段的情况下，**故意漏掉 3 个字段不统计，只为了凑出测试要求的返回值 `7`**；
- 导致 `PromptExecutionEngine`（`app/services/prompt_execution.rs`）为了维持 `dependency_count() == 0`，定义一个空的单元结构体 `PromptExecutionEngineDeps`，再通过 30+ 个方法的 `&dyn PromptSubmitExecutor` 回调 `RuntimeArchitecture`（`app/boundaries/model.rs`，1,679 行）。

### 2.4 表面完备、内里空壳或硬编码的仪式性实现（Theater Implementation）

1. **空壳守护进程 `bins/zen-agent-channeld`（1,027 行）**：
   - `bins/zen-agent-channeld/src/lib.rs:23-59` 中的 `run_channeld_runtime` 在校验配置后，将状态设为 `"configured"`，然后**直接执行 `ctrl_c().await` 等待退出**——从未启动 `serve_feishu_webhook_until_shutdown`，从未调用 `run_email_poll_loop`，也从未连接 `ChanneldServiceClient`。
   - 其 `email_poll.rs:134-179` 中的 `run_email_poll_loop` 根本没有循环（只执行一次 `poll_email_once`），而 `feishu_webhook.rs:146-154` 将时间戳硬编码为 `"2026-07-07T00:00:00Z"`。
2. **被阉割的 `memory.recall_on_demand` 工具**：
   - 当 LLM 调用 `memory.recall_on_demand` 时，`crates/zen-agent-app/src/memory/workflow/on_demand_recall.rs:109-173` 中的 `MemoryRecallCitationPayload` 没有 `content` 字段，且第 124–126 行显式执行 `for citation in &mut citations { citation.title.clear(); }`（甚至有单测 `on_demand_recall_projects_metadata_without_raw_content` 专门断言输出 JSON 不含标题和内容），同时系统内没有任何 `memory.read` 工具——LLM 只能拿到 UUID、分数和查询词，拿不到任何记忆文本。
3. **67 KB 的 Hook 系统仅允许 `AuditOnly`**：
   - 横跨 `domain/src/hook.rs`、`ports/src/hook_registry.rs`、`adapters/src/sqlite/hook_registry.rs`、`app/src/hook.rs`（共 1,636 行）实现了 5 种 `HookActionKind` 的存储与 Dry-run 投影，但 `domain/src/hook.rs:111-113` 的 `is_allowed_in_v0_6_4()` 硬编码只放行 `Self::AuditOnly`，其余全部报错 `"hook.action.execution_deferred"`。
4. **55 KB 的 `ManagedRuntime` 硬编码桩**：
   - `crates/zen-agent-adapters/src/managed_runtime.rs:24` 硬编码 `MANAGED_RUNTIME_PLATFORM = "test-platform"`，手动指定路径时永远返回 `process_probe_unavailable_evidence`（第 55–61 行）；而 `app/services/extensions.rs:2861` 的 `run_dependency_preparation_proposal` 硬编码返回 `"Dependency preparation run is disabled in v0.7.9-M2."`。
5. **复制粘贴且无条件报错的本地执行器**：
   - `crates/zen-agent-adapters/src/tools/local_skill_executable_tool_executor.rs` 与 `local_plugin_executable_tool_executor.rs`（共 424 行，98% 代码重复）的 `execute_tool`（第 209–211 行）直接返回 `Err(anyhow!("sandbox.backend_unavailable"))`。
6. **生产代码混入专用测试 Fixture（`ConstrainedProcessDescriptor`，24.1 KB）**：
   - `crates/zen-agent-app/src/app/constrained_process_descriptor.rs` 文档注释写明仅用于 M6 Docker 测试（只接受 `emit-alpha`、`emit-beta`），却作为一等字段挂在生产 `ToolServiceDeps` 上，并在每次工具准入（`admission_gate.rs:150, 656`）和容器分发（`container_dispatcher/process.rs:49, 134`）中参与分支判断。
7. **45 个遗留的 1 行注释空壳文件**：
   - `bins/zen-agent-cli/src/args/*.rs`（17 个文件）、`commands/*.rs`（11 个文件）、`dispatch/*.rs`（3 个文件）共 **31 个文件**仅含一行未展开 Shell 变量的注释：`//! $d domain clap surface.`。
   - `crates/zen-agent-app/src/` 下有 **14 个文件**（如 `stewardship/workflow/{follow_ups,goals,watch_triggers}.rs`、`task/workflow/lifecycle.rs`、`autonomy/workflow/{decisions,delegation}.rs` 等）仅含一行 `// ... workflow will move here.`。

### 2.5 Crate 边界错位与编译依赖传染

- **`zen-agent-core` 名不副实**：7 个文件共 1,681 行，其中 `local_profile.rs` 占 1,419 行（84%），其余为 72 行旧版截断函数和 4 个微型配置结构体（如 8 行的 `history_evidence_config.rs`）。`zen-agent-domain` 不依赖它，它反而依赖 `zen-agent-domain`。
- **`zen-agent-client` 被迫编译全套后端领域层**：`zen-agent-client` 仅为了使用 `crates/zen-agent-adapters/src/mcp_oauth_token_store.rs:14-97` 中 28 行的 `KeyringProtectedSecretBackend`，开启了 `zen-agent-adapters/protected-secrets` 特性，从而将 `zen-agent-domain`（3.6 万行）、`zen-agent-ports`（7,400 行）和 `zen-agent-sandbox-protocol` 全部传染给所有客户端（`cli`、`tui`、`acp`）。
- **`bins/zen-agent-tui`（46 行）与 `crates/zen-agent-channel-composition`（188 行）无独立存在价值**：`zen-agent-tui` 设置了 `autobins = false` 且无 `main.rs`，仅含 23 行转发函数调用 `zen_agent_tui_app::run_preview`，只因 `cli_v0_18_4_tui_retirement_contract.rs:33` 断言源码中包含 `"zen_agent_tui::launch("` 而保留至今。

---

## 🔄 三、八大重复与重叠功能模块深度拆解

### 重叠域 1：上下文压缩与折叠 —— **6 套并行机制 + 4 套独立熔断器**

围绕“控制发给 LLM 的上下文窗口占用”这一件事，系统中并存 **6 套机制**：

1. **Legacy 启发式截断**：`crates/zen-agent-core/src/compression.rs:30-72`（`compress_transcript_for_context`，超过 4 条消息时将旧消息截断为 160 字符）。
2. **Prompt Section 组装与裁剪**：`crates/zen-agent-app/src/session/workflow/prompt_sections.rs` 与 `submit_prompt.rs:813-820, 901-913`。
3. **全局候选规划器（Global Context Planner）**：`crates/zen-agent-app/src/session/context_planning/planner.rs:14-208` 与 `preparation.rs:249-399`（将消息/工具/Section 包装为 `ContextCandidate`，带 `Legacy` / `Shadow` / `Planned` 模式切换）。
4. **四阶段 Reduction 流水线**：`crates/zen-agent-app/src/session/reduction/pipeline.rs:224-450`（依次执行 `ToolProjectionReload` → `Microcompact` → `DeterministicAutocompact` → `TranscriptLlmAutocompact`）。
5. **Bounded Frontier 确定性折叠**：`crates/zen-agent-app/src/session/workflow/frontier/{planner,fold,semantic_facts}.rs`、`bounded_frontier.rs`、`app/frontier_rollout.rs`：
   - **严重设计缺陷**：`semantic_facts.rs:28-293` 中的 `project_event` 忽略了 `UserPromptSubmitted`、`AssistantTurnCompleted` 和 `ToolCallCompleted`，只提取任务状态变更和模型调用长度等元数据；而 `app/frontier_rollout.rs:193-252` 的 `apply_frontier_rollout_to_messages` 将保护窗口前的所有历史消息打包成单个 `Foldable` 帧，直接替换为不含任何对话正文的 `ZEN_AGENT_DETERMINISTIC_FRONTIER_V1\n{...}`！
   - 同时，`bounded_frontier.rs`（20KB）和 `frontier_commit.rs`（12.5KB）实现了复杂的 CAS 冲突重算循环（`FrontierConflictRecomputeStep`），但生产入口 `frontier_rollout.rs:99-111, 312` 传入的是永远返回 `Ok(None)` 的 `NoConflictRecompute`。
6. **Semantic Fold 语义折叠**：`crates/zen-agent-app/src/session/workflow/semantic_fold/coordinator.rs:81-328`。

配套还有 **4 套互不共享的压缩熔断器（Circuit Breaker）**：
- `ContextGuardState`（`domain/src/context.rs:1441-1505`、`sqlite/context_guard_store.rs`）
- `LlmCompactionBreakerRecord`（`domain/src/context_projection.rs:275-317`）
- `FrontierStoreBreakerRecord`（`domain/src/context_frontier_store.rs:130-206`）
- `SemanticFoldBreakerRecord`（`domain/src/semantic_fold.rs:207-307`）

以及横跨 7+ 个结构体的上下文诊断证据重复拷贝（`ContextControlEvidenceV2` 26KB vs `ContextControlEvidenceWireV2` 50KB vs `PromptAssemblyTrace` vs `PromptContextSnapshot`）。

---

### 重叠域 2：记忆、知识、历史与检索 —— **6 类记忆注入 + 2 套向量索引 + 2 套 FTS + 5 套内存句柄缓存**

1. **每次 Prompt 组装同时查询并注入 6 种重叠的“记忆/事实”表示**（`crates/zen-agent-app/src/app/services/prompt_context.rs:755-942`）：
   - `MemoryRecord`（`memories` 表的 `USER` / `WORKSPACE` / `SESSION` 记录）
   - `working_memories`（`prompt_context.rs:986-1072`：全表拉取 `USER` 记忆后在 Rust 中过滤 `title.starts_with("working.user.")`）
   - `tool_rule_memories`（`prompt_context.rs:1306-1388`：查询 `memory_deposition_candidates WHERE kind = 'tool_rule' AND state = 'accepted'`，随后在循环中执行 **N+1 次 `get_memory(&id)`**）
   - `MemoryEvidenceChunk`（`memory_evidence_chunks` 表，每轮 Prompt 分别按 `GOAL`、`SESSION`、`WORKSPACE` 查询 3 次；且每次摄入都会在 `app/services/memory.rs:1073-1087` 中派发 `memory_evidence.rescore` 和 `memory_evidence.summary` 两个空操作后台任务）
   - `MemoryDepositionCandidate` + `MemoryImportanceRecord`
   - `ProfileFact`（`profile_facts` 表）
2. **两套并行的向量索引与两套 FTS 表**：
   - `SqliteRuntimeStateStore` 上的 `MemoryVectorIndexPort`（`sqlite/memory_store.rs:742-942`）在 `memory_vector_index` 表中存分词字符串，用词项重合数 `overlap * 100_000` 冒充向量分数，且只扫描前 `RAW_VECTOR_SCAN_LIMIT = 512` 条记录。
   - `SemanticMemoryIndex`（`zen-agent-app/src/memory/semantic/index.rs:251-376`）同样实现 `MemoryVectorIndexPort`，底层跨越 **6 张新 SQLite 表**（`semantic_memory_generations`、`semantic_memory_vectors`、`semantic_memory_read_leases` 等），每次查询在 SQLite 中写入 5 秒读租约，并在 Rust 中暴力分页扫描最多 10,000 个 `f32[384]` 向量。
   - 每次写入记忆（`sqlite/memory_store.rs:991-1026`）在事务内双写 `memory_fts` 和 `memory_fts_v2`，并执行 `SELECT COUNT(*) FROM memory_fts` 更新元数据表；每次 FTS 查询（`memory_fts_v2.rs:58-83`）都先跑一次跨表 `LEFT JOIN` 聚合查询验证 `memory_lexical_revision() == 2`。
3. **两套并行的记忆召回流水线（`Legacy` vs `Normalized`）与自锁的向量门禁**：
   - `prompt_context.rs:131-733` 同时维护 Legacy 召回与 Normalized 融合召回，外加 Shadow 对比器 `MemoryRecallShadowDiff`。
   - 当开启混合召回时，`vector_gate`（`prompt_context.rs:332-441`）每轮扫描最多 10,000 条 `runtime_events`（`sqlite/memory_store.rs:536-638`），且 `determine_vector_candidate_readiness`（`domain/src/memory.rs:634-657`）要求必须同时满足：工作区记忆 ≥50 条、7 天内 `memory.recall_on_demand` 调用 ≥100 次、`skipped_rate > 0.15 || keyword_fallback_rate > 0.20`（即词法搜索效果好时反而禁止启用向量搜索！）等 7 项严苛条件，否则直接阻断向量通道。
4. **历史证据服务（`HistoryEvidenceService`）的多重偏执校验**：
   - 在 `sqlite/history_search.rs:16-274`、`history_read.rs:17-231` 与 `zen-agent-app/src/history/service.rs:36-279` 中：每次搜索先建临时表 `temp.history_allowed_sessions`；对每个 FTS 命中不信任 `history_messages.body`，回查 2 次 `runtime_events`、解析 JSON 并重算 SHA-256；接着 `HistoryEvidenceService::search_inner` 第二次解析权限范围并调用 `verify_anchors`，开启第二个事务对每个命中**再跑一遍** 4 表鉴权查询 + 2 次事件查询 + JSON 解析 + SHA-256 重算！
   - 在 `read_inner` 中更是解析了 **3 次**权限范围，并在 `history_read.rs:178-188` 中对每条超长消息用 `while lo < hi` 二分循环反复调用 `serde_json::to_vec(&page)` 来探测截断长度。
5. **5 套高度重复的进程内引用句柄/租约缓存**：
   - `HistoryReferenceStore`（`zen-agent-app/src/history/references.rs:19`）
   - `KnowledgeReferenceStore`（`zen-agent-app/src/retrieval/knowledge_references.rs:12`）
   - `WebSnapshotStore`（`zen-agent-app/src/retrieval/snapshots.rs:87`）
   - `ZenKbBindingStore`（`zen-agent-adapters/src/knowledge/zenkb/bindings.rs:95`）
   - `KnowledgeUseTracker`（`zen-agent-app/src/knowledge/feedback/tracking.rs:45`）
   - 5 套实现均手写 `Mutex<BTreeMap/HashMap>` + 15 分钟 TTL + 128/2048 容量上限 + 两阶段 `prepare`/`commit` 租约 + `serde_json::to_vec` 再 `from_slice` 压缩 `String` 容量的重复代码。

---

### 重叠域 3：审批与安全策略 —— **4 代风险词汇表 + 3 套并行审批存储与流转通道（~560 KB / 1.34 万行）**

| 层级 | 核心文件 | 大小 / 行数 | 角色与重叠点 |
|---|---|---:|---|
| Domain | `approval_lifecycle.rs` + `approval_authority.rs` | 53.0 KB / 1,398 行 | v0.20 作用域审批（7 状态生命周期 + 8 状态审计状态机 + 授权范围） |
| Domain | `policy_tool_approval.rs` + `policy.rs` + `approval.rs` + `security.rs` | 34.5 KB / 979 行 | 混杂 Legacy 审批记录、v0.20 安全风险分级、v0.23 策略工具回放与团队审批模式 |
| App | `scoped_approval_handoff.rs` | 87.9 KB / 2,148 行 | v0.20 进程/沙箱/输出/提示词审批流转 + 内存 `pending` 映射表 |
| App | `services/tool/admission_gate.rs` | 57.2 KB / 1,301 行 | 5 路分支的工具准入闸门 |
| App | `opaque_shell_admission.rs` + `mcp_stdio_admission.rs` | 40.5 KB / 1,062 行 | 为 `native.shell.run` 和 `mcp.__connect` 构建沙箱执行计划 |
| App | `policy_tool_approval_handoff.rs` + `approved_tool_continuation.rs` | 45.6 KB / 1,107 行 | 非进程工具与 v0.23 会话容器工具的旁路审批包装与恢复 |
| App | `services/task.rs`（第 124–1560 行） | ~58.0 KB / ~1,430 行 | 审批决议、回合绑定、过期清扫、Legacy 与 Policy 对账 |
| Adapters | `sqlite/approval_authority_store.rs` | 111.9 KB / 2,492 行 | v0.20 审批存储（实现 25 个方法的 `ApprovalAuthorityStorePort`） |
| Adapters | `sqlite/approval_migration.rs` + `approval_request_store.rs` | 71.8 KB / 1,748 行 | Legacy 审批表（v0.20 已封禁写入）+ 1,008 行三阶段数据库文件重命名迁移器 |
| Adapters | `sqlite/policy_tool_approval_store.rs` + `approval_cards.rs` | 38.8 KB / 770 行 | `policy_tool_bindings` 旁路表 + 飞书审批卡片表 |

- **4 代风险与审批枚举并存**：Gen 1 `PolicyDecisionOutcome`、Gen 2 `McpToolRiskClass`、Gen 3 `RiskClass`/`ApprovalMode`/`ApprovalScope`、Gen 4 `ToolRiskClass`/`ToolApprovalMode`。
- **3 条审批轨道并存**：
  1. Legacy `ApprovalRequestRecord`（写入已禁用，但保留全套读取、对账与 1,008 行迁移器）；
  2. v0.20 `ScopedApprovalHandoff`（内存中保存不可序列化的 `Arc<TempDir>`，进程重启即丢失；其 `brokered.output.apply` 分支已退役报错 `"approval.output.path_retired"`，但数据库表 `pending_output_bindings_v1` 与每 5 秒过期清扫仍在运行）；
  3. `PolicyToolApprovalHandoff`（为适配 `ScopedApprovalRequestRecord` 表结构而伪造假的 `SandboxExecutionPlan` 摘要，外挂 `policy_tool_bindings` 表，并向工具 `input_json` 注入 `__zen_session_binding`、`__zen_workspace_binding`、`__zen_repository_binding` 等魔术字段）。

---

### 重叠域 4：沙箱与文件系统执行 —— **2 套 Docker 容器架构 + 2 套底层 OS 文件引擎（~730 KB / 1.85 万行）**

1. **同一代码库维护两套完全割裂的 Docker 运行时**：
   - **架构 A（v0.20 一次性快照沙箱 `DockerSandboxRuntime`，合计 ~650 KB）**：包含 `adapters/src/sandbox/docker*`（415 KB / 11,358 行）、`domain/src/sandbox_*`（113 KB）、`app/src/sandbox_execution/*`（115 KB）、`zen-agent-sandbox-init`（36 KB）、`zen-agent-sandbox-protocol`（24 KB）。每次执行单条命令都要：全量拷贝并哈希工作区目录（上限 1MB）→ 手写解析 Linux ELF64 头校验静态二进制 → 运行 Canary 容器 → `docker create` → `docker inspect` 逐字段核验 → 更新 6 状态 SQLite 意图日志（`CrashSafeExecutionCoordinator`）→ 启动 `zen-agent-sandbox-init` 走自定义二进制帧协议 → `docker cp` 拷出结果。
   - **架构 B（v0.23 会话长驻容器 `DockerSessionContainers`，仅 21 KB，528 行）**：位于 `crates/zen-agent-adapters/src/sandbox/session_container.rs`，直接绕过上述 650 KB 的全部组件，使用 `docker create --mount=type=bind,src=<workspace>,dst=/workspace ... python3 -c "time.sleep(2147483647)"` 创建长驻容器，并通过 `docker exec -i` 运行 `/opt/zen-agent/session-worker`！
2. **两套重复的底层 OS 防穿越文件系统引擎**：
   - `crates/zen-agent-adapters/src/filesystem_access/`（25 KB，743 行）：实现 `PinnedWorkspace` / `PinnedParent` 句柄逐级打开与重解析点校验，供内置文件与编辑工具使用。
   - `crates/zen-agent-adapters/src/filesystem_broker/`（70.9 KB，2,061 行）：使用 Windows `ntdll!NtCreateFile` 原生系统调用与 Linux `SYS_openat2` / `RENAME_EXCHANGE` 实现第二套原子文件写回引擎（`FilesystemWorkspaceOutputBroker`），专门服务于已退役的 `brokered.output.apply`。

---

### 重叠域 5：技能（Skills）、扩展、生态、MCP 与学习系统（~1.15 MB / ~3 万行）

1. **上帝服务 `ExtensionService`（`app/services/extensions.rs`，179.4 KB / 4,544 行）**：
   - `ExtensionServiceDeps` 注入了 **30 个依赖项**，横跨技能目录、技能包状态、技能生命周期注册表、技能编写服务、工具注册表、5 个 MCP 存储、远程注册表、可执行源生命周期、技能反馈学习、会话技能状态与沙箱进程桥。
2. **4 套重叠的 Skill 模型（~680 KB / ~17,800 行）**：
   - **文件系统技能包**：`FilesystemSkillCatalog`（101.9 KB）+ `SkillPackageStateStore`
   - **学习候选与版本化技能注册表**：`skill_candidate.rs` + `skill_lifecycle.rs` + `SkillRegistryStore`（21.8 KB）
   - **会话技能提案、确认与使用投影**：为了往会话挂载一段 Prompt（`SkillContextBlock`），构建了提案状态机、V1/V2 双版本绑定摘要、3 张 SQLite 表（`session_skill_store.rs` 42.1 KB + `session_skill_state.rs` 56.0 KB + `skill_preview.rs` 42.5 KB），并在 v0.21 又新增 `skill_usage.rs`（35.4 KB）与 `skill_daily_plan.rs`
   - **技能有效性反馈**：`skill_effectiveness.rs`（20 KB）+ `sqlite/skill_effectiveness_feedback_store.rs`（24.3 KB）+ `learning/skill_effectiveness.rs`（22.7 KB）
3. **5 套重叠的技能就绪/原因码枚举**：
   - `SkillPackageReadinessReasonCode`（13 变体）、`SkillLifecycleReadinessReasonCode`、`SkillReasonCode`（37 变体）、`SessionSkillReasonCode`（25 变体）、`SkillAuthoringDiagnosticReasonCode`（27 变体），外加 `EcosystemReasonCode`（16 变体）。
4. **3 套重复的 MCP Server 配置结构体与 3 套 MCP Stdio 会话实现**：
   - 配置结构体重复：`zen_agent_adapters::McpServerConfig`、`McpOperatorConfigInput`、`McpRegistryDraft`。
   - Stdio 会话重复：v0.20 `SandboxProcessBridge::mcp_sessions`、v0.23 `container_dispatcher/session_mcp.rs`（`SessionMcpPool`）、以及 `adapters/src/mcp_stdio.rs`。
5. **Learning / Archivist 规则剧场（Rule-based Theater）**：
   - `learning/workflow/profile_projection.rs:14-49` 与 `skill_candidate.rs:14-140` 仅用 `if/else` 匹配 3 个硬编码英文条件（`concise` + `plan`、`ApprovalDenied`、`cargo test`/`pytest`/`workspace`）。
   - `memory/workflow/archivist.rs:61-83` 仅匹配单行 `"i prefer "` 或包含 `"decision:"` / `"we chose"` 的文本。
   - `learning/workflow/experience.rs:142-219` 仅靠匹配回复文本行首 `LEARNING_INTENT: kind=...` 提取学习意图，且 6 种意图中有 4 种在 `app/services/learning.rs:291-299` 中直接返回 `"learning intent target is deferred in M3"`。

---

### 重叠域 6：Task、Background Job、Maintenance Job、Scheduler、Stewardship 与 Autonomy（~2.15 万行）

1. **3 张同质作业表 + 单机 SQLite 上的 2 套分布式租约引擎**：
   - `BackgroundJobRecord`（`domain/src/background_job.rs`）与 `MaintenanceJobRecord`（`domain/src/maintenance_job.rs`）字段几乎完全一致。
   - `maintenance_jobs` 全仓仅用于 `"memory_fts.backfill"`，且消费函数 `run_due_maintenance_jobs_once`（`sqlite/mod.rs:216`）**从未在任何生产代码中被调用**。
   - `background_jobs` 因强制要求 `task_id` 外键，导致 `TaskService::register_memory_archivist_threshold_check`（`app/services/task.rs:1959-1972`）每次入队后台作业都要先向 `tasks` 表插入一条假的 `TaskRecord`（`turn_id: ""`）；而其中的 `memory_evidence.rescore` 与 `memory_evidence.summary` 在 `task/workflow/background_jobs.rs:40-47` 中是纯空操作（No-op）。
   - 单机 SQLite 上同时实现了 `BackgroundJobExecutionRecord`（`sqlite/background_job_store.rs` 38KB）和 `ScheduledAutomationExecutionRecord`（`sqlite/stewardship_store.rs` 88KB）**两套分布式租约/Fencing Token/心跳续期/死信引擎**，再用 `scheduler_operations_store.rs:24-60` 的 `UNION ALL` 拼合查询。
2. **5 层延迟/子任务模型重叠**：
   - `TaskGraphService`（`task/graph_service.rs:1-335`）中的正式方法全部转发给 `*_for_test`，审批后插入的 `Queued` 子任务在运行时**没有任何执行器去消费**。
   - `Stewardship` 使用 5 张表（`stewardship_goals`、`schedule_intents`、`watch_triggers`、`follow_up_tasks`、`scheduled_automation_runs`）完成定时任务，激活时将 `schedule_intents` 中的 cron 字段完整拷贝一份到 `watch_triggers` 表中。
3. **3 套授权/委派范围模型重叠**：`DelegatedTaskScope`（`task.rs`）、`DelegationScope`（`autonomy.rs`）、`ScheduleAuthorizationSnapshot`（`stewardship.rs`）。

---

### 重叠域 7：协议映射与多端交互表面 —— **5 层结构体重复定义与手工拷贝（~4.5 万行）**

- `control_plane.proto`（4,487 行）定义了 **209 个 gRPC RPC 与 612 个 Message**。
- 同一数据结构在 5 个层级中重复定义并逐字段手工转换：
  1. `zen-agent-domain` 领域模型
  2. `zen-agent-app/src/*/snapshot.rs` 应用层 `*Snapshot`
  3. `bins/zen-agent-service/src/grpc/*.rs`（9 个文件，**10,546 行，161 个 `map_*` 函数**）手工映射为 `prost` Proto Message
  4. `crates/zen-agent-client/src/snapshots.rs`（**3,537 行，299 个公开结构体/枚举**）+ `mapping.rs`（**3,901 行，124 个函数**）手工将 Proto Message 映射回 Client `*Snapshot`
  5. `bins/zen-agent-cli/src/output/mod.rs`（**4,585 行 / 192 KB**）与 `zen-agent-presentation`（3,601 行）再次格式化输出
- 终端交互界面同样存在双轨重叠：`bins/zen-agent-cli/src/chat_repl.rs`（1,448 行，独立实现斜杠命令解析与会话状态）与 `crates/zen-agent-tui-app`（13,980 行）。

---

### 重叠域 8：双 HTTP API、双 SQLite 库与单机回环上的企业级多租户蔓延

1. **两套路由冲突且互斥的 HTTP REST API 与两个 SQLite 数据库**：
   - **Mobile Access（~8,424 行，横跨 6 个 Crate）**：打开独立的第二个 SQLite 数据库 `SqliteAccessStore`（`access_database_path`），使用 OIDC JWT 鉴权，挂载 `/api/v1/me`、`/api/v1/sessions`、`/api/v1/artifacts` 等路由。
   - **Team Web（~8,200 行，横跨 38 个源码文件）**：使用主数据库 `SqliteRuntimeStateStore`，基于飞书 OAuth 与设备码鉴权，挂载 `/api/v1/me`、`/api/v1/sessions` 等**同名但响应结构不兼容**的路由。
   - 在 `bins/zen-agent-service/src/mobile.rs:78, 125, 158` 中，一旦开启 Team 模式，Mobile HTTP 直接返回 `Ok(None)` 被完全禁用。
2. **Loopback 限制与企业多租户架构的自相矛盾**：
   - `bins/zen-agent-service/src/team_auth.rs:10-13` 强制校验 `ensure!(config.bind_address.ip().is_loopback())`，且进程持有本地文件排他锁 `service-owner.lock`。
   - 但在该单机回环进程上，不仅构建了复杂的组织/项目 RBAC、每日 Token 预扣账本、存储配额与合规审计导出，还在开启 `TeamEnforced` 时通过 `TeamGrpcLayer`（`team_auth.rs:379-403`）硬编码白名单**仅放行 19 个 gRPC RPC，直接封杀其余 190 个 gRPC RPC（返回 `permission_denied("team.migration_required")`）**。
   - 此外，`DockerRepositoryTransfers`（`adapters/src/repository_transfer/docker_worker.rs:171-684`）每次执行 Git 克隆/发布都要拉起一个 `--network none` 的临时 Docker 容器运行 Python 脚本，校验 22 项 `docker inspect` 不变量，并在宿主机架设自定义字节级 HTTP `CONNECT` 代理隧道（非 Linux 主机直接报错 `"repository.linux_worker_required"`）。

---

## 📊 四、优化优先级矩阵

| 优先级 | 优化项 | 影响力 | 实施难度 | 预计代码削减 / 收益 |
|---|---|---|---|---|
| **P0** | **解绑源码字符串测试并拍平 `zen-agent-app` 6 层转发**（删除 `boundaries/`、`composition/` 委托、`coordinator.rs`、`contracts.rs` 冗余 Trait、45 个 1 行空壳文件） | 🔴 极高 | 🟢 低 | 削减 ~1.5 万行胶水代码，消除 5 层空转调用与 16MiB 栈压力 |
| **P0** | **修复破坏性/残缺核心功能**（修复 `memory.recall_on_demand` 清空标题/无正文问题；移除或修复 `BoundedFrontier` 清空历史消息问题；放宽自锁的 `vector_gate`） | 🔴 极高 | 🟢 低 | 让已实现的语义记忆与按需召回真正可用 |
| **P0** | **清理死代码与纯测试桩生产污染**（移除 `zen-agent-channeld` 假守护进程或补齐接线、移除 `ConstrainedProcessDescriptor`、退役的 `brokered.output.apply` + `filesystem_broker`、Legacy `approval_migration`） | 🔴 高 | 🟢 低 | 削减 ~1.2 万行死代码与无效后台轮询 |
| **P1** | **合并 79 个细粒度 `*StorePort` 为按聚合根划分的 8~10 个 Repository，消除 `RuntimeBuilder` 24 泛型参数** | 🔴 高 | 🟡 中 | 削减 ~8,000 行样板代码，大幅加快编译速度 |
| **P1** | **收敛 Crate 边界**（将 `zen-agent-tui` 并入 `tui-app`，`channel-composition` 并入 `adapters`，`zen-agent-core` 并入 `domain`，将 28 行 `keyring` 抽出使 `zen-agent-client` 彻底脱离 `adapters`/`domain`） | 🔴 高 | 🟢 低 | Workspace 从 20 个包精简至 14 个，客户端编译时间缩短 50%+ |
| **P1** | **统一审批模型与上下文压缩流水线**（废除 4 代风险枚举中的前 3 代，合并 `ScopedApprovalHandoff` 与 `PolicyToolApprovalHandoff`；将 6 套上下文压缩收敛为单一 `ContextReductionPipeline` + 1 个熔断器） | 🔴 极高 | 🟡 中 | 削减 ~2.5 万行重叠状态机代码 |
| **P2** | **合并 5 套内存引用缓存为通用泛型 `BoundedHandleStore<T>`，合并 6 种 Prompt 记忆注入源为 2 种** | 🟡 中 | 🟢 低 | 削减 ~4,000 行重复缓存与每轮 Prompt 的 N+1 SQL 查询 |
| **P2** | **消除 Client/Server 5 层 DTO 重复定义**（让 `zen-agent-client` 直接复用共享 DTO 或通过宏生成 Proto 映射，合并 `chat_repl` 与 `tui-app`） | 🟡 中 | 🟡 中 | 削减 ~1.5 万行手工 `map_*` 与镜像 Snapshot 代码 |
| **P3** | **收敛 Task / BackgroundJob / MaintenanceJob / Stewardship 调度模型，明确单机 vs Team HTTP 定位** | 🔴 高 | 🔴 高 | 消除双分布式租约引擎与双 HTTP/双 SQLite 割裂架构 |

---

## 🚀 五、分阶段收敛与重构路线图

### 第一阶段（1–2 周）：止血、清障与功能修复（P0）
1. **解除测试枷锁**：重写或删除 `crates/zen-agent-app/tests/runtime_architecture_smoke.rs` 中基于 `fs::read_to_string` 和 `dependency_count()` 硬编码数字的源码文本断言，只保留真实行为回归测试。
2. **删除空壳与退役通道**：
   - 删除 CLI 中 31 个 `//! $d ...` 空壳文件和 `zen-agent-app` 中 14 个 1 行注释文件。
   - 删除已退役的 `brokered.output.apply` 路径、`filesystem_broker/`、Legacy `approval_requests` 迁移器及生产中的 `ConstrainedProcessDescriptor` 测试桩。
   - 清理 `crates/zen-agent-app/src/lib.rs` 中上百个 `#[doc(hidden)] pub ... _for_test` 导出。
3. **修复核心可用性**：
   - 在 `crates/zen-agent-app/src/memory/workflow/on_demand_recall.rs:124-126` 中保留记忆标题与受预算控制的摘要/正文（或提供配套读取动作）。
   - 关闭或修复会抹除对话正文的 `BoundedFrontier` 默认折叠路径，并移除 `sqlite/memory_store.rs` 中的词项重合假向量索引（统一使用 `SemanticMemoryIndex`）。

### 第二阶段（2–4 周）：拍平分层与收敛重叠模块（P1）
4. **拍平 `zen-agent-app` 内部调用链**：让 `ZenAgentApp` 直接持有各领域 Service，删除 `app/boundaries/*.rs`、`app/composition/*.rs` 转发方法、`app/runtime_architecture_*_delegates.rs` 及 `app/coordinator.rs`。
5. **精简 Workspace Crate 与客户端依赖**：合并 `zen-agent-tui`、`zen-agent-channel-composition`、`zen-agent-core`；切断 `zen-agent-client` 对 `zen-agent-adapters` 的依赖。
6. **收敛上下文与审批子系统**：
   - 保留 `Session` → `ContextReductionPipeline`（Tool 截断 → Microcompact → Autocompact）单一路径与单一熔断器。
   - 将进程审批与策略工具审批统一为单一的持久化 `ToolApprovalRequest` 模型，不再向 `input_json` 注入魔术字段。

### 第三阶段（1–2 月）：存储、任务引擎与多端协议整合（P2–P3）
7. **合并 Store Ports 与作业调度表**：将 `background_jobs`、`maintenance_jobs`、`scheduled_automation_runs` 合并为统一的单机异步任务表；将 79 个 `*StorePort` 聚合为按领域划分的少量存储接口。
8. **统一知识/历史/网页引用句柄缓存**：提取泛型 `BoundedHandleCache<K, V>` 替代 5 套重复的 `Mutex<BTreeMap>` 缓存。
9. **清理伪学习（Rule-based Theater）与明确产品边界**：将仅靠 3 条 `if/else` 字符串匹配的 `ProfileFact` / `SkillCandidate` 推导逻辑简化为明确的显式记忆工具或真实 LLM 后台提炼；统一 `mobile_access` 与 `team_*` 的 HTTP 会话接口。
