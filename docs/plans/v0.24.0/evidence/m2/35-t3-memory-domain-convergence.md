# M2-T3 批 A-1：memory 域纯透传消除与职责拆分证据

- 基线提交：`52796914`
- 范围：非渠道域 `memory`（`crates/zen-agent-app/src/app/composition/extensions_memory_task_tool.rs`、`replay_compaction_helpers.rs`、`app/boundaries/stewardship.rs`、`memory/service.rs`、`app/services/memory.rs` 及其拆分后的子模块）
- 契约：公共 `MemoryAppService` / `ZenAgentApp::memory` 签名、owner/scope 校验、隐私脱敏、事务与并发归档锁语义全部保持；不删 `boundaries/`、`contracts.rs` 或 `composition/` 目录。

## 1. 调用链与独立职责矩阵

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（授权/事务/投影/取消/锁） | 处置 |
|---|---|---|---|---|
| `MemoryAppService` (`memory/service.rs`) | `ZenAgentApp::memory()`、gRPC、集成测试 | 直接持有 `&MemoryService` | 公开边界 Facade（零泛型，由 `runtime_architecture_smoke` 保护） | 保留公共签名；4 处内部 `*_for_test` 改为直连真实 `MemoryService` 方法 |
| `RuntimeArchitecture::{remember_*, list_memory_evidence_*, ingest_memory_evidence_for_test, attempt_session_memory_write_for_test}` (8 方法) | **0** | `self.services.memory.*` | 无（`#[allow(dead_code)]` 掩盖的僵尸纯透传） | 删除 |
| `RuntimeArchitecture::ingest_memory_evidence_from_source` | `replay_compaction_helpers.rs:304,357` | `self.services.memory.ingest_memory_evidence_from_source` | 无（同结构体内部多一跳纯转发） | 改接为 `self.services.memory.ingest_memory_evidence_from_source(...)` 后删除 |
| `RuntimeArchitecture::link_memory_evidence_chunk_to_goal_memory` | `app/boundaries/stewardship.rs:273` | `self.services.memory.link_memory_evidence_chunk_to_goal_memory` | 无（边界实现内多一跳纯转发） | 改接为 `self.memory_service().link_memory_evidence_chunk_to_goal_memory(...)` 后删除 |
| `MemoryService::{commit_memory_importance_for_test, propose_memory_importance_tag_for_test, reject_memory_importance_for_test, propose_memory_deposition_for_test}` (4 方法) | 仅 `memory/service.rs` | 同类真实方法 | 无（重复内部转发） | 改接 `memory/service.rs` 后删除 |
| `MemoryService` 根文件 (`app/services/memory.rs`) | `MemoryAppService`、`StewardshipRuntimeBoundary`、`LearningMemoryEvidenceRecorder`、`MemoryDiagnosticsReader` | `MemoryStorePort`、`MemoryEvidenceStorePort`、`BackgroundJobStorePort`、`RuntimeEventJournal` | 写入准入/脱敏、owner 路由、证据摄取与衍生任务排队、目标链接校验 | 保留根文件（2123 → 523 行）与架构契约条目 |
| `app/services/memory/importance.rs` | `MemoryAppService` | `MemoryStorePort`、`MemoryDepositionStorePort`、`LearningIntentStorePort` | workspace 归属校验、防重复评审、待审学习意图避让、commit/reject/override 持久化 | 新拆分独立职责子模块（无环） |
| `app/services/memory/deposition.rs` | `MemoryAppService`、调度/归档入口 | `MemoryDepositionStorePort`、`LearningIntentStorePort`、`RuntimeEventJournal` | 沉积策略门控、自动接收原子入库、归档器 workspace 并发防重入锁 | 新拆分独立职责子模块（无环） |
| `app/services/memory/recall.rs` | `MemoryAppService`、`MemoryRecallToolRuntime` | `PromptContextService`、`MemorySessionReader` | 会话授权前后双校验、owner/workspace 约束、失败降级投影与混合召回门控 | 新拆分独立职责子模块（无环） |
| `app/services/memory/diagnostics.rs` | `MemoryDiagnosticsReader` (`MemoryService`) | `MemoryStorePort`、`MemoryDepositionStorePort`、`MemoryEvidenceStorePort`、`RuntimeEventJournal` | 7/30 天质量汇总、运维/证据/提示诊断投影、模型召回输出仅元数据投影 | 新拆分独立职责子模块（无环） |

## 2. TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前新增 4 项单测于 `app/services/memory_finalization_tests.rs`）：
   - 命令：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::memory::finalization_tests -- --test-threads=1`
   - 结果：`exit 1`（5 passed, 1 failed）：3 项行为保护通过，`memory_domain_has_no_runtime_architecture_pass_through_forwarders` 按预期 RED 失败于 `RuntimeArchitecture must not retain memory pass-through: async fn remember_user_memory(`。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::memory -- --test-threads=1` → **`8 passed; 0 failed`**（含调用一次与错误传播、workspace 越权拒绝零落盘、策略禁用零落盘、无 `RuntimeArchitecture` 记忆转发残余、4 个子模块向量/embedding 隔离守卫）。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test runtime_architecture_smoke --test stewardship_memory_link_smoke -- --test-threads=1` → **`runtime_architecture_smoke`: 236 passed; 0 failed; 1 ignored**；**`stewardship_memory_link_smoke`: 9 passed; 0 failed**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test v0201_memory_reliability_smoke -- --test-threads=1` → **`8 passed; 0 failed`**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test diagnostics_runtime_smoke memory_quality -- --test-threads=1` → **`3 passed; 0 failed`**。
   - 非测试 `zen-agent-app` 编译警告：保持 26（0 新增）。
   - 备注：`v0201_memory_recall_evidence_smoke` 运行结果 `5 passed; 3 failed`，失败的 3 项为既有 Windows `sqlite://` 双斜杠绝对路径 SQLite code 526 问题，与本批改动无关。
