# M2-T3 批 A-2：retrieval（含 knowledge）与 maintenance 域收敛证据

- 前置提交：`75c56a5c`（批 A-1 `memory` 域）
- 范围：非渠道域 `retrieval` / `knowledge` 与 `maintenance`（`app/composition/accessors_and_sessions.rs`、`app/runtime.rs`、`app/services/knowledge.rs` 及其拆分后的 `tool.rs` / `operator.rs`、`maintenance/service.rs`）
- 契约：公共 `ZenAgentApp::*_knowledge_*_for_operator` 签名、工具检索作用域与超时/网络能力校验、运维健康度语义、维护任务租约/心跳/fencing/取消不发 terminal ACK 全部保持。

## 1. 调用链与独立职责矩阵

### 1.1 retrieval / knowledge 域

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（授权/事务/投影/超时/取消） | 处置 |
|---|---|---|---|---|
| `ZenAgentApp::{list,inspect,check,search,readiness}_knowledge_*_for_operator` (`app/runtime.rs`) | gRPC / CLI / 集成测试 | 改接为 `self.architecture().knowledge_service().*_for_operator(...)` | 公共 App 入口签名 | 保留签名，直连 `knowledge_service()` |
| `RuntimeArchitecture::{list_knowledge_backends_for_operator, inspect_knowledge_backend_for_operator, check_knowledge_backend_for_operator, search_knowledge_for_operator, knowledge_readiness_for_operator}` (5 方法) | 仅 `app/runtime.rs` | `self.services.knowledge.*` | 无（纯透传） | 删除，由 `knowledge_service()` 访问器替代 |
| `RetrievalRuntime` (`retrieval/runtime.rs`) | `ToolService` (`RetrievalToolRuntime`)、检索测试支持 | `KnowledgeService`、`PromptGuardPort`、`WebSnapshotStore`、`KnowledgeReferenceStore` | 输入校验（`input.validate()?`）、取消令牌与守卫投影（`fetch_guarded`）、web 信用额度/并发槽与引用句柄回滚 | 均具独立职责，保留 |
| `app/services/knowledge.rs` 根文件 | `RetrievalRuntime`、`PromptContextService`、`ZenAgentApp` | `KnowledgeBackendRegistryPort`、`KnowledgeCoordinator`、`PromptGuardPort`、`SessionRuntimeReader` | 核心类型、`KnowledgeService::new`、会话域 `search`/`search_in_scope`、自动提示检索 `search_prompt_automatic` 与 `resolve_scope` | 保留根文件（1674 → 1018 行，含单测） |
| `app/services/knowledge/tool.rs` | `RetrievalRuntime` | `KnowledgeBackendRegistryPort`、`KnowledgeCoordinator` | 工具作用域校验（`tool_scope`）、网络沙箱能力与 5s 预算上限、引用归属与变更校验（`search_for_tool`、`fetch_for_tool`、`tool_available`） | 新拆分独立职责子模块（无环） |
| `app/services/knowledge/operator.rs` | `ZenAgentApp` | `KnowledgeBackendRegistryPort`、`RuntimeKnowledgeOperatorDeps` | 运维作用域构造、后端列表/详情/探活持久化、24h 过期检查与 readiness 汇总 | 新拆分独立职责子模块（无环） |

### 1.2 maintenance 域

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（校验/禁用短路/租约/取消/fencing） | 处置 |
|---|---|---|---|---|
| `ZenAgentApp::run_maintenance_worker` (`app/runtime.rs:271`) | `ZenAgentApp::run_scheduler_worker_once`、`SchedulerSupervisor` | `RuntimeOptions::maintenance` (`MaintenanceService::run_once`) | `runtime.validate()?`、禁用短路、后端未接线时 fail-closed 返回 `maintenance.backend_unavailable` | 已直连无纯透传，保留 |
| `MaintenanceService::run_once` (`maintenance/service.rs`) | `ZenAgentApp::run_maintenance_worker` | `MaintenanceJobStorePort`、`MemoryFtsMaintenancePort`、`run_with_lease_heartbeat` | 禁用/stop 短路零副作用、过期租约恢复、并发受限认领、心跳续租、超时转 `RetryableDependency`、fencing 冲突记 `stale_fence_count`、`JoinSet` 取消不发 terminal ACK | 保留并补齐 3 项行为单测 |
| `maintenance/evidence_derivation.rs` | `MemoryService`、`TaskService`、`background_jobs.rs` | 纯函数/载荷解析 | 证据衍生摘要与 `RESCORE_UNSUPPORTED` 常量 | 无透传，保留 |

## 2. TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前新增 `knowledge` 2 项与 `maintenance` 3 项单测）：
   - 命令：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::knowledge::tests -- --test-threads=1`
   - 结果：`exit 1`（5 passed, 1 failed）：`knowledge_domain_has_no_runtime_architecture_operator_pass_throughs` 按预期 RED 失败于 `RuntimeArchitecture must not retain knowledge operator pass-through: async fn list_knowledge_backends_for_operator(`。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::knowledge::tests -- --test-threads=1` → 原记录为 **`6 passed; 0 failed`**；审评时无法复现，格式敏感断言导致 **`5 passed; 1 failed`**，修复与重新验证见第 3 节。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib maintenance::service::tests -- --test-threads=1` → **`3 passed; 0 failed`**（禁用零存储/FTS 调用、FTS 故障单次执行并映射 `RetryableDependency`、不支持 job_type 拒绝且 0 次调用 FTS）。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test v0221_knowledge_tools --test runtime_architecture_smoke -- --test-threads=1` → **`v0221_knowledge_tools`: 19 passed; 0 failed**；**`runtime_architecture_smoke`: 236 passed; 0 failed; 1 ignored**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test v0221_retrieval_runtime -- --test-threads=1` → **`5 passed; 1 failed`**（1 项 `web_requires_original_approval_and_dispatches_real_http_exactly_once` 为沙箱禁 loopback 网络所致 `web.provider_unavailable`，5 项 filesystem 知识检索与审批/凭证/绑定校验全通过）。
   - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，全工作区 20 包通过，`zen-agent-app (lib)` 维持 26 个既有警告（0 新增）。

## 3. 审评修复：knowledge 架构断言忽略排版差异

- 问题复现：上述 knowledge 单测命令返回 `exit 1`（`5 passed; 1 failed`）。`knowledge_domain_has_no_runtime_architecture_operator_pass_throughs` 查找连续字符串 `self.architecture().knowledge_service()`，而 `runtime.rs` 的正确调用链已被分行，造成误判。
- 修复：仅调整架构单测，移除空白后，分别定位五个公共 operator 入口的方法体，逐一断言其直连 `knowledge_service()` 上的对应方法；保留禁止旧透传与 SQLite 具体存储依赖的检查。生产代码与公共签名不变。
- 单测回归：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib -- --test-threads=1 app::services::knowledge::tests maintenance::service::tests` → **`9 passed; 0 failed`**（knowledge 6 项、maintenance 3 项），`exit 0`。
- 集成与架构回归：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test runtime_architecture_smoke --test v0221_knowledge_tools -- --test-threads=1` → **`runtime_architecture_smoke`: 236 passed; 0 failed; 1 ignored**，**`v0221_knowledge_tools`: 19 passed; 0 failed**，`exit 0`。
- 格式与差异检查：`rustfmt --edition 2021 --config skip_children=true --check crates/zen-agent-app/src/app/services/knowledge.rs` 与本次修改文件的 `git diff --check` 均返回 `exit 0`。编译仍输出既有 dead-code 与增量缓存 hard-link 警告。
