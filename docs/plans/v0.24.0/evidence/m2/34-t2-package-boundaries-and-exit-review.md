# M2-T2 批 C 与完整出口审查：终端依赖、Dev 特征统一与包装包边界

日期：2026-11-21；本批起点 `7387e644`（M2-T2 批 B），M2-T2 起点 `6d232faf`（M2-T1 完成点）。主工作区顺序执行，无子代理。

## 1. `[dev-dependencies]` 特征统一与实测收益

1. **RED → GREEN 契约**：
   - 在 [crates/zen-agent-client/src/config.rs](../../../../crates/zen-agent-client/src/config.rs) 新增 `terminal_dev_service_dependencies_disable_default_embeddings_feature`，检查 `bins/zen-agent-cli/Cargo.toml`、`crates/zen-agent-tui-app/Cargo.toml` 与 `bins/zen-agent-acp/Cargo.toml` 的 `[dev-dependencies]` 中 `zen-agent-service` 均显式设置 `default-features = false`。
   - 改动前运行该测试触发预期 RED（`exit 101`，见 [t2-dev-feature-unification-red.log](logs/t2-dev-feature-unification-red.log)）；将 [bins/zen-agent-cli/Cargo.toml](../../../../bins/zen-agent-cli/Cargo.toml) 第 38 行调整为 `zen-agent-service = { path = "../zen-agent-service", default-features = false }` 后转绿。
2. **`[dev-dependencies]` 引入范围核对**：
   - `zen-agent-cli`：`tests/support/mod.rs`、`tests/cli_smoke.rs` 启动本地进程内 gRPC 夹具，并由 `zen-agent-core` 初始化临时 profile；统一关闭默认 `local-embeddings` 后，`--edges all` 中 `ort`/`tokenizers` 命中由 **16 降至 0**。
   - `zen-agent-tui-app`：仅 `tests/operator_effects_grpc_smoke.rs` 消费 `zen-agent-service`（已设 `default-features = false`）；`--edges normal` 零后端工作区包。
   - `zen-agent-acp`：仅 `tests/real_grpc_*.rs` 与 `tests/multi_turn_continuity_smoke.rs` 消费 `zen-agent-service`（已设 `default-features = false`）；`--edges normal` 仅含 `zen-agent-client` → `zen-agent-proto`。

## 2. 依赖树前后对照（实测包数与工作区穿透）

| 目标包 / feature | 基线 `normal` 唯一包数 | 改后 `normal` 唯一包数 | 基线 `all` 唯一包数 | 改后 `all` 唯一包数 | 改后 `normal` 工作区包（后端穿透检查） | 日志 |
|---|---:|---:|---:|---:|---|---|
| `zen-agent-client` | 185 | **147 (-38)** | 208 | **171 (-37)** | 仅 `zen-agent-proto`（零后端包） | [normal](logs/t2-after-zen-agent-client-normal.log) / [all](logs/t2-after-zen-agent-client-all.log) |
| `zen-agent-cli` | 248 | **231 (-17)** | 434 | **412 (-22)** | `client, presentation, proto, tui, tui-app`（零后端包，`all` 零 `ort/tokenizers`） | [normal](logs/t2-after-zen-agent-cli-normal.log) / [all](logs/t2-after-zen-agent-cli-all.log) |
| `zen-agent-tui-app` | 224 | **207 (-17)** | 373 | 373 (0) | `client, presentation, proto`（零后端包） | [normal](logs/t2-after-zen-agent-tui-app-normal.log) / [all](logs/t2-after-zen-agent-tui-app-all.log) |
| `zen-agent-acp` | 242 | **220 (-22)** | 374 | 374 (0) | `client, proto`（零后端包） | [normal](logs/t2-after-zen-agent-acp-normal.log) / [all](logs/t2-after-zen-agent-acp-all.log) |
| `zen-agent-tui` | 225 | **208 (-17)** | 258 | **241 (-17)** | `client, presentation, proto, tui-app`（零后端包） | [normal](logs/t2-after-zen-agent-tui-normal.log) / [all](logs/t2-after-zen-agent-tui-all.log) |
| `zen-agent-presentation` | 187 | **155 (-32)** | 210 | **179 (-31)** | `client, proto`（零后端包） | [normal](logs/t2-after-zen-agent-presentation-normal.log) / [all](logs/t2-after-zen-agent-presentation-all.log) |
| `zen-agent-adapters` (`protected-secrets`) | 88 | **20 (-68)** | — | — | 零工作区包、零直接 `windows-sys` | [normal](logs/t2-after-zen-agent-adapters-protected-secrets-normal.log) |
| `zen-agent-adapters` (`channels`) | 146 | **145 (-1)** | — | — | 仅 `domain, ports`（零 `sandbox-protocol`、零直接 `windows-sys`） | [normal](logs/t2-after-zen-agent-adapters-channels-normal.log) |
| `zen-agent-channel-composition` | — | 146 | — | 162 | `adapters(channels), domain, ports`（零 `sandbox-protocol`、零直接 `windows-sys`） | [normal](logs/t2-after-zen-agent-channel-composition-normal.log) / [all](logs/t2-after-zen-agent-channel-composition-all.log) |

