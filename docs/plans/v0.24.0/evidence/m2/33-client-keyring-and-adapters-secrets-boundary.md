# M2-T2 批 B：Keyring / `protected-secrets` 契约保护与 `client → adapters` 穿透剥离

日期：2026-11-21；本批起点 `57834af0`（M2-T2 批 A）。主工作区顺序执行，无子代理。

## 1. 变更与边界收缩

1. **契约先行（RED → GREEN）**：
   - 在 [crates/zen-agent-client/src/auth.rs](../../../../crates/zen-agent-client/src/auth.rs) 新增 `auth::tests`，覆盖：
     - `keyring::Error::NoEntry` → `Ok(None)` 与 `NoStorageAccess` → `credential.setup_needed` 错误映射；
     - 凭据后端不可用时 `TeamAuthClient::http_token`、`TeamAuthClient::logout` 与 `AuthenticatedChannel` 均 fail-closed（返回 `FAILED_PRECONDITION` + `credential.setup_needed` / `could not clear local protected credential`，不静默匿名重试）；
     - 缺失与非法存储凭据不泄露明文 secret（含 `InMemoryProtectedSecretBackend` `Debug` 脱敏）；
     - Manifest 边界契约：`zen-agent-client` 不依赖 `zen-agent-adapters`；`zen-agent-adapters` 的 `protected-secrets` 不包含 `zen-agent-domain` / `zen-agent-ports`，`zen-agent-sandbox-protocol` 与 `windows-sys` 均为 `optional = true`；`zen-agent-adapters` 与 `zen-agent-service` 生产依赖零反向依赖 `zen-agent-client`。
   - 在 [crates/zen-agent-adapters/src/mcp_oauth_token_store.rs](../../../../crates/zen-agent-adapters/src/mcp_oauth_token_store.rs) 新增 `mcp_oauth_token_store::tests`，确保 `--no-default-features --features protected-secrets` 下具备独立 keyring 映射单测。
2. **客户端本地化与 `adapters` 穿透剥离**：
   - 在 [crates/zen-agent-client/src/auth.rs](../../../../crates/zen-agent-client/src/auth.rs) 本地提供 `ProtectedSecretBackend`、`InMemoryProtectedSecretBackend`、`KeyringProtectedSecretBackend`（沿用服务名 `"zen-agent.mcp-oauth.v1"`、账户键格式 `"team-api:v1:{sha256}"` 与 `"credential.setup_needed"` 契约），由 [crates/zen-agent-client/src/lib.rs](../../../../crates/zen-agent-client/src/lib.rs) 重导出，更新 [connect.rs](../../../../crates/zen-agent-client/src/connect.rs)、[workspace.rs](../../../../crates/zen-agent-client/src/workspace.rs)、[team_auth_client.rs](../../../../crates/zen-agent-client/tests/team_auth_client.rs) 及测试消费者 [workspace_files.rs](../../../../bins/zen-agent-service/tests/workspace_files.rs)（仅 `[dev-dependencies]` 测试）。
   - 从 [crates/zen-agent-client/Cargo.toml](../../../../crates/zen-agent-client/Cargo.toml) 移除 `zen-agent-adapters`，改为直接依赖 `async-trait` 与 `keyring`。
   - 在 [crates/zen-agent-adapters/Cargo.toml](../../../../crates/zen-agent-adapters/Cargo.toml) 将 `protected-secrets` 收敛为 `["dep:anyhow", "dep:async-trait", "dep:keyring"]`，将 `zen-agent-sandbox-protocol` 与 Windows `windows-sys` 改为 `optional = true` 并归入 `full` feature；在 [crates/zen-agent-adapters/src/lib.rs](../../../../crates/zen-agent-adapters/src/lib.rs) 与 [mcp_oauth_token_store.rs](../../../../crates/zen-agent-adapters/src/mcp_oauth_token_store.rs) 将服务端 `McpOAuthProtectedTokenStore` 归入 `#[cfg(feature = "full")]`。

## 2. 依赖树前后对照

