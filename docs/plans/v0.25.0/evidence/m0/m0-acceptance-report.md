# `zen-agent` v0.25.0-M0 实施与验收证据报告

**日期：** 2026-11-24  
**规划基线：** `2c322954`（`Cargo.toml` 为 `0.25.0-alpha.1`，改动当前位于主工作区待提交，因执行环境 `.git/` 为只读）  
**执行环境：**
- OS：`Linux 7.0.0-43-generic x86_64`（Ubuntu 24.04）
- Rust：`rustc 1.98.1 (48a229cea 2026-09-01)` / `cargo 1.98.1 (797e8a9bc 2026-08-05)`
- Node.js：`v24.22.3`
- Python：`Python 3.12.3`
- 账号上下文：`uid=1000(ddx) gid=1000(ddx)`（不含宿主机容器组 GID `65532` 与宿主机 Docker daemon/独立云盘挂载）

---

## 1. 逐项父任务实测结果

### `M0-T1`（`LD01`：无飞书 Team HTTP 启动闭环与 Web 登录修复）— 代码与测试 PASS

- **核心交付**：
  - `bins/zen-agent-service/src/grpc.rs`：Team HTTP 监听条件由 `team_enforced() && feishu.login.is_some()` 改为 `team_enforced()`。
  - `bins/zen-agent-service/src/team_auth.rs`：`TeamIngress::new` 复用 `zen_agent_core::validate_public_origin` 对齐 HTTPS 与开发态 loopback HTTP 口径；`http_authorize` 对 `GET /` 与 `GET /team` 执行 `validate_request_headers` 后放行重定向。
  - `bins/zen-agent-service/src/team_web.rs`：新增 `GET /` 与 `GET /team` → `302 Found` `/team/`。
  - `bins/zen-agent-service/assets/team/app.js`：修复第 99 行 `if (!me || !token) return;` 为 `if (!me) return;`，补充无飞书 `503` 友好提示。
  - `bins/zen-agent-service/src/team_web_tests.rs`：移除 `line_count <= 500` 人为上限，保留 CSP/XSS 护栏并新增重定向与错误 `Host` 拒绝断言。
  - `bins/zen-agent-service/tests/team_web_behavior.test.cjs`：新增**整文件 IIFE** 启动 → 配对码兑换 → 进入工作区 → 切页 → 刷新保活 → 退出登出全流程测试。
- **实测命令与结果**：
  - `node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs` → **11 passed, 0 failed**
  - `cargo test --locked -p zen-agent-service --lib team_web` → **2 passed, 0 failed**
  - `cargo test --locked -p zen-agent-service --test team_auth` → **15 passed, 0 failed**（含真实无 `[feishu]` `run_with_listener_config_shutdown` TCP 端口启动、重定向、Cookie 登录与吊销测试）

### `M0-T2`（`LD02`：`profile_facts` 跨用户隐私隔离）— 代码与测试 PASS

- **核心交付**：
  - `crates/zen-agent-domain/src/profile.rs`：`ProfileFact` 新增 `owner_id: UserId`。
  - `crates/zen-agent-ports/src/profile_store.rs`：`ProfileFactStorePort` 所有读/写/禁用/重置接口均强制绑定 `owner_id: &UserId`。
  - `crates/zen-agent-adapters/src/sqlite/schema.rs` & `profile_store.rs`：新增 `owner_id` 列、索引 `idx_profile_facts_owner_state_scope_updated`，并实现事务内幂等旧表重建迁移（将原单列 `UNIQUE(profile_key)` 升级为 `UNIQUE(owner_id, profile_key)`，既有历史行归属 `UserId::local_single_user()`）。
  - `crates/zen-agent-app/`（`prompt_context.rs`、`boundaries/task.rs`、`services/turn.rs`、`services/learning.rs`、`services/learning/intents.rs`、`learning/workflow/profile_projection.rs`）与 `bins/zen-agent-service/src/grpc/session_skill_control.rs`：全部接线可信 `owner_id`，无会话或跨用户均 fail-closed。