服务端反向依赖检查：`zen-agent-service` 与 `zen-agent-adapters` 生产 `[dependencies]` 对 `zen-agent-client` 零依赖（已由 `auth::tests::client_and_adapters_secrets_boundary_contracts` 固化保护）。

## 3. 4 个候选包装／边界包评估结论

按 RD05 与 M2-T2 规则（不预设固定包数，保留或合并均须消费者、契约门禁与打包证据，渠道及 sandbox-init 受 T4.4 门槛约束），4 个候选包均**凭证据保留独立包边界**：

| 包 | 决定 | 消费者、门禁与打包证据 |
|---|---|---|
| `zen-agent-tui` (`bins/zen-agent-tui`) | 保留 | 由 `bins/zen-agent-cli/Cargo.toml:26` 消费，且被 6 个 M3/M4 门禁与产物清单脚本（`scripts/validate-v0.18.3-m4-core-gates.ps1`、`validate-v0.18.4-m4-{focused-gates,closure,artifact-manifest}.ps1`、`validate-v0.18.4-m3-{windows-platform,security}.ps1`）及 4 项契约测试（`tui_next_crate_boundary_smoke`、`tui_v0_18_4_retirement_contract`、`v0_18_4_m3_surface_security`、`m4_core_gate_validator_contract`）绑定，提供 `--features test-helpers` 探针二进制 `zen-agent-tui-terminal-restore-probe`。当前 `normal`/`all` 均零后端依赖（-17 包），合并无依赖收益且会破坏既有 M4 校验契约。 |
| `zen-agent-presentation` (`crates/zen-agent-presentation`) | 保留 | 同时被 `bins/zen-agent-cli/Cargo.toml:25` 与 `crates/zen-agent-tui-app/Cargo.toml:20` 共享，承担纯文本布局与脱敏边界；`crates/zen-agent-presentation/tests/dependency_boundary_smoke.rs` 强制禁止 `ratatui`/`crossterm`/`tokio`/`tonic`/`std::fs`/`std::net`/RPC 调用并限定仅读取 `zen_agent_client::snapshots::*`。当前 `normal` 降至 155 包（-32）。 |
| `zen-agent-channel-composition` (`crates/zen-agent-channel-composition`) | 保留（受 T4.4 约束） | 同时被 `bins/zen-agent-channeld/Cargo.toml:28`、`bins/zen-agent-service/Cargo.toml:33` 与 `crates/zen-agent-app/Cargo.toml:43`（dev）消费；经批 B 剥离 `adapters/channels` 中的 `zen-agent-sandbox-protocol` 与 `windows-sys` 穿透后已保持最小渠道装配边界。渠道平台运行行为继续受 M1-T4.4 延期门槛约束。 |
| `zen-agent-sandbox-init` (`bins/zen-agent-sandbox-init`) | 保留（受 T4.4 约束） | 独立 Linux 静态 musl 容器 PID-1 二进制，由 `packaging/sandbox/v0.20.0/{Dockerfile,Dockerfile.operator,README.md}` 与 `packaging/document/v0.22.2/{Dockerfile,README.md}` 打包（`ENTRYPOINT ["/usr/local/bin/zen-agent-sandbox-init","--protocol","v1"]`）；库目标仅被 `zen-agent-adapters`（`optional = true`，仅 `full`）与 `zen-agent-app`（dev）使用，并受 `v0200_m5_source_closure` 与 `scripts/fixtures/v0200-m5-process-allowlist.json` 闭环保护。Linux 容器内运行行为继续受 T4.4 门槛约束。 |

## 4. M2-T2 完整出口验证汇总