| 目标 | 批 A 基线工作区／平台穿透 | 批 B 后工作区／平台穿透 | 日志 |
|---|---|---|---|
| `zen-agent-client --edges normal` | `zen-agent-adapters`、`zen-agent-core`、`zen-agent-domain`、`zen-agent-ports`、`zen-agent-sandbox-protocol`、`zen-agent-proto` | 仅 `zen-agent-proto`（零后端工作区包） | [t2-after-zen-agent-client-normal.log](logs/t2-after-zen-agent-client-normal.log) |
| `zen-agent-adapters --no-default-features --features protected-secrets --edges normal` | `zen-agent-domain`、`zen-agent-ports`、`zen-agent-sandbox-protocol`、直接 `windows-sys` | 零工作区依赖、零直接 `windows-sys`（仅 `keyring` 传递 `windows-native-keyring-store`） | [t2-after-zen-agent-adapters-protected-secrets-normal.log](logs/t2-after-zen-agent-adapters-protected-secrets-normal.log) |
| `zen-agent-adapters --no-default-features --features channels --edges normal` | `zen-agent-domain`、`zen-agent-ports`、`zen-agent-sandbox-protocol`、直接 `windows-sys` | 仅 `zen-agent-domain`、`zen-agent-ports`（零 `zen-agent-sandbox-protocol`、零直接 `windows-sys`） | [t2-after-zen-agent-adapters-channels-normal.log](logs/t2-after-zen-agent-adapters-channels-normal.log) |

## 3. 定向验证证据

| 阶段 | 命令 | 结果与日志 |
|---|---|---|
| RED | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --lib auth::tests -- --test-threads=1` | `exit 101`（`1 passed; 1 failed`：`client_and_adapters_secrets_boundary_contracts` 在剥离前精确失败），见 [t2-keyring-boundary-red.log](logs/t2-keyring-boundary-red.log) |
| GREEN（client auth 单测） | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --lib auth::tests -- --test-threads=1` | `exit 0`（`4 passed; 0 failed`），见 [t2-keyring-client-auth-green.log](logs/t2-keyring-client-auth-green.log) |
| GREEN（client team_auth 集成） | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --test team_auth_client -- --test-threads=1`（因回环 TCP 在沙箱外执行） | `exit 0`（`1 passed; 0 failed`），见 [t2-keyring-team-auth-client-green.log](logs/t2-keyring-team-auth-client-green.log) |
| GREEN（adapters `protected-secrets` 独立编译单测） | `cargo test --locked --offline -j1 -p zen-agent-adapters --no-default-features --features protected-secrets --target-dir target/v024-m1/win10-x64-rust1991/default --lib -- --test-threads=1` | `exit 0`（`1 passed; 0 failed`），见 [t2-keyring-adapters-secrets-lib-green.log](logs/t2-keyring-adapters-secrets-lib-green.log) |
| GREEN（adapters 服务端 OAuth 解析消费） | `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test mcp_oauth_credential_resolution_smoke -- --test-threads=1`（因回环 HTTP 在沙箱外执行） | `exit 0`（`6 passed; 0 failed`），见 [t2-keyring-adapters-oauth-resolution-green.log](logs/t2-keyring-adapters-oauth-resolution-green.log) |
| OBSERVED（adapters token store 既有 schema 断言） | `cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test mcp_oauth_token_store_smoke -- --test-threads=1` | `2 passed; 1 failed; 1 ignored`（`protected_token_store_round_trips_exact_binding_replaces_and_deletes` 与 `unavailable_protected_backend_fails_closed_without_secret_text` 均通过；`unavailable_backend_leaves_no_sqlite_authorization_or_token_trace` 第 179 行因既有 Team Auth SQLite 表 `team_api_tokens` / `team_user_daily_tokens` / `team_token_attempts` 含 `"token"` 子串而既有失败，非本批引入），见 [t2-keyring-adapters-oauth-store-green.log](logs/t2-keyring-adapters-oauth-store-green.log) |
| GREEN（service `workspace_files` 编译） | `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test workspace_files --no-run` | `exit 0`（含 `zen-agent-service` / `zen-agent-channeld` / `zen-agent-cli` / `zen-agent-tui` 联编通过），见 [t2-keyring-service-workspace-files-compile.log](logs/t2-keyring-service-workspace-files-compile.log) |
