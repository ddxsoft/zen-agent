# Phase E2 功能模块与代码实现独立审评报告

- **审评日期**：2026-11-25
- **审评范围**：`Phase E2` 落地提交 `41fdc011` 及当前 `HEAD`（`f6d188a2`）状态
- **对照基线**：
  - [Monorepo 共享内核与双发行版架构设计方案](../../../../architecture/v0.25/v0.25.0/2026-11-24-zen-agent-monorepo-dual-edition-design.md)（`DE01`–`DE06`）
  - [Monorepo 双发行版分阶段实施计划](../../2026-11-24-monorepo-dual-edition-implementation-plan.md)（Phase E2 阶段硬出口、`E2-T1`–`E2-T5` 及执行台账）
- **审评方式**：3 个独立子代理零信任只读审计（`E2-T1/T2` 沙箱与特性隔离、`E2-T3/T4` HTTP 与 Core 配置拆分、`E2-T5` 打包与 CI/门禁），交叉验证源码、Cargo 依赖图、特性组合编译、Rust/Python 测试与脚本边界。

---

## 一、总体结论（Executive Verdict）

> [!CAUTION]
> **综合判定：FAIL / NEEDS FIX（未达到 Phase E2 可关闭签收标准）**
>
> Phase E2 成功消除了生产级 `crates/* → bins/zen-agent-sandbox-init` 反向依赖，并让 `zen-team` 默认构建净减 52 个 `desktop-keyring` 相关 crate；但多处模块仍停留在**“局部/纸面隔离”**阶段，且实测暴露了 **7 项 P0 阻断级问题**（含 macOS 编译阻断、容器镜像路径穿越漏洞、Cargo 特性组合编译失败、`edition_profiles` 零生产接线导致 `zen-personal init-profile` 功能失效、Docker `HEALTHCHECK` 必返 `403`、以及安全进程白名单闭环守卫回归）。

### 分模块与阶段硬出口核验总表

| 模块 / 门禁 | 对应决策 | 独立审评判定 | 核心结论摘要 |
|---|---|---|---|
| **E2-T1**（`sandbox-protocol` 抽提与反向依赖清零） | `DE02` | **NEEDS FIX (P0)** | 生产 Cargo 图 `crates/* → bins/*` 已清零；但 909 行 Linux PID 1 运行时直接迁入共享内核导致 **macOS 编译失败**（P0-1），`run_image_bridge` 存在 **路径穿越漏洞**（P0-2），且 `v0200_m5_source_closure` 未入 CI 已在 `HEAD` 回归（P0-7）。 |
| **E2-T2**（Cargo Feature 物理隔离） | `DE03` | **FAIL (P0)** | 仅实际从 `zen-team` 剥离了 `desktop-keyring`（52 crate）；`--features desktop-keyring` 单独编译失败、`windows-platform` 源码零 `cfg` 门控（P0-3）；`DE03` 规划的 `core-storage`/`headless-secrets`/`team-docker` 未拆；`channels`/`zen-agent-channel-composition`/`local-embeddings` 仍泄漏至双版；`edition_dependency_boundaries` 存在特性统一与目标过滤假阴性。 |
| **E2-T3**（`zen-agent-http` 与服务装配拆分） | `DE03` | **FAIL (P0)** | `zen-team`/`zen-personal` 的 feature 传播正确，但 `zen-agent-http` 依赖**零 optional 裁剪**；约 4,300+ 行 Team HTTP/Web 代码与 58.7 KiB 静态资产仍无门控编入 `zen-personal`，Mobile OIDC 仍编入 `zen-team`（P0-5）；存在静默降级、限流清桶/XFF 绕过与 `HEAD` `team_auth` 测试回归。 |
| **E2-T4**（`zen-agent-core` `edition_profiles` 分治） | `DE04` | **FAIL (P0)** | **典型“纸面隔离”死代码**：`team_profile` 与 `personal_profile` 在生产入口**零调用**；`zen-team serve` 无 `--profile-dir` 仍回退 `./.zen-agent`（违反 `DE04`）；`zen-personal init-profile` 未切到新实现导致 Track P 原生沙箱与审批默认配置实际失效（P0-4）。 |
| **E2-T5**（双发行版打包与 CI 门禁） | `DE05`/`DE06` | **NEEDS FIX (P0)** | Python 单测（5/5 + 16/16）与 `bash -n` 通过；但 `Dockerfile` `HEALTHCHECK` 因严格 `Host` 校验必返 `403`（P0-6），`build-zen-team.sh` 构建 `session-worker` 重新拉入 `desktop-keyring`，`build-zen-personal.sh` 在 Windows 必败，`.dockerignore` 依赖漏写 `packaging/*` 的偶发放行，CI 缺多项单特性与 `acp` 测试。 |
| **Gate #4**（冷编译耗时与二进制体积对照） | 阶段硬出口 | **FAIL (证据缺失)** | 全仓库无任何 E2 前后冷编译耗时（秒）与二进制体积（MiB）实测对照文档，台账仅以 `cargo tree` crate 数替代。 |

