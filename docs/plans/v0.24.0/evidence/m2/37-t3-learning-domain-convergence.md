# M2-T3 批 B：learning 域纯透传消除与职责拆分证据

- 前置提交：`6deed244`（批 A-2 `retrieval`/`knowledge` + `maintenance` 域）
- 范围：`learning` 域（退役 `app/runtime_architecture_learning_delegates.rs`、更新 `app/composition.rs`、`app/boundaries/{stewardship,model,task}.rs`、`app/services/learning.rs` 及拆分后的 `intents.rs` / `diagnostics.rs`）
- 契约：公共 `LearningAppService` / `ZenAgentApp::learning` 签名、学习意图审批/路由门禁、档案事实与技能注册表缓存失效、终端任务投影与技能有效性归因语义全部保持。

## 1. 调用链与独立职责矩阵

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（审批/事务/缓存失效/归因/投影） | 处置 |
|---|---|---|---|---|
| `LearningAppService` (`learning/service.rs`) | `ZenAgentApp::learning()`、gRPC、集成测试 | 直接持有 `&LearningService` | 公开边界 Facade（零泛型，由 `runtime_architecture_smoke` 保护） | 保留全部公共签名 |
| `RuntimeArchitecture` 学习/目标链接透传（`runtime_architecture_learning_delegates.rs` 33 方法，354 行） | 28 方法为 **0 调用者**；4 个 `link_*_to_goal_memory` 仅被 `boundaries/stewardship.rs` 调用；`project_terminal_experience_for_task` 仅被 `boundaries/{model,task}.rs` 调用 | `self.services.learning.*` / `self.services.stewardship.*` | 无（`#[allow(dead_code)]` 掩盖下的纯透传） | 改接 `boundaries/{stewardship,model,task}.rs` 直连 `stewardship_service()` / `learning_service()` 后，**整体删除 `runtime_architecture_learning_delegates.rs`** 并从 `app/composition.rs` 移除 `include!` |
| `LearningService::observe_terminal_task` (`app/services/learning.rs`) | **0** | `self.project_terminal_experience_for_task(task)` | 无（重复内部包装） | 删除 |
| `app/services/learning.rs` 根文件 | `LearningAppService`、`PromptSubmitExecutor`、`TaskTerminalObserver`、`LearningDiagnosticsReader`、`ReadinessLearningReader` | 各学习/技能/经验端口、`SkillCatalogProjectionCache`、`SkillEffectivenessLearningService` | 核心结构、终端任务经验/技能归因投影、技能候选与注册表生命周期及缓存失效、trait 入口 | 保留根文件（1665 → 1451 行，含 280 行新增单测）及全部架构测试守卫 |
| `app/services/learning/intents.rs` | `LearningService` (`route_learning_intent`)、`LearningAppService` | `ProfileFactStorePort`、`SkillCandidateStorePort`、`ExperienceRecordStorePort`、`LearningTaskReader` | 档案事实与技能候选路由编排、档案事实单条查询/解释/禁用/重置与脱敏构建 | 新拆分独立职责子模块（无环） |
| `app/services/learning/diagnostics.rs` | `LearningDiagnosticsReader`、`ReadinessLearningReader`、`LearningAppService` | `LearningIntentStorePort`、`ExperienceRecordStorePort`、`SkillCandidateStorePort`、`SkillRegistryStorePort`、`ExtensionCatalogPort` | 学习意图/会话/活跃技能诊断投影与技能生命周期就绪度检查 | 新拆分独立职责子模块（无环） |

## 2. TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前新增 3 项单测于 `app/services/learning.rs::tests`）：
   - 命令：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::learning::tests -- --test-threads=1`
   - 结果：`exit 1`（2 passed, 1 failed）：2 项核心行为测试通过（`reset_profile_facts` 调用一次与错误传播、非法 decision / 未审批路由拒绝零落盘），`learning_domain_has_no_runtime_architecture_delegate_pass_throughs` 按预期 RED 失败于 `retired learning delegates pass-through file must be removed`。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::learning::tests -- --test-threads=1` → **`3 passed; 0 failed`**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test runtime_architecture_smoke --test stewardship_memory_link_smoke --test skill_effectiveness_feedback_smoke -- --test-threads=1` → **`runtime_architecture_smoke`: 236 passed; 0 failed; 1 ignored**；**`skill_effectiveness_feedback_smoke`: 15 passed; 0 failed**；**`stewardship_memory_link_smoke`: 9 passed; 0 failed**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test skill_catalog_projection_smoke skill_catalog_mutation_paths_call_scoped_invalidation -- --test-threads=1` → **`1 passed; 0 failed`**。
   - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，全工作区 20 包通过，`zen-agent-app (lib)` 维持 26 个既有警告（0 新增）。