| 目标 | 命令（统一 `--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`） | 结果 | 日志 |
|---|---|---|---|
| RED（CLI dev 特征统一） | `cargo test -p zen-agent-client --lib config::tests::terminal_dev_service_dependencies_disable_default_embeddings_feature -- --exact --test-threads=1` | `exit 101`（预期失败） | [t2-dev-feature-unification-red.log](logs/t2-dev-feature-unification-red.log) |
| `zen-agent-client --lib` | `cargo test -p zen-agent-client --lib -- --test-threads=1` | `exit 0`（`50 passed; 0 failed`） | [t2-exit-client-lib-green.log](logs/t2-exit-client-lib-green.log) |
| `zen-agent-client` 集成（批 A/B） | `client_probe_smoke`（8 passed）+ `team_auth_client`（1 passed） | `exit 0`（`9 passed; 0 failed`） | [client_probe](logs/t2-profile-client-probe-green.log) / [team_auth_client](logs/t2-keyring-team-auth-client-green.log) |
| `zen-agent-presentation` 边界 | `cargo test -p zen-agent-presentation --test dependency_boundary_smoke -- --test-threads=1` | `exit 0`（`2 passed; 0 failed`） | [t2-exit-presentation-boundary.log](logs/t2-exit-presentation-boundary.log) |
| `zen-agent-tui` 边界与退役契约 | `cargo test -p zen-agent-tui --test tui_next_crate_boundary_smoke --test tui_v0_18_4_retirement_contract -- --test-threads=1` | `exit 0`（`3 passed; 0 failed`） | [t2-exit-tui-boundary.log](logs/t2-exit-tui-boundary.log) |
| `zen-agent-acp` 本地配置与边界 | `local_client_config_smoke`（`3 passed; 0 failed`）；`boundary_smoke`（依赖方向与 M5/M6 3 项通过；2 项为 `bins/zen-agent-acp` 零改动既有源码失败） | `local_client_config_smoke exit 0` | [local_client_config](logs/t2-exit-acp-local-client-config.log) / [boundary](logs/t2-exit-acp-boundary.log) |
| `zen-agent-tui-app` 边界 | `dependency_boundary_smoke`（`product_manifest_uses_only_approved_tui_dependencies` 等 4 项通过；1 项 `widgets` 含 `zen_agent_client` 为 `crates/zen-agent-tui-app` 零改动既有失败） | 4/5 通过（0 改动既有失败） | [t2-exit-tui-app-boundary.log](logs/t2-exit-tui-app-boundary.log) |
| `zen-agent-cli` 边界、配置与 smoke | `cli_dispatch_boundary_smoke`（10 passed）+ `m4_core_gate_validator_contract`（1 passed）+ `cli_config_smoke`（4 passed）+ `cli_doctor_smoke`（18 passed）+ `cli_smoke --no-run` 编译通过 | `exit 0`（注：`cli_smoke` 的 `status_command_can_boot_from_profile_config_without_explicit_endpoint` 与 `cli_doctor_smoke` 的 `doctor_binary_passes_with_embedded_service` 为既有 `auth.mode` 夹具失败） | [cli-boundary](logs/t2-exit-cli-boundary.log) / [cli-config](logs/t2-exit-cli-config-smoke.log) / [cli-smoke-compile](logs/t2-exit-cli-smoke-compile.log) |
| `zen-agent-service --test team_auth` | `cargo test -p zen-agent-service --test team_auth -- --test-threads=1`（因回环 TCP 在沙箱外执行） | `exit 0`（`5 passed; 0 failed`） | [t2-exit-service-team-auth.log](logs/t2-exit-service-team-auth.log) |
| 全仓库与二进制编译检查 | `cargo check --locked --offline -j1 --workspace --lib --bins`（因 `protoc.exe` WOW64 在沙箱外执行） | `exit 0`（20 个工作区包全部编译检查通过） | [t2-exit-workspace-check-lib-bins.log](logs/t2-exit-workspace-check-lib-bins.log) |

## 5. M2-T2 出口裁定

- 各客户端与终端目标（`zen-agent-client`、`zen-agent-cli`、`zen-agent-tui-app`、`zen-agent-acp`、`zen-agent-tui`、`zen-agent-presentation`）的 `--edges normal` 均已彻底切断后端工作区包穿透；`zen-agent-adapters` 在 `protected-secrets` 与 `channels` 模式下不再无条件穿透 `zen-agent-sandbox-protocol` / `windows-sys`；终端 `[dev-dependencies]` 对 `zen-agent-service` 统一禁用默认 `local-embeddings`。
- 服务端与适配器零新增 SDK（`zen-agent-client`）反向依赖；Profile/Keyring 命名与错误契约保持不变；4 个候选边界包已凭消费者与打包证据明确保留。
- **M2-T2 父任务完成（M2 `2/7`，全版 `9/21`）**。M1 维持 `4/5`、`15/16`、`T4.4` 延期；`implementation_complete=false`、`release_ready=false`。