---

## 二、P0 阻断级问题（必须优先修复）

### [P0-1] E2-T1：`init_runtime.rs` 用 `#[cfg(unix)]` 门控 Linux 专属 `libc::prctl`，迁入共享内核后阻断 macOS 构建
- **位置**：[crates/zen-agent-sandbox-protocol/src/init_runtime.rs](../../../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs#L687-L697)
- **证据**：
  ```rust
  #[cfg(unix)]
  fn configure_child_process_tree(command: &mut Command) -> Result<(), InitError> {
      let result = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
      ...
      command.process_group(0);
      Ok(())
  }
  ```
  E2-T1 将原本只属于 Linux 容器二进制 `bins/zen-agent-sandbox-init` 的代码迁入被 `zen-personal` 无条件依赖的 `zen-agent-sandbox-protocol`。macOS 满足 `cfg(unix)` 但无 `libc::prctl` / `PR_SET_CHILD_SUBREAPER`，直接导致 `macos-14` CI（[.github/workflows/ci.yml](../../../../../.github/workflows/ci.yml#L194-L241)）编译失败（对比 [session_worker.rs](../../../../../crates/zen-agent-adapters/src/bin/session_worker.rs#L81) 已正确使用 `#[cfg(target_os = "linux")]`）。
- **修复建议**：将 `prctl(PR_SET_CHILD_SUBREAPER)` 单独收窄为 `#[cfg(target_os = "linux")]`；进一步将 `init_runtime` 进程启动逻辑置于可选 `init-runtime` feature 下，默认仅保留协议编解码与纯 ELF/Bundle 校验。

### [P0-2] E2-T1：`run_image_bridge` 仅做词法 `starts_with` 检查，存在 `..` 路径穿越安全漏洞
- **位置**：
  - [crates/zen-agent-sandbox-protocol/src/init_runtime.rs](../../../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs#L334-L348)
  - [crates/zen-agent-adapters/src/bin/session_worker.rs](../../../../../crates/zen-agent-adapters/src/bin/session_worker.rs#L582-L601)
- **证据**：`if !bundle_root.starts_with("/opt/zen-agent/mcp")` 为纯词法前缀匹配，不规整 `..` 也不解析符号链接。传入 `/opt/zen-agent/mcp/../../../workspace/evil` 会通过校验，随后 `run_bridge_inner(..., image_bundle = true)` 跳过 `load_and_verify_linux_abi` 并以穿越后的目录作为 `root`，绕过只读镜像 `/opt/zen-agent/mcp` 信任边界执行可写工作区内的任意程序。
- **修复建议**：拒绝非 `Component::Normal`/`RootDir` 路径组件，对 `bundle_root` 与 `/opt/zen-agent/mcp` 分别 `canonicalize` 后校验 `canonical_bundle.starts_with(&canonical_allowed_root)`，并传入规范化路径；补齐路径穿越与符号链接单测。

### [P0-3] E2-T2：Cargo 特性组合编译破坏（`desktop-keyring` 单独编不过；`windows-platform` 源码零门控）
- **位置**：
  - [crates/zen-agent-adapters/Cargo.toml](../../../../../crates/zen-agent-adapters/Cargo.toml#L9-L11)、[L93-L103](../../../../../crates/zen-agent-adapters/Cargo.toml#L93-L103)
  - [crates/zen-agent-adapters/src/lib.rs](../../../../../crates/zen-agent-adapters/src/lib.rs#L41-L42)、[L169-L174](../../../../../crates/zen-agent-adapters/src/lib.rs#L169-L174)
  - 8 个含 `windows_sys` 的源码文件：`filesystem_access/handles.rs`、`filesystem_broker/windows.rs`、`sandbox/docker.rs`、`sandbox/docker/control.rs`、`sandbox/docker/snapshot.rs`、`sqlite/approval_migration.rs`、`sqlite/memory_migration.rs`、`tools/readonly_git_staging.rs`
- **证据**：
  1. 实测 `cargo check --locked -p zen-agent-adapters --no-default-features --features desktop-keyring` 退出码 `101`：`error[E0432]: unresolved import mcp_oauth_token_store`（`desktop-keyring = ["dep:keyring"]` 未启用 `"protected-secrets"`）。
  2. `windows-sys` 被设为 `optional = true` 并仅由 `windows-platform` 启用，但全部 8 处 `use windows_sys::...` 仅写 `#[cfg(windows)]` 而无 `feature = "windows-platform"` 门控——Windows 下构建 `core-runtime`、`zen-agent-app` 或 `zen-team` 必编译失败。
- **修复建议**：将 `desktop-keyring` 改为 `["protected-secrets", "dep:keyring"]`；对 `windows-sys` 将其放回 `[target.'cfg(windows)'.dependencies]` 的 `core-runtime` 路径（Linux 目标原本就不拉取），或为全部 8 处补齐 `#[cfg(all(windows, feature = "windows-platform"))]` 门控。

### [P0-4] E2-T4：`edition_profiles.rs` 零生产接线（“纸面隔离”死代码），违反 `DE04` 并导致 `zen-personal init-profile` 生产缺陷
- **位置**：
  - [crates/zen-agent-core/src/edition_profiles.rs](../../../../../crates/zen-agent-core/src/edition_profiles.rs#L1-L85)
  - [bins/zen-team/src/main.rs](../../../../../bins/zen-team/src/main.rs#L72-L94)、[bins/zen-agent-service/src/config.rs](../../../../../bins/zen-agent-service/src/config.rs#L637-L639) / [L759-L770](../../../../../bins/zen-agent-service/src/config.rs#L759-L770)
  - [bins/zen-personal/src/main.rs](../../../../../bins/zen-personal/src/main.rs#L67-L93)、[bins/zen-agent-service/src/lib.rs](../../../../../bins/zen-agent-service/src/lib.rs#L128-L131)
- **证据**：
  1. 全仓 `git grep` 证实 `team_profile::*` 与 `personal_profile::*` 在 `bins/` 和 `crates/*/src/` 中**生产调用数为 0**。
  2. `zen-team serve` 未传 `--profile-dir` 时走 `resolve_service_config` → `default_profile_dir()`（`./.zen-agent`），违背 `DE04`「面向 FHS 目录，严禁隐式回退 `.zen-agent/`」。
  3. Track P（`82d78196`）更新了未接线的 `edition_profiles.rs:59-61`（改用 `initialize_personal_local_profile` 生成默认原生沙箱与监督审批），但 `bins/zen-personal/src/main.rs:81` 仍调用旧 `zen_agent_service::initialize_profile` → `initialize_workspace_local_profile`（`sandbox: None, approval: None`），导致真实 `zen-personal init-profile` 与 `zen` 自动拉起生成的配置**缺失受控沙箱与审批策略**。
- **修复建议**：在 `bins/zen-agent-service/src/config.rs` 拆分 `resolve_team_service_config`（默认 FHS `/etc/zen-agent` + fail-closed 加载）与 `resolve_personal_service_config`；将 `bins/zen-team`、`bins/zen-personal`（含 `init-profile`）与 `check-team-deployment` 真实接入 `edition_profiles`，并在双版 contract 测试中增加黑盒 CLI 验证。

### [P0-5] E2-T3：`zen-agent-http` 与 `zen-agent-service` 双版 HTTP 物理隔离严重不完整
- **位置**：
  - [crates/zen-agent-http/Cargo.toml](../../../../../crates/zen-agent-http/Cargo.toml#L7-L26)
  - [bins/zen-agent-service/src/lib.rs](../../../../../bins/zen-agent-service/src/lib.rs#L15-L30)、[team_web.rs](../../../../../bins/zen-agent-service/src/team_web.rs#L21-L52)、[mobile.rs](../../../../../bins/zen-agent-service/src/mobile.rs#L11-L34)
- **证据**：
  1. `zen-agent-http` 的 `team-http = []`、`personal-http = []` 均未将任何依赖设为 `optional = true`。实测 `cargo tree -p zen-agent-http --no-default-features` 仍强依赖全部 13 个 crate（含 `zen-agent-app`、`zen-agent-ports`、`sqlx`/`ring`/`zen-agent-adapters` 传递栈）。
  2. `bins/zen-agent-service/src/` 中约 4,300+ 行纯 Team 代码（`team_auth`、`team_sessions`、`team_governance`、`workspace_files`、`team_management`、`team_deployment`、`team_admin`、`repository`、`team_web` 及 `include_str!` 嵌入的 58.7 KiB Team Web 静态资源）与 `zen-agent-channel-composition` **无门控编入 `zen-personal`**；而 `mobile.rs` 中 `OidcVerifier`/`MobileAccessService`/`SqliteAccessStore`/`RemoteOutputService`/`document_delivery` **无门控编入 `zen-team`**。
- **修复建议**：将 `zen-agent-http` 中 `zen-agent-app`/`zen-agent-ports`/`tokio-util`/`futures`/`uuid`/`time` 等改为 `optional = true`（仅由 `personal-http` 启用）；在 `bins/zen-agent-service` 按 `#[cfg(feature = "edition-team")]` 与 `#[cfg(feature = "edition-personal")]` 实质裁剪模块及 `zen-agent-channel-composition` 依赖。

### [P0-6] E2-T5：`packaging/service/Dockerfile` 的 `HEALTHCHECK` 与严格 `Host` 校验冲突，容器必然 `403 unhealthy`
- **位置**：
  - [packaging/service/Dockerfile](../../../../../packaging/service/Dockerfile#L39-L40)
  - [bins/zen-agent-service/src/lib.rs](../../../../../bins/zen-agent-service/src/lib.rs#L302-L324)
  - [bins/zen-agent-service/src/team_auth.rs](../../../../../bins/zen-agent-service/src/team_auth.rs#L734-L760)
  - [crates/zen-agent-http/src/shared.rs](../../../../../crates/zen-agent-http/src/shared.rs#L7-L24)
- **证据**：`Dockerfile` 运行 `zen-team healthcheck`（未设 `ZEN_AGENT_HEALTHCHECK_HOST` 时发 `Host: 127.0.0.1:8089`）。而 `team_auth::http_authorize` 在放行 `/health/live` 之前无条件校验 `Host == auth.public_origin`（如 `zen.internal.example`），导致任何配置了真实 `public_origin` 的 Team 容器内健康检查永久返回 `403 Forbidden`。
- **修复建议**：对来自回环地址的 `GET /health/live` 放行 `127.0.0.1:<port>` Host，或让 `zen-team healthcheck --profile-dir` 自动从 `service.json` 读取 `public_origin` 作为 `Host` 头。

### [P0-7] E2-T1/T5（HEAD 回归）：安全进程闭环守卫 `v0200_m5_source_closure` 未入 CI 且在 `HEAD` 已被破坏
- **位置**：
  - [.github/workflows/ci.yml](../../../../../.github/workflows/ci.yml#L120-L134)
  - [scripts/fixtures/v0200-m5-process-allowlist.json](../../../../../scripts/fixtures/v0200-m5-process-allowlist.json#L1-L137)
  - [crates/zen-agent-adapters/src/sandbox/native_local.rs](../../../../../crates/zen-agent-adapters/src/sandbox/native_local.rs#L569)、[L617](../../../../../crates/zen-agent-adapters/src/sandbox/native_local.rs#L617)
  - [bins/zen-agent-cli/src/daemon.rs](../../../../../bins/zen-agent-cli/src/daemon.rs#L146)
- **证据**：`41fdc011` 同步维护了进程白名单 fixture，但 CI 从未跑 `--test v0200_m5_source_closure`。后续 `82d78196` 在 `native_local.rs` 和 `bins/zen-agent-cli/src/daemon.rs` 新增了多处 `Command::new`/`spawn`，均未登记白名单，导致该安全守卫测试在 `HEAD` 必然失败、进程审计闭环实质失效。
- **修复建议**：将 `--test v0200_m5_source_closure` 纳入 CI 必跑门禁，并评审登记 `native_local.rs` 与 `daemon.rs` 的受控进程启动点。

---

## 三、P1 重大缺陷清单

| 编号 | 模块 | 位置 | 问题描述与实证 | 修复建议 |
|---|---|---|---|---|
| **P1-1** | Gate #4 / E2-T2 | [implementation-plan.md](../../2026-11-24-monorepo-dual-edition-implementation-plan.md#L15) / [L179](../../2026-11-24-monorepo-dual-edition-implementation-plan.md#L179) | 阶段硬出口 #4 要求同环境记录 E2 前后 `zen-team`/`zen-personal` **冷编译耗时与二进制体积对照**；全仓无任何落盘记录，台账仅填写了 crate 数量。 | 在同环境对比 `5875da2f` 与修复后 `HEAD` 的冷编译耗时及 release 二进制体积，落盘 `docs/plans/v0.25.0/evidence/e2/`。 |
| **P1-2** | E2-T2 | [crates/zen-agent-adapters/Cargo.toml](../../../../../crates/zen-agent-adapters/Cargo.toml#L7-L50)、[bins/zen-team/Cargo.toml](../../../../../bins/zen-team/Cargo.toml#L7-L10)、[secret_backend.rs](../../../../../bins/zen-agent-service/src/secret_backend.rs#L10-L30) | 与 `DE03` 规划存在大面积缺口：`core-storage`/`headless-secrets`/`team-docker` 未拆；`channels` 与 `zen-agent-channel-composition` 全量泄漏至 `zen-personal`；`local-embeddings` 默认强制编入双版（43 crate）；Linux `zen-personal` 编入 54 个 `desktop-keyring` crate 却在 `secret_backend.rs` 硬编码禁用。 | 将 `channels`/`zen-agent-channel-composition`/`team-docker` 改为可选特性；对齐 `local-embeddings` 默认口径；Linux `zen-personal` 要么按 `DE01` 真接入 Keyring+回退，要么 Linux 侧关闭 `desktop-keyring`。 |
| **P1-3** | E2-T2 | [edition_dependency_boundaries.rs](../../../../../bins/zen-team/tests/edition_dependency_boundaries.rs#L13-L99) / [L253-L298](../../../../../bins/zen-team/tests/edition_dependency_boundaries.rs#L253-L298) | `WorkspaceGraph` 使用工作区级 `cargo metadata`（全局特性统一），无法拦截任何 feature-gated 依赖泄漏；测试 4 在 Linux 上未传 `--target` 断言 `windows-sys` 属于假阴性空转；缺少对 `zbus`、`personal-http`、`zen-personal` 反向排除 `team-http`/`channel-composition` 的断言。 | 改用 `cargo tree -p <edition> --edges normal,build -f "{p} [{f}]"` 精确锁死各包启用特性集合，Windows 依赖检查使用 `--target x86_64-pc-windows-msvc` 检查直接边。 |
| **P1-4** | E2-T3 (HEAD 回归) | [bins/zen-agent-service/tests/team_auth.rs](../../../../../bins/zen-agent-service/tests/team_auth.rs#L460-L481)、[team_sessions.rs](../../../../../bins/zen-agent-service/src/team_sessions.rs#L32) | `team_auth` 用 `include_str!("../../../crates/zen-agent-http/src/lib.rs")` 扫出 `/api/v1/sessions/:id/events` 并断言返回 `403`，但 `T-M2-7` 在 `TeamIngress` 挂载了同名 SSE 路由（UUID 解析失败返 `400`），破坏了该 CI 必跑测试。 | 将 `/api/v1/sessions/:id/events` 加入测试白名单（长期改由 `zen-agent-http` 导出显式路由清单替代 `include_str!`）。 |
| **P1-5** | E2-T3 | [grpc.rs](../../../../../bins/zen-agent-service/src/grpc.rs#L1386-L1416)、[team_auth.rs](../../../../../bins/zen-agent-service/src/team_auth.rs#L57-L68) / [L722-L730](../../../../../bins/zen-agent-service/src/team_auth.rs#L722-L730) | 特性关闭时静默降级违反 fail-closed：关闭 `edition-personal` 仍初始化整套 Mobile 服务却静默设 `personal_http_task = None`；关闭 `edition-team` 仍暴露 `team_auth::router` 却静默剥离 `rate_limiter` 并复制 3 个敏感协议常量。 | 遇到未启用的 edition 配置直接 `bail!`（fail-closed），随模块级 `#[cfg]` 彻底移除重复常量与无保护路由。 |
| **P1-6** | E2-T3 (HEAD 安全) | [crates/zen-agent-http/src/team.rs](../../../../../crates/zen-agent-http/src/team.rs#L142-L189)、[team_auth.rs](../../../../../bins/zen-agent-service/src/team_auth.rs#L722-L742) | `TeamRateLimiter` 满 4,096 键直接 `guard.clear()`（可被伪造头触发全站限流重置）；`X-Forwarded-For` 取首项可被客户端伪造绕过；限流置于 `validate_request_headers` 之前且 429 提前返回丢失 `CSP`/`nosniff`/`no-referrer` 响应头。 | 改用 LRU/最旧条目淘汰严禁 `clear()`；XFF 取最右可信单跳或仅信任配置代理头；将限流后移至 `validate_request_headers` 之后并统一走安全头出口。 |
| **P1-7** | E2-T4 | [edition_profiles.rs](../../../../../crates/zen-agent-core/src/edition_profiles.rs#L30-L83)、[local_profile.rs](../../../../../crates/zen-agent-core/src/local_profile.rs#L1658-L1672) | `edition_profiles.rs` 自身 fail-closed 缺口：Personal loader 放行 `auth: None`；Team loader 漏检 `bind_address` loopback 与 `public_origin` 缺失；空/截断的 `service.json` 被 `load_optional_json` 静默当作 `None` 吞掉。 | 严格校验 `auth.mode` 必填、Team loopback 与 `public_origin`，显式区分 `NotFound` 与空/损坏 JSON。 |
| **P1-8** | E2-T1 | [init_runtime.rs](../../../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs#L588-L664) / [L709](../../../../../crates/zen-agent-sandbox-protocol/src/init_runtime.rs#L709)、[session_worker.rs](../../../../../crates/zen-agent-adapters/src/bin/session_worker.rs#L41-L72) | `ProcessSession` 读块上限忽略 `limits.max_frame_bytes()` 且循环内每次分配 128 KiB；异常退出路径跳过 `-pgid` 进程组清扫；`terminate_process_tree` 未校验 `pgid > 1`；`session_worker` 的 `quiesce_process_group` 在 `SIGKILL` 后遇 `waitpid == 0` 即 `break` 遗漏回收。 | 对齐 `OneShot` 帧上限与循环外复用缓冲；统一异常退出清扫与 `pgid > 1` 守卫；复用 `init_runtime::quiesce_workload_tree`。 |
| **P1-9** | E2-T5 | [build-zen-team.sh](../../../../../packaging/editions/build-zen-team.sh#L68)、[build-zen-personal.sh](../../../../../packaging/editions/build-zen-personal.sh#L69-L76) | `build-zen-team.sh` 构建 `zen-agent-session-worker` 未传 `--no-default-features --features core-runtime`，重新拉入 `desktop-keyring`/`windows-platform`；`build-zen-personal.sh` 硬编码无 `.exe` 后缀导致 Windows 必败。 | Team 脚本补 `--no-default-features --features core-runtime`；Personal 脚本按 `uname -s` 自动追加 `.exe`。 |
| **P1-10** | E2-T5 | [.dockerignore](../../../../../.dockerignore#L11-L18)、[build-release-bundle.py](../../../../../packaging/personal/build-release-bundle.py#L77-L80)、[.github/workflows/ci.yml](../../../../../.github/workflows/ci.yml#L166-L185) | `.dockerignore` 漏写 `packaging/*` 意外放行整个 `packaging/`（若按意图收紧将编挂 3 个生产 `include_*!` 资产）；`build-release-bundle.py` 的 `--version`/`--arch` 缺字符白名单存在 `shutil.rmtree` 越界删除风险；CI 缺 `zen-agent-service`/`adapters`/`--no-default-features` 单特性编译、`zen-agent-acp` 冒烟测试及 `packaging/team/*.sh` 的 `bash -n`。 | 显式白名单化 3 个 `packaging/` 编译资产；为 `version`/`arch` 加正则校验与路径父目录断言；补全 CI 单特性、ACP 冒烟与脚本检查。 |

---

## 四、P2 / P3 中轻度问题汇总

- **[P2-1] `zen-agent-sandbox-protocol` 职责膨胀**（[Cargo.toml](../../../../../crates/zen-agent-sandbox-protocol/Cargo.toml)）：将 909 行进程派生/Linux `libc` 运行时默认并入协议层，导致非容器组件无条件编译；建议拆分纯 `bundle`/ELF 模块与 `init-runtime` feature。
- **[P2-2] `v0200_m2_init_contract` 在 Linux glibc 下 3/14 失败**（[v0200_m2_init_contract.rs](../../../../../bins/zen-agent-sandbox-init/tests/v0200_m2_init_contract.rs#L350-L600)）：台账仅跑了 2 个源码守卫子用例，完整运行 3 个 `one_shot_*` 因动态链接 `current_exe()` 被静态 ELF 校验拒止而失败。
- **[P2-3] `zen-agent-http` 集成测试缺 `required-features = ["personal-http"]`**（[Cargo.toml](../../../../../crates/zen-agent-http/Cargo.toml#L1-L37)）：单特性执行 `cargo test -p zen-agent-http --no-default-features --features team-http`（不带 `--lib`）会编译失败。
- **[P2-4] `TeamApiError` 统一错误契约生产零采用**（[team.rs](../../../../../crates/zen-agent-http/src/team.rs#L22-L56)）：仅限流 429 与单测使用，生产 Team 路由仍各自返回裸 `{"error": code}`。
- **[P2-5] `edition_profiles.rs` 缺 FHS 布局构造器、`client.json` 加载器及负向单测**（[edition_profiles.rs](../../../../../crates/zen-agent-core/src/edition_profiles.rs#L16-L145)）：`DEFAULT_TEAM_DATA_DIR` 等常量未配套 `TeamProfileLayout`，单测仅 2 个用例，漏测 `feishu`/非法 `public_origin`/空文件。
- **[P2-6] 打包脚本与模板一致性缺陷**：
  - [init-personal-workspace.py](../../../../../packaging/personal/init-personal-workspace.py#L91-L135) 放行缺失 `auth`/非回环 `bind_address`，且未设 POSIX `0700`/`0600` 权限；
  - [init-team-node.sh](../../../../../packaging/team/init-team-node.sh#L121) 提示从公网验证 `/health/ready`，与同脚本生成的 Nginx 模板（`deny all`）矛盾；
  - [Dockerfile](../../../../../packaging/service/Dockerfile#L21) 写死开启 `local-embeddings` 且未说明 GID `65532` 边界；
  - [verify-live.sh](../../../../../packaging/team/verify-live.sh#L33) 对 `zen-agent-service` 仍传脆弱的 `--no-default-features`；
  - [build-release-bundle.py](../../../../../packaging/personal/build-release-bundle.py#L61-L128) 存在空循环死代码且 tar 归档未归一化 UID/GID 与 `0755` 权限。
- **[P3 集合]**：
  - `zen-agent-sandbox-protocol` 继承多余 workspace `tokio` 特性（`net`/`rt-multi-thread`/`test-util`）；
  - `quiescence_tests` 跨 `.await` 持有 `std::sync::MutexGuard`；
  - `zen-agent-app`/`adapters` 编译产生 22 条 dead_code/unused 警告；
  - `.github/workflows/ci.yml:252` `python3 ... || python ...` 会在单测失败时重跑掩盖失败；
  - `init-team-node.sh:74` `pipefail` 下管道存在潜在 `SIGPIPE`；
  - `packaging/team/README.md:28` 残留旧名 `zen-agent-service`，独立个人发行包内 `README.md` 存在仓库相对路径死链。

---

## 五、已验证的亮点（Verified Strengths）

1. **生产级 `crates/* → bins/*` 反向依赖已真实清零**：`cargo metadata` 与 `edition_dependency_boundaries` 实证 `zen-agent-adapters`/`app` 不再指向 `bins/zen-agent-sandbox-init`。
2. **`zen-team` 桌面 Keyring 依赖剥离真实生效**：`zen-team` 默认依赖树为 **516 crate**（较 `zen-agent-service` 的 **568 crate** 净减 52 个；`--no-default-features` 为 **473 crate** 净减 95 个），彻底排除 `keyring`/`zbus`/`secret-service` 与全部 TUI/CLI/ACP 依赖。
3. **双版 HTTP 特性传播链路干净**：实测 `cargo tree -i zen-agent-http` 确认 `zen-team` 仅激活 `[team-http]`、`zen-personal` 仅激活 `[personal-http]`；`zen_agent_http::shared::validate_request_headers` 已被两端真实复用。
4. **基础运维与协议安全设计扎实**：`zen-agent-sandbox-protocol` 协议帧编解码与 Linux subreaper 进程树收敛单测 10/10 全绿；`Dockerfile` 使用 digest 锁定基础镜像与非 root 运行用户，保留 `zen-agent-service -> zen-team` 过渡软链；`zen-agent-team.service` systemd 加固与 `render-team-config.py` 防注入渲染测试（16/16）质量良好。

---

## 六、三路子代理实测验证汇总

| 验证命令 | 退出码 | 实测结果 |
|---|---|---|
| `cargo test --locked -p zen-agent-sandbox-protocol` | `0` | PASS（unittests `3/3` + contract `7/7`） |
| `cargo test --locked -p zen-team --test edition_dependency_boundaries` | `0` | PASS（`4/4`，但存在 P1-3 盲区） |
| `cargo test --locked -p zen-agent-sandbox-init --test v0200_m2_init_contract` | `101` | **FAIL**（`11 passed; 3 failed`，Linux glibc 下 `one_shot_*` 失败） |
| `cargo check --locked -p zen-agent-adapters --no-default-features --features desktop-keyring` | `101` | **FAIL**（`E0432: unresolved import mcp_oauth_token_store`） |
| `cargo check --locked -p zen-agent-adapters`（`--no-default-features` / `core-runtime` / `protected-secrets` / `channels` / `local-embeddings`） | `0` | PASS（Linux 宿主通过；`core-runtime` Windows 侧存在 P0-3） |
| `cargo check --locked -p zen-agent-app --no-default-features` & `zen-agent-service`（`--no-default-features` / `edition-team` / `edition-personal`） | `0` | PASS |
| `cargo check/test --locked -p zen-agent-http --lib`（默认 / `--no-default-features` / `team-http` / `personal-http`） | `0` | PASS（`4/4` / `3/3` / `2/2`；但 `cargo tree` 证实依赖零裁剪） |
| `cargo test --locked -p zen-agent-core --lib edition_profiles` | `0` | PASS（`2/2`，但 `git grep` 证实零生产调用） |
| `python3 -B -m unittest discover -s packaging/personal/tests -v` | `0` | PASS（`5/5`） |
| `python3 -B -m unittest discover -s packaging/team/tests -v` | `0` | PASS（`16/16`） |
| `bash -n packaging/editions/build-zen-team.sh packaging/editions/build-zen-personal.sh packaging/team/init-team-node.sh` | `0` | PASS |
