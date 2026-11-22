# M3-T5 Mobile/Team HTTP 与数据兼容验证证据

- 对应任务：`M3-T5`（`M3-T5.1`、`M3-T5.2`，RD09）
- 分支：`master`
- 2026-11-22 审评修复验证环境为 Windows 11 x64、Rust 1.91.1、Node.js 22.15.1。Rust 使用临时 Cargo target 目录离线构建。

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
| `TeamEnforced`（即使配置了 `mobile_http`） | `Ok(true)` | `PreparedMobile::load` 与 `ServiceComposition::prepare_access_store` 显式返回 `Ok(None)` 关闭单用户 Mobile 路由；Team HTTP 通过 `TeamIngress` 接入，业务 API 只接受 Team Bearer。`__Host-zen-login` Cookie 用于登录浏览器绑定 | `team_auth::grpc_server_authenticates_all_descriptor_entries`（真实监听装配）、`retained_http_requires_team_identity_even_for_valid_legacy_oidc`（保留资源鉴权） |

### 1.2 同名 URL 契约差异与共享组件裁定（不强行合并语义冲突 Handler）

| URL 路径 | 单用户 Mobile HTTP (`crates/zen-agent-http`) | 团队 Team HTTP (`bins/zen-agent-service/src/team_*.rs`) | 裁定 |
|---|---|---|---|
| `/api/v1/me` | `discovery::me`：返回单用户 OIDC `OwnerKey`（`issuer`/`subject`/`instance_id`）及实例能力 | `team_auth::me`：返回 `team_users` 成员身份（`user_id`、`display_name`、`org_role`）。项目和治理策略分别由 `/api/v1/team/projects` 和 `/api/v1/team/policy` 提供 | **保留独立 handler**（身份语义与返回体不同） |
| `/api/v1/sessions` 及子路由 | `sessions::{create,list,get,message,history,turn,events,cancel}` + `outputs`/`document_exports`：经 `MobileAccessService` 操作单用户 owner 会话、turn 与导出 | `team_sessions::{list_sessions,session_detail,submit_prompt,decide_approval,save_session_artifact}` + `/api/v1/workspaces/:id/sessions`：强制校验 `owner_id == actor.user_id()`、项目成员、治理隔离（`governance_stop_required`）与 M2-T6 持久化审批恢复 | **保留独立 router**（授权模型、路径子资源与副作用契约不同） |
| `/health/live`, `/health/ready` | 返回 `{"live":true}` / `{"ready":bool}` | 返回 `{"live":true}` / `{"ready":true,"data_ready":bool}` | 保持模式独立就绪语义 |
| Origin、Host 与 URI Authority 校验 | `zen_agent_http::validate_request_headers` | `team_auth::http_authorize` 已直接复用 `zen_agent_http::validate_request_headers` | **已共享无损基础校验组件** |

### 1.3 鉴权与路由回归

- Team 普通 HTTP 请求使用缺失、非法、过期或已撤销凭据，或者身份已被禁用时返回 `401 invalid_token`。已建立的流式响应会重新校验凭据，续验失败使用 `team.auth.token_revoked`。
- 共享头部校验拒绝 Host、URI Authority 或 Origin 与配置不符的请求。普通请求允许使用仅含路径的 URI。有 Authority 时按当前公开地址校验，包括其端口。
- `team_auth::grpc_server_authenticates_all_descriptor_entries` 通过真实服务监听验证同时配置 Team 和 Mobile。Team 身份路由接受 Team Bearer，已验证有效的旧 OIDC token 被拒绝。Mobile 端口未被占用，Mobile 专属路由在 Team 上走 `team.migration_required`，独立 Mobile 数据库未被创建。未迁移的 gRPC 业务同样由 Team 门禁拒绝。
- `discovery` 和 `remote_turn_cancellation` 通过带 fenced 审批权威的共享运行时夹具覆盖 Mobile HTTP 鉴权以及跨用户历史、事件和取消拒绝。修复前两组用例在初始化时缺少 `approval_authority_metadata_v1` 表。

---

## 2. M3-T5.2：`SqliteAccessStore` 与 `SqliteRuntimeStateStore` 数据兼容、重启恢复及 Team Web 前端回归

### 2.1 双库边界与分库保留 vs 合并裁定（RD09）

| 存储 | 职责边界 | Schema / 版本机制 | 归属与隔离保障 |
|---|---|---|---|
| `SqliteAccessStore` (`access.sqlite3`) | 远程幂等 receipt、admission CAS、artifacts、outputs、document exports、readonly MCP 绑定/授权 | 独立增量迁移 `0001_access.sql` → `0002_outputs.sql` → `0003_document_exports.sql` → `0004_team_ownership.sql`（`PRAGMA user_version = 4`），WAL 模式 + 有界 busy timeout | 单用户模式按 `OwnerKey` 过滤；Team 模式经 `0004_team_ownership.sql` 为 `artifacts`/`outputs`/`document_exports` 增补 `user_id` 列及索引，遗留 `NULL` 行默认不可访问 |
| `SqliteRuntimeStateStore` (`runtime-v0200.sqlite3`) | 会话、任务、事件日志、审批权威与 M2-T6 continuation、`team_users`/`team_api_tokens`/`team_login_requests`/`team_projects`/审计 | Fenced v0.20.0 权威表集与 schema digest 锁定（`connect_v0200_fenced`） | `tasks_execution_immutable` / `background_execution_immutable` 触发器 + `owner_id`/`project_id` 强约束 |

