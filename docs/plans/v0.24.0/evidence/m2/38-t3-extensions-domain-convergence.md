# M2-T3 批 C：extensions 域纯透传消除与职责拆分证据

- 前置提交：`5bd6445f`（批 B `learning` 域）
- 范围：`extensions` 域（`app/composition/accessors_and_sessions.rs`、`app/composition/extensions_memory_task_tool.rs`、`app/composition.rs`、`app/boundaries/extensions.rs`、`app/runtime.rs`、`app/services/extensions.rs` 及拆分后的 `mcp_registry.rs` / `mcp_operator.rs` / `session_skills.rs`、`tests/runtime_architecture_smoke.rs`）
- 契约：公共 `ExtensionsAppService` / `ZenAgentApp::extensions` 签名、技能目录投影缓存失效、每日技能准备/确认/预览/挂载会话事件追加、MCP OAuth 预刷新与只读/信任门禁全部保持。

## 1. 调用链与独立职责矩阵

| 层 / 符号 | 入调用者 | 出调用者 | 独立职责（跨服务事件追加/OAuth预刷新/缓存失效/审批信任门禁） | 处置 |
|---|---|---|---|---|
| `ExtensionsAppService` (`extensions/service.rs`) | `ZenAgentApp::extensions()`、gRPC、CLI、集成测试 | `ExtensionBoundary` (`app/boundaries/extensions.rs`) | 公开边界 Facade（零泛型，维持全部公共签名） | 保留全部公共签名 |
| `RuntimeArchitecture` extensions 纯透传（`extensions_memory_task_tool.rs` 46 方法，约 447 行） | `app/boundaries/extensions.rs`、`app/runtime.rs`（2 个 `*_for_test`）及少量 0 调用者方法 | `self.services.extensions.*` | 无（纯参数转发，无跨服务事件追加或 OAuth 刷新） | 新增 `RuntimeArchitecture::extensions_service()`；将 `boundaries/extensions.rs` 45 个方法与 `runtime.rs` 2 个测试查询直连 `extensions_service()`，删除全部 46 个纯透传方法及 `composition.rs` 中 25 个未使用导入 |
| `RuntimeArchitecture` extensions 跨服务协调方法（8 方法 + 2 辅助） | `boundaries/extensions.rs`、`boundaries/diagnostics.rs`、`app/runtime.rs` | `self.services.extensions.*` + `self.services.session.append` / `self.services.mcp_authorization` | 6 个方法承担技能使用/预览/挂载后的会话事件追加（`prepare_skill_use`、`confirm_skill_use`、`preview_skill_for_session`、`resolve_skill_attachment_proposal`、`attach_session_skill_direct`、`detach_session_skill`）；2 个方法承担 MCP OAuth 预刷新（`check_mcp_server_for_operator`、`read_mcp_resource_for_test`） | 保留在 `RuntimeArchitecture` |
| `app/services/extensions.rs` 根文件 | `ExtensionBoundary`、`RuntimeArchitecture`、`ExtensionDiagnosticsReader` | `ExtensionCatalogPort`、`SkillCatalogProjectionCache`、`SkillEffectivenessLearningService`、`ManagedRuntime*` 等 | 核心结构与依赖定义、技能包发现/创建/检查/状态切换与缓存失效、技能推荐评估、插件/托管运行时管理与诊断 | 保留根文件（4679 → 2498 行，含新增单测），并确保 `skill_catalog_projection_smoke` / `skill_effectiveness_feedback_smoke` 守卫覆盖完整 |
| `app/services/extensions/mcp_registry.rs` | `ExtensionBoundary` | `McpRegistryCandidateStorePort`、签名验证与不可变草稿构建 | MCP 注册表候选发现、审批草稿、应用与吊销流程（272 行） | 新拆分独立职责子模块（无环） |
| `app/services/extensions/mcp_operator.rs` | `ExtensionBoundary`、`RuntimeArchitecture`、`ExtensionDiagnosticsReader` | `McpClientPort`、`McpOperatorStorePort`、`ExternalSourceTrustPolicyStorePort` | MCP 运维配置目录、信任策略、只读检查、工具/资源目录刷新与脱敏审计（1097 行） | 新拆分独立职责子模块（无环） |
| `app/services/extensions/session_skills.rs` | `ExtensionBoundary`、`RuntimeArchitecture` | `SessionSkillAttachmentStorePort`、`SkillCatalogProjectionCache` | 会话技能预览、提案生成/裁决、显式挂载/卸载与回合继承解析（824 行） | 新拆分独立职责子模块（无环） |
| `tests/runtime_architecture_smoke.rs` | 架构回归守卫 | `app_source()` 及 `skill_recommendation` / `daily_plan` 路径测试 | 将 `app_source()` 扩展为对 `app/services/<name>.rs` 自动聚合非测试子模块 `app/services/<name>/*.rs`（与 `app/composition.rs` 一致），并同步 2 处断言为直连 `self.extensions_service().*` 且零 `RuntimeArchitecture` 透传 | 增强子模块级负向与归属架构守卫 |

## 2. TDD RED → GREEN 与核心验证结果

1. **RED 阶段**（改动生产代码前新增 2 项单测于 `app/services/extensions.rs::tests`）：
   - 命令：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::extensions::tests -- --test-threads=1`
   - 结果：`exit 1`（1 passed, 1 failed）：行为测试通过（`recommend_skills` 空查询拒绝零副作用与缺失 MCP 服务器检查失败闭环），架构契约测试 `extensions_domain_eliminates_runtime_architecture_pass_throughs_and_splits_submodules` 按预期 RED 失败于存在 `RuntimeArchitecture` 纯透传方法且子模块未拆分。
2. **GREEN 阶段 & 受影响核心回归**：
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --lib app::services::extensions::tests -- --test-threads=1` → **`2 passed; 0 failed`**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test runtime_architecture_smoke --test skill_recommendation_smoke --test session_skill_attachment_smoke -- --test-threads=1` →
     - **`runtime_architecture_smoke`**：**`236 passed; 0 failed; 1 ignored`**
     - **`session_skill_attachment_smoke`**：**`7 passed; 0 failed`**
     - **`skill_recommendation_smoke`**：**`21 passed; 0 failed`**
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test skill_catalog_projection_smoke skill_catalog_mutation_paths_call_scoped_invalidation -- --test-threads=1` → **`1 passed; 0 failed`**。
   - `cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default -p zen-agent-app --test mcp_operator_workflow_smoke -- --test-threads=1` → **`19 passed; 17 failed`**（失败的 17 项全部为 Windows 既有测试夹具问题：测试先通过 `SqliteRuntimeStateStore::connect` 持有 SQLite 文件句柄，再由 `RuntimeBuilder::sqlite_defaults().with_database_url(...)` 触发 `connect_v0200_fenced` → `ensure_no_live_sidecars`，在调用任何 `ExtensionService` 方法前即触发 Windows `os error 32` 共享冲突；非本批改动引入）。
   - `cargo check --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default --workspace --lib --bins` → **`exit 0`**，全工作区 20 包通过，`zen-agent-app (lib)` 维持 26 个既有警告（0 新增）。
