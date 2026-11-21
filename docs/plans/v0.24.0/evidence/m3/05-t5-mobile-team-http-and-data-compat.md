# M3-T5 Mobile/Team HTTP 与数据兼容验证证据

- 对应任务：`M3-T5`（`M3-T5.1`、`M3-T5.2`，RD09）
- 分支：`master`
- 目标目录：`target/v024-m1/win10-x64-rust1991/default`
- 平台：Windows 10 x64 (`rustc 1.99.1`)

---

## 1. M3-T5.1：单用户 Mobile 与 Team HTTP 支持矩阵、身份鉴权与路由隔离审计

### 1.1 运行模式互斥与启动边界矩阵

| 配置组合 | `team_auth::team_mode` 裁定 | 路由装配行为 | 回归测试证据 |
|---|---|---|---|
| 缺失 `auth.mode` | **启动拒绝**：`auth.mode must be explicitly configured` | Fail-closed，禁止隐式回退单用户 | `team_auth::m3_t51_startup_mode_matrix_rejects_unsupported_combinations` |
| 非 loopback `bind_address`（如 `0.0.0.0:50051`） | **启动拒绝**：`service requires protected loopback transport` | 禁止无保护裸监听 | `team_auth::m3_t51_startup_mode_matrix_rejects_unsupported_combinations` |
| `LocalDevSingleUser` + `feishu: Some(...)` | **启动拒绝**：`Feishu requires team_enforced` | 禁止单用户模式挂载企业飞书通道 | `team_auth::m3_t51_startup_mode_matrix_rejects_unsupported_combinations` |
| `LocalDevSingleUser` + `mobile_http: None` | `Ok(false)` | 仅运行本地 gRPC，不创建 `access.sqlite3`、不监听 HTTP | `mobile_http_smoke::disabled_http_preserves_existing_service` |
| `LocalDevSingleUser` + `mobile_http: Some(...)` | `Ok(false)` | 单进程共享同一 `ZenAgentApp` 运行时挂载 `zen_agent_http::router`（单用户 OIDC `OwnerKey`） | `mobile_http_smoke::http_and_grpc_share_one_runtime_and_mcp_client`、`real_http_discovery_and_grpc_observe_the_same_session` |
| `TeamEnforced`（即使配置了 `mobile_http`） | `Ok(true)` | `PreparedMobile::load` 与 `ServiceComposition::prepare_access_store` 显式返回 `Ok(None)` 关闭单用户 Mobile 路由；全量走 `TeamIngress` + Device Login / Bearer / `__Host-zen-login` Cookie，拒绝有效旧 OIDC token | `team_auth::retained_http_requires_team_identity_even_for_valid_legacy_oidc` |

### 1.2 同名 URL 契约差异与共享组件裁定（不强行合并语义冲突 Handler）

| URL 路径 | 单用户 Mobile HTTP (`crates/zen-agent-http`) | 团队 Team HTTP (`bins/zen-agent-service/src/team_*.rs`) | 裁定 |
|---|---|---|---|
| `/api/v1/me` | `discovery::me`：返回单用户 OIDC `OwnerKey`（`issuer`/`subject`/`instance_id`）及实例能力 | `team_auth::me`：返回 `team_users` 成员身份（`user_id`、`display_name`、`org_role`）与团队上下文 | **保留独立 handler**（身份语义与返回体不同） |
| `/api/v1/sessions` 及子路由 | `sessions::{create,list,get,message,history,turn,events,cancel}` + `outputs`/`document_exports`：经 `MobileAccessService` 操作单用户 owner 会话、turn 与导出 | `team_sessions::{list_sessions,session_detail,submit_prompt,decide_approval,save_session_artifact}` + `/api/v1/workspaces/:id/sessions`：强制校验 `owner_id == actor.user_id()`、项目成员、治理隔离（`governance_stop_required`）与 M2-T6 持久化审批恢复 | **保留独立 router**（授权模型、路径子资源与副作用契约不同） |
| `/health/live`, `/health/ready` | 返回 `{"live":true}` / `{"ready":bool}` | 返回 `{"live":true}` / `{"ready":true,"data_ready":bool}` | 保持模式独立就绪语义 |
| Origin / Host / Authority 校验 | `zen_agent_http::validate_request_headers` | `team_auth::http_authorize` 已直接复用 `zen_agent_http::validate_request_headers` | **已共享无损基础校验组件** |

### 1.3 全量拒绝路径覆盖与 M3-T5.1 验证结果

- 拒绝路径全覆盖核验：
  - 无 token / 空串 / 非法 Bearer / 已过期 token / 已吊销 token（`team.auth.token_revoked`） / 被禁用 `team_users` → 全部 fail-closed（`team_auth::device_login_is_bound_single_use_and_revocable`、`http_login_routes_are_bound_and_default_deny`）；
  - 有效旧单用户 OIDC token 访问 Team 路由 `/api/v1/team/...`、`/api/v1/artifacts/...` → 一律返回 `401`（`team_auth::retained_http_requires_team_identity_even_for_valid_legacy_oidc`）；
  - 跨用户访问他人会话/审批/工作区文件与工件 → 一律返回 `404` / 拒绝无副作用（`team_sessions::team_sessions_overview_and_pending_approvals_enforce_ownership_and_maintainer_scope`、`team_sessions_prompt_approval_decision_and_artifact_save_end_to_end`、`workspace_files::workspace_http_is_authenticated_owned_and_versioned`）；
  - 未迁移 gRPC RPC 与未知 HTTP 路由 → 保持 `team.migration_required`（`team_auth::grpc_server_authenticates_all_descriptor_entries`、`http_login_routes_are_bound_and_default_deny`）。
- 测试夹具修复：`bins/zen-agent-service/tests/mobile_common/mod.rs` 的 `Fixture::stop` 原先在全平台调用 Unix `kill -TERM`，导致 Windows 无法清理子进程报 `program not found`；补齐 `#[cfg(not(unix))]` 跨平台停止逻辑后 `mobile_http_smoke` 在 Windows 全绿。
- 验证命令结果（沙箱 `--no-run` 编译通过；因 loopback `127.0.0.1` HTTP/gRPC/MCP 连接被 Windows 沙箱阻止，单条运行命令按规则在沙箱外执行）：
  - `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test team_auth --test team_sessions --test team_governance --test workspace_files --test mobile_http_smoke -- --nocapture --test-threads=1`：
    - `mobile_http_smoke`: **`4 passed; 0 failed`**
    - `team_auth`: **`6 passed; 0 failed`**（含新增 `m3_t51_startup_mode_matrix_rejects_unsupported_combinations`）
    - `team_governance`: **`2 passed; 0 failed`**
    - `team_sessions`: **`3 passed; 0 failed`**
    - `workspace_files`: **`2 passed; 0 failed`**

---

## 2. M3-T5.2：`SqliteAccessStore` 与 `SqliteRuntimeStateStore` 数据兼容、重启恢复及 Team Web 回归（待执行）

（将在 `M3-T5.2` 完成后补齐。）
