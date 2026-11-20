# M2-T2 批 A：基线依赖树与客户端／CLI Doctor Profile 读取解耦

日期：2026-11-21；本批起点 `6d232faf`（M2-T1 完成点）。主工作区顺序执行，无子代理。

## 1. 基线依赖树采集

按 M2-T2 要求，在改动前采集 `zen-agent-client`、`zen-agent-cli`、`zen-agent-tui-app`、`zen-agent-acp`、`zen-agent-tui`、`zen-agent-presentation` 的 `--edges normal` 与 `--edges all`，以及 `zen-agent-adapters` 在 `protected-secrets` 与 `channels` 下的 `--edges normal` 基线：

| 包／feature | `--edges normal` 日志 | `--edges all` 日志 | 基线工作区／平台穿透 |
|---|---|---|---|
| `zen-agent-client` | [t2-baseline-zen-agent-client-normal.log](logs/t2-baseline-zen-agent-client-normal.log) | [t2-baseline-zen-agent-client-all.log](logs/t2-baseline-zen-agent-client-all.log) | `zen-agent-adapters`（`protected-secrets`）→ `zen-agent-domain` / `zen-agent-ports` / `zen-agent-sandbox-protocol` / `windows-sys`；`zen-agent-core` → `zen-agent-domain` |
| `zen-agent-cli` | [t2-baseline-zen-agent-cli-normal.log](logs/t2-baseline-zen-agent-cli-normal.log) | [t2-baseline-zen-agent-cli-all.log](logs/t2-baseline-zen-agent-cli-all.log) | 直接依赖 `zen-agent-core`（仅 `src/doctor.rs` 读取 `client.json`）；`[dev-dependencies]` 依赖 `zen-agent-service` 默认 feature（连带激活 `local-embeddings` → `ort` / `tokenizers`） |
| `zen-agent-tui-app` | [t2-baseline-zen-agent-tui-app-normal.log](logs/t2-baseline-zen-agent-tui-app-normal.log) | [t2-baseline-zen-agent-tui-app-all.log](logs/t2-baseline-zen-agent-tui-app-all.log) | normal 经 `zen-agent-client` 间接带入 `adapters` / `core`；dev 经 `zen-agent-service`（`default-features = false`） |
| `zen-agent-acp` | [t2-baseline-zen-agent-acp-normal.log](logs/t2-baseline-zen-agent-acp-normal.log) | [t2-baseline-zen-agent-acp-all.log](logs/t2-baseline-zen-agent-acp-all.log) | normal 经 `zen-agent-client` 间接带入 `adapters` / `core`；dev 经 `zen-agent-service`（`default-features = false`） |
| `zen-agent-tui` | [t2-baseline-zen-agent-tui-normal.log](logs/t2-baseline-zen-agent-tui-normal.log) | [t2-baseline-zen-agent-tui-all.log](logs/t2-baseline-zen-agent-tui-all.log) | 经 `zen-agent-client` 间接带入 `adapters` / `core` |
| `zen-agent-presentation` | [t2-baseline-zen-agent-presentation-normal.log](logs/t2-baseline-zen-agent-presentation-normal.log) | [t2-baseline-zen-agent-presentation-all.log](logs/t2-baseline-zen-agent-presentation-all.log) | 经 `zen-agent-client` 间接带入 `adapters` / `core` |
| `zen-agent-adapters`（`protected-secrets` / `channels`） | [t2-baseline-zen-agent-adapters-protected-secrets-normal.log](logs/t2-baseline-zen-agent-adapters-protected-secrets-normal.log)、[t2-baseline-zen-agent-adapters-channels-normal.log](logs/t2-baseline-zen-agent-adapters-channels-normal.log) | — | 非 optional `zen-agent-sandbox-protocol` 与 `cfg(windows) windows-sys`，且 `protected-secrets` 包含 `zen-agent-domain` / `zen-agent-ports` |

## 2. Profile 读取契约保护与轻量职责迁移