- **实测命令与结果**：
  - `cargo test --locked -p zen-agent-domain --test profile_domain_smoke` → **3 passed, 0 failed**
  - `cargo test --locked -p zen-agent-ports --test profile_ports_smoke` → **1 passed, 0 failed**
  - `cargo test --locked -p zen-agent-adapters --test sqlite_profile_store_smoke` → **5 passed, 0 failed**（含旧表幂等迁移、成员 A/B 同 `profile_key` 共存及跨用户禁用/重置拒绝）
  - `cargo test --locked -p zen-agent-app --test profile_prompt_assembly_smoke cross_user_profile_facts_and_legacy_rows_never_leak_into_other_members_prompt` → **1 passed, 0 failed**

### `M0-T3`（`LD03`：无头 Linux 加密文件凭据后端）— 代码与测试 PASS

- **核心交付**：
  - `crates/zen-agent-adapters/src/encrypted_secret_backend.rs`：新增 `EncryptedFileSecretBackend`（复用已锁入的 `ring::aead::AES_256_GCM` + `zeroize`），支持 `$CREDENTIALS_DIRECTORY/zen-secret-kek` 优先与 `0600` KEK 文件（属主 UID、非符号链接、`mode & 0o077 == 0` fail-closed 校验），每条目独立 96-bit 随机 nonce + AAD 绑定 `namespace:account`，`flock` + 临时文件 `0600` + `sync_all` + 原子 `rename` 落盘。
  - `bins/zen-agent-service/src/secret_backend.rs`：统一服务端凭据后端工厂，替换 `grpc.rs`（MCP OAuth）、`team_auth.rs`（×2）与 `repository.rs`（`repository-credential` CLI 支持 `--profile-dir`）4 处默认 `KeyringProtectedSecretBackend`。
  - `bins/zen-agent-service/src/team_deployment.rs`：Linux 预检新增 `secret_backend` 检查项（缺失 / 权限超 `0600` / 非法格式均 fail-closed）。
- **实测命令与结果**：
  - `cargo test --locked -p zen-agent-adapters --test encrypted_secret_backend_smoke` → **3 passed, 0 failed**
  - `env -u DBUS_SESSION_BUS_ADDRESS -u DISPLAY cargo test --locked -p zen-agent-service --test team_deployment_preflight` → **3 passed, 0 failed**

### `M0-T4`（`LD04`：日志修复、Dockerfile 与 `packaging/team/` 模板对齐）— 代码与测试 PASS

- **核心交付**：
  - `Cargo.toml`（新增 `tracing-subscriber/json`，`Cargo.lock` 锁入 `tracing-serde v0.2.0`）、`bins/zen-agent-service/src/logging.rs`、`bins/zen-agent-service/src/main.rs`：启用 `EnvFilter::try_from_default_env()`（默认 `info`）与 `ZEN_LOG_FORMAT=pretty|json`（非法值 fail-closed），并新增零外部依赖 `zen-agent-service healthcheck` 子命令。
  - `packaging/service/Dockerfile`：移除硬编码 `CARGO_BUILD_JOBS=1`，补齐 `chown 10001:10001 /data/zen`，新增 `HEALTHCHECK CMD ["/usr/local/bin/zen-agent-service", "healthcheck"]`。
  - `packaging/team/`（`service.team.example.json`、`render-team-config.py`、`init-team-node.sh`、`zen-agent-team.service`、`README.md`、`tests/test_init_team_node.py`）与 `crates/zen-agent-core/src/local_profile.rs`（`windows_pipe_servers` 增加 `#[serde(default)]`）：默认无飞书 + `auth.public_origin` + `0600` `secret.kek` + 统一 `runtime-v0200.sqlite3` + 自动探测宿主机 Docker CLI 版本（移除固定 `"27.3.1"` 与 `windows_pipe_servers`）。
- **实测命令与结果**：
  - `cargo test --locked -p zen-agent-service --lib logging` → **2 passed, 0 failed**
  - `python3 -m unittest discover -s packaging/team/tests -v` → **15 passed, 0 failed**

### `M0-T5`（`LD04`：CI 门禁补盲与 Linux 实机验收）— 本地全量验证完成，待推送 CI 与目标部署节点复核