- **RD09 三项明确裁定**：
  1. **共享 Router**：仅共享无损 HTTP 头部/Origin/Authority 基础校验（`zen_agent_http::validate_request_headers` 已由两套入口复用）；`/api/v1/me` 与 `/api/v1/sessions*` 语义冲突，不强行合并 handler。
  2. **数据分库保留**：保留 `SqliteAccessStore` 与 `SqliteRuntimeStateStore` 独立分库。生产 `TeamIngress::from_config` 挂载已有的 Access SQLite 时执行已确认归属回填，并与 Runtime SQLite 组合。既隔离了高频远程输出/PDF 导出/幂等回执对核心 fenced `runtime-v0200.sqlite3` schema digest 与锁竞争的冲击，又通过 `0004_team_ownership.sql` 复用同一存储实现并保持重启 epoch fencing（`restart_fences_old_epoch_and_does_not_replay_work`）与输出启动恢复（`startup_recovery_preserves_ready_and_completed_facts_without_generation`）。
  3. **模式互斥**：`LocalDevSingleUser` 与 `TeamEnforced` 在启动期（`team_auth::team_mode`）与装配期（`PreparedMobile::load`、`ServiceComposition::prepare_access_store`）严格互斥，拒绝非法组合与跨模式凭据混用。

### 2.2 发现与修复

- 运行 `mobile_access_sqlite` 发现既有测试 `failed_write_rolls_back_and_busy_is_bounded` 仍断言旧版 `PRAGMA user_version == 3`，而 `0004_team_ownership.sql` 已将 schema 升级至 `user_version == 4`；同步修正该测试断言为 `4` 后全部 11 项通过。

### 2.3 重启验证

- `team_sessions::team_sessions_prompt_approval_decision_and_artifact_save_end_to_end` 在真实 HTTP handler 产生待决审批后撤销 Team token，释放旧应用和数据库连接，重开 fenced Runtime SQLite 及 Access SQLite，并重新装配 Workbench Router。撤销凭据继续返回 `401 invalid_token`，保留输出只对原属主可见，维护者可从待决列表找到审批并续办。
- `mobile_access_sqlite` 验证幂等键、回滚、繁忙上限和 epoch fencing。`mobile_output_restart` 验证输出启动恢复。`mobile_restart_smoke` 以独立子进程验证强制退出后不重新派发已接受的任务，并验证显式确认停止前保持阻断。

## 3. 跨端验证记录

Windows 上定向 Rust 测试共 79 项通过，Team Web 行为测试共 10 项通过。2026-11-22，Linux x86_64 的 3 项 Mobile 重启与恢复用例及 10 项 Team Web 行为回归通过。 [Linux补验](../2026-11-22-linux-follow-up.md)

| 范围 | 测试目标 | 结果 |
|---|---|---|
| 共享 HTTP 校验 | `zen-agent-http --lib` 的 `http_authority_must_agree_with_the_configured_host` | 1 项通过。修复前相同用例复现了不匹配的 Authority 被接受 |
| 生产监听、鉴权与 Team 路由 | `zen-agent-service` 的 `team_auth`、`team_sessions`、`team_governance`、`workspace_files` | 6、3、2、2 项通过，含实际监听装配与双库重开 |
| 单用户 Mobile HTTP | `zen-agent-service` 的 `mobile_http_smoke`，`zen-agent-http` 的 `discovery`，`zen-agent-app` 的 `remote_turn_cancellation` | 4、3、5 项通过 |
| 真实子进程和输出恢复 | `zen-agent-service` 的 `mobile_restart_smoke`、`mobile_output_restart` | 2、1 项通过。子进程强制退出与重启在 Windows 实际执行，本轮未执行 Linux 测试 |
| SQLite、身份和绑定 | `zen-agent-adapters` 的 `mobile_access_sqlite`、`mobile_identity`、`mobile_bindings`，`zen-agent-app` 的 `mobile_identity` | 11、5、4、1 项通过 |
| 飞书与 Team 治理 | `zen-agent-adapters` 的 `feishu_identity`，`zen-agent-app` 的 `team_governance` | 1、5 项通过 |
| 共享运行时夹具的相邻回归 | `zen-agent-app` 的 `mobile_admission_runtime`、`mobile_readonly_dispatch`、`turn_cancellation_smoke`、`v0200_m5_process_bridge` | 1、4、15、3 项通过。沙箱不可用时，进程请求在准入处被拒绝，旧执行器调用次数为零 |
| Team Web | `node --check bins/zen-agent-service/assets/team/app.js`，`node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs` | 语法检查通过，10 项行为测试通过 |