1. **契约先行（RED → GREEN）**：
   - 在 [crates/zen-agent-client/src/config.rs](../../../../crates/zen-agent-client/src/config.rs) 新增 `config::tests`，覆盖 `client.json` 缺失、纯空白字符、合法 `service_endpoint`、非法 JSON 语法、缺失 `service_endpoint` 字段 5 类解析行为，以及 `LocalProfileLayout`（`.zen-agent/client.json`、`service.json`、`state.sqlite3`、`skills`、`database_url`）和 `zen-agent-client` / `zen-agent-cli` normal 依赖不引入 `zen-agent-core` 的边界断言。
   - 在 [bins/zen-agent-cli/tests/cli_doctor_smoke.rs](../../../../bins/zen-agent-cli/tests/cli_doctor_smoke.rs) 新增 `doctor_local_checks_accept_whitespace_and_configured_client_json`，补齐 `doctor` 本地预检对空白 `client.json` 与配置端点的契约覆盖，同时保持 `doctor_production_source_is_read_only` 只读源码门禁。
2. **解耦实现**：
   - 在 [crates/zen-agent-client/src/config.rs](../../../../crates/zen-agent-client/src/config.rs) 内聚轻量 `LocalProfileLayout`、`ClientProfileConfig` 与 `load_client_profile_config`，由 [crates/zen-agent-client/src/lib.rs](../../../../crates/zen-agent-client/src/lib.rs) 公开重导出；不将整个 `zen-agent-core` 并入 `zen-agent-domain`。
   - 从 [crates/zen-agent-client/Cargo.toml](../../../../crates/zen-agent-client/Cargo.toml) 移除 `zen-agent-core` 依赖，并将 [crates/zen-agent-client/tests/client_probe_smoke.rs](../../../../crates/zen-agent-client/tests/client_probe_smoke.rs) 切换至 `zen_agent_client::LocalProfileLayout::workspace_local`。
   - 将 [bins/zen-agent-cli/src/doctor.rs](../../../../bins/zen-agent-cli/src/doctor.rs) 的 `load_client_profile_config` / `LocalProfileLayout` 导入切换至 `zen_agent_client`，并将 [bins/zen-agent-cli/Cargo.toml](../../../../bins/zen-agent-cli/Cargo.toml) 中的 `zen-agent-core` 从生产 `[dependencies]` 移至仅测试 fixture 使用的 `[dev-dependencies]`。
   - 服务端 [crates/zen-agent-core/src/local_profile.rs](../../../../crates/zen-agent-core/src/local_profile.rs) 的 `LocalProfileLayout` / `ClientProfileConfig` / `load_client_profile_config` 原样保留，服务端零反向依赖 `zen-agent-client`。

## 3. 定向验证证据

| 阶段 | 命令 | 结果与日志 |
|---|---|---|
| RED | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --lib config::tests -- --test-threads=1` | `exit 101`（`1 passed; 1 failed`：`client_and_cli_doctor_normal_dependencies_do_not_pull_zen_agent_core` 在解耦前精确失败），见 [t2-profile-config-red.log](logs/t2-profile-config-red.log) |
| GREEN（client 单测） | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --lib config::tests -- --test-threads=1` | `exit 0`（`3 passed; 0 failed`），见 [t2-profile-config-green.log](logs/t2-profile-config-green.log) |
| GREEN（client probe 集成） | `cargo test --locked --offline -j1 -p zen-agent-client --target-dir target/v024-m1/win10-x64-rust1991/default --test client_probe_smoke -- --test-threads=1` | `exit 0`（`8 passed; 0 failed`），见 [t2-profile-client-probe-green.log](logs/t2-profile-client-probe-green.log) |
| GREEN（doctor 集成与只读门禁） | `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --test cli_doctor_smoke -- --test-threads=1 --skip doctor_binary_passes_with_embedded_service` | `exit 0`（`18 passed; 0 failed`），见 [t2-profile-cli-doctor-smoke-green.log](logs/t2-profile-cli-doctor-smoke-green.log) |
| GREEN（core profile 回归） | `cargo test --locked --offline -j1 -p zen-agent-core --target-dir target/v024-m1/win10-x64-rust1991/default --test local_profile_smoke -- --test-threads=1` | `exit 0`（`10 passed; 0 failed`），见 [t2-profile-core-smoke-green.log](logs/t2-profile-core-smoke-green.log) |