- **CI 与本地门禁实测**：
  - `.cargo/config.toml`：移除全局 `jobs = 1`。
  - `.github/workflows/ci.yml`：接入 `actions/cache@0057852bfaa89a56745cba8c7296529d2fc39830 # v4.3.0`，为 `ubuntu-24.04` 预置 `zen-workspace`（GID `65532`）并以 `sg zen-workspace` 运行 `zen-agent-service` Team 集成测试（`team_auth`、`team_sessions`、`workspace_files`、`team_governance`、`team_deployment_preflight`、`team_web`、`logging`），同时纳入 `sqlite_profile_store_smoke`、`encrypted_secret_backend_smoke`、`profile_prompt_assembly_smoke`（跨用户隔离）、`node --test` 与 `packaging/team/tests/`。
  - `rustfmt --edition 2021 --config skip_children=true --check`（全部改动 `.rs`）→ **PASS（0 差异）**
  - `cargo check --locked --workspace --lib --bins`（全部 23 个成员）→ **PASS（0 错误）**
  - `cargo clippy --locked --workspace --lib --bins --no-deps`（全部 23 个成员）→ **PASS（0 错误）**
  - `cargo test --locked -p zen-agent-service --test team_governance` → **3 passed, 0 failed**
- **本地实机冷启动与双成员端到端验收（11/11 PASS，脱敏摘要）**：
  1. `bash packaging/team/init-team-node.sh` 生成无 `[feishu]` 配置、`auth.public_origin`、`0600` `secret.kek`、`runtime-v0200.sqlite3` → **PASS**
  2. 无 D-Bus 执行 `check-team-deployment`：`0600` KEK 下 `profile=passed, secret_backend=passed`；改为 `0644` 时 fail-closed 返回 `secret_kek_insecure_permissions` → **PASS**
  3. `team-admin create-user` 创建 Admin / Member A / Member B，`check-team-open-gate` 返回 `data_ready: true` → **PASS**
  4. 无 D-Bus 执行 `repository-credential put/revoke`：`secrets.enc.json` 权限 `0600` 且磁盘零明文 → **PASS**
  5. `RUST_LOG=info ZEN_LOG_FORMAT=json zen-agent-service serve` 无飞书冷启动就绪（`/health/ready` 返回 `200`）→ **PASS**
  6. `zen-agent-service healthcheck` 退出码 `0` → **PASS**
  7. `GET /` 与 `GET /team` 返回 `302 Found`（`Location: /team/`），`GET /team/` 返回 `200`，`POST /auth/device/start` 返回 `503` → **PASS**
  8. Member A 兑换配对码下发 `HttpOnly; SameSite=Strict` Cookie → `/api/v1/me` `200` → 上传 `notes/hello.txt` → 版本化下载一致 → **PASS**
  9. Member B 兑换配对码后访问 Member A 工作区文件列表与内容均被拒绝（`404/404`）→ **PASS**
  10. Member A 调用 `POST /auth/token/revoke`（`204`）后凭原 Cookie 访问 `/api/v1/me` 返回 `401` → **PASS**
  11. 服务端日志全部为合法 JSON 行（含 `timestamp`/`level`/`message`）→ **PASS**

---

## 2. 尚未在当前沙箱环境闭环的外部签收项（如实记录）

1. **Git 提交与远端 GitHub Actions CI 全绿**：本沙箱 `.git/` 为只读，改动均保留在主工作区待提交推送，并观察 GitHub Actions `ubuntu-24.04`（含 `sg zen-workspace` GID `65532`）首次全绿。
2. **宿主机 GID `65532` + 独立工作区挂载盘 + 真实 Docker Session 镜像的完整 `check-team-deployment` 全绿与真实容器审批执行**：当前开发账号 `uid=1000(ddx)` 未加入组 `65532` 且无独立云盘/宿主机 Docker buildx 写权限，故本地 `team_sessions`、`workspace_files` 中依赖 `chown(..., 65532)` 的用例与 `check-build-context.py`（受只读 `~/.docker/buildx` 阻断）须在具备 GID `65532` 与 Docker daemon 的目标 Linux 节点 / CI Runner 上完成最终签收。
