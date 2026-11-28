# `zen-agent` Monorepo 共享内核与双发行版分阶段实施计划

**日期**：2026-11-24  
**主干基线**：`master` commit `112a6229`（tag `v0.25.0-m0-baseline`，已完成 M0 公共基线）  
**对应设计**：[Monorepo 共享内核与双发行版架构设计方案](../../architecture/v0.25/v0.25.0/2026-11-24-zen-agent-monorepo-dual-edition-design.md)  
**执行纪律**：TDD 优先、小步可回退提交、每阶段以真实构建与测试输出作为硬出口（禁止用编译通过替代行为验收）。

---

## 一、阶段总览与硬出口

| 阶段 | 参考周期 | 核心目标 | 阶段硬出口（Gate） |
|---|---|---|---|
| **Phase E1：双组装入口与边界门禁初始化** | 1–2 天 | 在 `master` 落地 `bins/zen-team` 与 `bins/zen-personal` 两个 fail-closed 组装入口、机械依赖红线测试、双发行版构建脚本、三层 CI 门禁与更新后的文档入口 | 1. `cargo check`/`clippy` 全 25 包 0 错误；<br>2. `zen-team` 拒绝 `LocalDevSingleUser`，`zen-personal` 拒绝 `TeamEnforced` 与 `[feishu]`（均有真实单测/集成测试）；<br>3. `cargo metadata` 依赖红线测试全绿（`zen-team` 零桌面依赖、轻量客户端零服务端依赖、双入口互不依赖）；<br>4. `.github/workflows/ci.yml` 三层门禁覆盖 Shared Core / `zen-team` / `zen-personal` 且本地全部实跑通过。 |
| **Phase E2：共享内核解耦与 Feature 物理隔离** | 1–2 周 | 消除 `crates → bins` 反向依赖；按 `edition-team` / `edition-personal` 拆分 `adapters`/`http`/`service` 的编译期 feature；拆分 `zen-agent-core` 配置加载器；切换 `Dockerfile`/`packaging/team` 到 `zen-team` 并建立 `packaging/personal/` | 1. `crates/*` 对 `bins/zen-agent-sandbox-init` 零反向依赖；<br>2. `zen-team` 生产构建关闭 `desktop-keyring` 与 `windows-sys`；<br>3. `zen-agent-http` 分离 `team-http` 与 `personal-http`；<br>4. 同环境记录 E2 前后 `zen-team` 与 `zen-personal` 冷编译耗时与二进制体积对照；<br>5. Docker 上下文校验与 `packaging/team/tests/`、`packaging/personal/` 脚本全绿。 |
| **Phase E3：双轨道并行演进（Track T + Track P）** | 持续迭代 | **Track T（`zen-team` M2）** 落齐 5–30 人并发、安全加固、团队记忆/ZenKB/多模型、单进程可选飞书与现代 Team Web；**Track P（`zen-personal` P1/P2）** 落齐无 Docker 原生本地执行器、`zen` 自动拉起本地 `zen-personal` 服务，以及共享内核执行力升级（只读并行、Plan Mode、拦截型 Hook） | 两条轨道各自按子里程碑独立签收，每次合入 `master` 必须通过三层 CI 门禁，确保共享内核演进对双版零回归。 |

---

## 二、Phase E1 详细任务清单（审批通过后立即执行）

### `E1-T1`：抽提 `zen-agent-service` 共享宿主启动与健康检查辅助接口

- **目标**：消除 `zen-team`、`zen-personal` 与兼容入口 `zen-agent-service` 之间的重复样板代码，不改变现有 `zen-agent-service` 任何外部 CLI 行为。
- **涉及文件**：
  - 修改：[bins/zen-agent-service/src/lib.rs](../../../bins/zen-agent-service/src/lib.rs)
  - 修改：[bins/zen-agent-service/src/main.rs](../../../bins/zen-agent-service/src/main.rs)
- **实施要点**：
  1. 将 `main.rs` 中的 `run_healthcheck(address, path, host)` 提升为 `pub async fn run_healthcheck(...) -> Result<()>` 放到 `lib.rs`，供 `zen-agent-service`、`zen-team`、`zen-personal` 复用。
  2. 提供 `pub fn run_on_service_thread<F, T>(thread_name: &str, f: F) -> T`（封装默认显式 16 MiB 线程栈设置，便于 Windows 个人版和调试构型稳定运行）。
  3. 保持 `bins/zen-agent-service/src/main.rs` 全量既有子命令与 `stack-probe` 行为 100% 兼容。
- **验证命令**：
  - `cargo test --locked -p zen-agent-service --lib logging`
  - `cargo test --locked -p zen-agent-service --lib team_web`

---

### `E1-T2`：新建 `bins/zen-team` 服务器小团队版组装入口（Fail-Closed）

- **目标**：建立服务器小团队版唯一主入口 `zen-team`，编译期仅依赖服务端栈，运行期 fail-closed 强制 `AuthMode::TeamEnforced`。
- **涉及文件**：
  - 新增：`bins/zen-team/Cargo.toml`
  - 新增：`bins/zen-team/src/lib.rs`
  - 新增：`bins/zen-team/src/main.rs`
  - 新增：`bins/zen-team/tests/team_edition_contract.rs`
  - 修改：[Cargo.toml](../../../Cargo.toml)（将 `"bins/zen-team"` 加入 `[workspace].members`）
- **实施要点**：
  1. `bins/zen-team/Cargo.toml` 仅声明服务端依赖：`zen-agent-service`、`anyhow`、`clap`、`serde_json`、`tokio`（严禁引入任何 `cli`/`tui`/`client`/`acp`/`presentation` 依赖）。
  2. 在 `bins/zen-team/src/lib.rs` 实现 `pub fn validate_team_serve_config(config: &ResolvedServiceConfig) -> Result<()>`：
     - 调用 `zen_agent_service::team_auth::team_mode(config)?`；
     - 若返回 `false`（即 `AuthMode::LocalDevSingleUser`），直接返回明确错误：`"zen-team requires auth.mode = team_enforced; use zen-personal for local single-user mode"`。
  3. `bins/zen-team/src/main.rs` 仅暴露团队服务端命令：
     - `serve`（先执行 `validate_team_serve_config(&config)?`，再调用 `zen_agent_service::run_with_config(config)`）
     - `team-admin`
     - `check-team-deployment`
     - `check-team-open-gate`
     - `repository-credential`
     - `healthcheck`
  4. `bins/zen-team/tests/team_edition_contract.rs` 编写行为测试：
     - `validate_team_serve_config` 拒绝 `LocalDevSingleUser`、拒绝缺失 `auth`、接受 `TeamEnforced`；
     - 通过 `Command::new(env!("CARGO_BIN_EXE_zen-team"))` 验证 `--help` 包含全部 6 个团队命令，且调用 `init-profile` / `approve-readonly-http-mcp` / `confirm-remote-stop` 返回非零退出码。
- **验证命令**：
  - `cargo test --locked -p zen-team`

---

### `E1-T3`：新建 `bins/zen-personal` 个人单机版组装入口（Fail-Closed）

- **目标**：建立个人单机版守护进程与本地配置组装入口 `zen-personal`，运行期 fail-closed 强制 `AuthMode::LocalDevSingleUser`。
- **涉及文件**：
  - 新增：`bins/zen-personal/Cargo.toml`
  - 新增：`bins/zen-personal/src/lib.rs`
  - 新增：`bins/zen-personal/src/main.rs`
  - 新增：`bins/zen-personal/tests/personal_edition_contract.rs`
  - 修改：[Cargo.toml](../../../Cargo.toml)（将 `"bins/zen-personal"` 加入 `[workspace].members`）
- **实施要点**：
  1. `bins/zen-personal/Cargo.toml` 声明：`zen-agent-service`、`anyhow`、`clap`、`tokio`（与 `zen-team` 互不依赖；不引入 `zen-agent-cli`/`tui` 以保持与轻量 `zen` 客户端分离）。
  2. 在 `bins/zen-personal/src/lib.rs` 实现 `pub fn validate_personal_serve_config(config: &ResolvedServiceConfig) -> Result<()>`：
     - 调用 `zen_agent_service::team_auth::team_mode(config)?`；
     - 若返回 `true`（即 `AuthMode::TeamEnforced`），直接返回明确错误：`"zen-personal only supports auth.mode = local_dev_single_user; use zen-team for multi-user team server mode"`；
     - 若配置了 `feishu.is_some()`，直接拒绝并提示 `zen-team`。
  3. `bins/zen-personal/src/main.rs` 仅暴露个人本地命令：
     - `serve`（先执行 `validate_personal_serve_config(&config)?`，再调用 `zen_agent_service::run_with_config(config)`）
     - `init-profile`
     - `approve-readonly-http-mcp`
     - `confirm-remote-stop`
     - `healthcheck`
  4. `bins/zen-personal/tests/personal_edition_contract.rs` 编写行为测试：
     - `validate_personal_serve_config` 接受 `LocalDevSingleUser`、拒绝 `TeamEnforced`、拒绝缺失 `auth`；
     - 通过 `Command::new(env!("CARGO_BIN_EXE_zen-personal"))` 验证 `--help` 包含全部 5 个个人本地命令，且调用 `team-admin` / `check-team-deployment` / `check-team-open-gate` / `repository-credential` 返回非零退出码；
     - 在临时目录执行 `zen-personal init-profile --root-dir <tmp>` 验证成功生成 `.zen-agent/` 本地 profile 布局。
- **验证命令**：
  - `cargo test --locked -p zen-personal`

---

### `E1-T4`：机械化双发行版依赖红线守卫（`cargo metadata`）

- **目标**：用自动化测试将设计方案 `DE02` 的依赖隔离红线锁死，防止后续任意提交无意引入跨发行版依赖污染。
- **涉及文件**：
  - 新增：`bins/zen-team/tests/edition_dependency_boundaries.rs`
  - 检查：[crates/zen-agent-app/tests/business_crate_boundaries.rs](../../../crates/zen-agent-app/tests/business_crate_boundaries.rs)（确保已有业务内核边界测试继续全绿）
- **实施要点**：
  1. 运行 `cargo metadata --locked --format-version 1` 解析完整传递依赖图（仅追踪普通构建依赖，不含 `dev-dependencies`）：
     - 断言 `zen-team` 传递依赖中不含：`zen-personal`、`zen-agent-cli`、`zen-agent-tui`、`zen-agent-tui-app`、`zen-agent-presentation`、`zen-agent-acp`、`zen-agent-client`、`ratatui`、`crossterm`、`syntect`、`pulldown-cmark`、`portable-pty`、`agent-client-protocol`。
     - 断言 `zen-personal` 传递依赖中不含：`zen-team`、`zen-agent-cli`、`zen-agent-tui`、`zen-agent-acp`。
     - 断言轻量个人客户端（`zen-agent-cli`、`zen-agent-tui`、`zen-agent-acp`、`zen-agent-client`）传递依赖中不含：`zen-team`、`zen-personal`、`zen-agent-service`、`zen-agent-app`、`zen-agent-adapters`。
  2. 同步更新 `Cargo.lock` 并确认 `cargo check --locked --workspace --lib --bins` 通过。
- **验证命令**：
  - `cargo test --locked -p zen-team --test edition_dependency_boundaries`
  - `cargo test --locked -p zen-agent-app --test business_crate_boundaries`

---

### `E1-T5`：双发行版构建脚本、三层 CI 门禁与根文档同步

- **目标**：让双发行版的构建命令、CI 守护和仓库文档一步到位对齐，形成可交付的 Phase E1 出口。
- **涉及文件**：
  - 新增：`packaging/editions/README.md`（说明 `zen-team` 与 `zen-personal` 发行包构成与构建命令）
  - 新增：`packaging/editions/build-zen-team.sh`（Linux 服务端发行版构建脚本，支持 `--profile dev|release`）
  - 新增：`packaging/editions/build-zen-personal.sh`（个人单机发行版构建脚本，支持 `--profile dev|release`）
  - 修改：[.github/workflows/ci.yml](../../../.github/workflows/ci.yml)（增加 `zen-team` 契约+依赖红线测试、`zen-personal` 契约测试、个人轻量客户端 `zen-agent-client` / `zen-agent-cli` 校验步骤）
  - 修改：[README.md](../../../README.md)（清晰呈现单主干 Monorepo 下的 `zen-team` 与 `zen-personal` 双发行版定位、快速构建命令与文档入口）
- **验证命令**：
  - `rustfmt --edition 2021 --config skip_children=true --check <all changed .rs>`
  - `cargo check --locked --workspace --lib --bins`
  - `cargo clippy --locked --workspace --lib --bins --no-deps`
  - `cargo test --locked -p zen-team -p zen-personal`
  - `cargo test --locked -p zen-agent-app --test business_crate_boundaries`
  - `node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs`
  - `python3 -m unittest discover -s packaging/team/tests -v`
  - `bash -n packaging/editions/build-zen-team.sh packaging/editions/build-zen-personal.sh`

---

## 三、Phase E2 任务概览（共享内核物理隔离，待 E1 出口通过后展开细化）

| 任务 ID | 对应决策 | 交付范围 | 核心验收指标 |
|---|---|---|---|
| **E2-T1** | `DE02` | 将 `bins/zen-agent-sandbox-init/src/lib.rs` 中共享协议常量与 ELF 校验迁入 `crates/zen-agent-sandbox-protocol`，彻底消除 `crates/* → bins/zen-agent-sandbox-init` 反向依赖 | `edition_dependency_boundaries` 新增「`crates/*` 零依赖 `bins/*`」断言通过 |
| **E2-T2** | `DE03` | 拆分 `zen-agent-adapters` 与 `zen-agent-service` 的编译期 edition feature（`edition-team` / `edition-personal`、`desktop-keyring` / `headless-secrets` / `team-docker`），令 `zen-team` 默认不编译桌面 `keyring` 与 `windows-sys` | `cargo metadata` 验证 `zen-team` 默认特性不含 `keyring`/`windows-sys`；记录 E2 前后冷编译耗时与体积对照 |
| **E2-T3** | `DE03` | 将 `zen-agent-http` 拆分为 `team-http`（承接 Team Web/API/SSE 中间件与统一错误码）与 `personal-http`（保留个人 Mobile OIDC 路由）两个可独立启用模块 | `zen-team` 仅编入 `team-http`，`zen-personal` 仅编入 `personal-http`，双方路由与鉴权测试全绿 |
| **E2-T4** | `DE04` | 将 `zen-agent-core` 配置加载拆为 `shared` + `team_profile`（FHS）+ `personal_profile`（`.zen-agent/`）清晰分层，禁止 Team 模式静默回退工作区本地目录 | 双端配置单测全绿，`check-team-deployment` 与 `zen-personal init-profile` 行为一致 |
| **E2-T5** | `DE05` | 更新 `packaging/service/Dockerfile`、`packaging/team/zen-agent-team.service` 及文档主入口切换为 `zen-team`（过渡期保留兼容软链或别名）；新增 `packaging/personal/` 个人跨平台打包模板与校验脚本 | Docker 构建上下文校验、`packaging/team/tests/` 与 `packaging/personal/` 校验全绿 |

---

## 四、Phase E3 双轨道并行演进清单（待 E2 出口通过后推进）

### 轨道 T：`zen-team`（服务器小团队版，完整承接原 v0.25.0 M2）

- **`T-M2-1`（`LD07`）**：SQLite WAL 读写分离（`1 writer` `synchronous=NORMAL` + `4–8 readers`）、真流式文件下载 + 撤权广播、消除 N+1 与 100ms 轮询（★ WAL 读写池沉淀在共享 `adapters`，两版受益）。
- **`T-M2-2`（`LD07`）**：全局容器槽位与资源限制全面配置化、满载幂等准入零孤儿记录、Team `SIGTERM` 优雅停机（20–30s 排空）与重启残留任务收敛。
- **`T-M2-3`（`LD08`）**：容器 `docker rm -f`、`session_worker` `PR_SET_CHILD_SUBREAPER` + `-pgid` 强清扫、Axum + Nginx 双层限流、公网屏蔽 `/health/*`、`Caddyfile.template`。
- **`T-M2-4`（`LD08`）**：Stdio MCP 后台驱逐与 `Frame::Exit` 对齐、HTTP/SSE MCP 按 `(user_id, session_id, server_id)` 隔离与出站私网/IMDS（`169.254.0.0/16`、`100.64.0.0/10`）防护。
- **`T-M2-5`（`LD09`）**：修复 ZenKB per-session 前缀校验、跨会话历史同 `owner_id` 放行、记忆沉淀归属与 `owner_id` 分区语义检索、`stewardship`/`scheduler` 成员隔离。
- **`T-M2-6`（`LD09`）**：多模型 Profile 路由、LLM 错误退还预占配额、只读工具并行化与 `Queued` 委托子任务执行消费者（★ 核心执行力升级落在共享 `app`，两版受益）、角色/项目/单设备治理 API。
- **`T-M2-7`（`LD10`）**：后端 SSE 流式接口 + 取消接口、零构建单二进制内嵌 Team Web 工作台（`bins/zen-agent-service/assets/team/app.js`，已确认不引入 Vite/Preact/TS 前端构建链以保持零 Node 运行时依赖）与保持 `zen-agent-channeld` 独立飞书回调进程（已确认保持独立进程架构，暂不合并归档）。

### 轨道 P：`zen-personal`（个人单机版，补齐核心本地体验）

- **`P-M1-1`**：无 Docker 本地原生受控执行器（Linux/Windows Native 受限执行器，告别无 Docker 本机无法执行 shell 工具的卡点，保留风险分级与审批门禁）。
- **`P-M1-2`**：`zen` CLI/TUI 自动探测并按需拉起/管理本地 `zen-personal serve`（支持健康等待与优雅退出），实现个人单机“一条命令开箱即用”。
- **`P-M1-3`**：共享内核核心体验升级接入个人端——只读工具并行化、Plan Mode、可阻断/改写的拦截型 Hook 与个人多模型 Profile 快捷切换（通过共享 `zen-agent-app` 与 `zen-team` 共建复用）。
- **`P-M1-4`**：完善 Windows / Linux / macOS 跨平台 CI 冒烟测试与 `packaging/personal/` 发行包自动化构建。

---

## 五、执行记录台账（Phase E1 执行期回填）

| 任务 ID | 实际 commit | 验证命令 | 实测结果 | 备注 |
|---|---|---|---|---|
| `E1-T1` | `5875da2f` | `cargo test --locked -p zen-agent-service --lib logging`、`--lib team_web` | PASS（2/2 + 2/2） | `run_on_service_thread` / `run_healthcheck` / `DEFAULT_SERVICE_STACK_BYTES` 已提升至 `zen-agent-service` lib |
| `E1-T2` | `5875da2f` | `cargo test --locked -p zen-team --test team_edition_contract` | PASS（3/3） | `bins/zen-team` 强制 `team_enforced`，CLI 与实测二进制拒绝 `local_dev_single_user` 及个人子命令 |
| `E1-T3` | `5875da2f` | `cargo test --locked -p zen-personal --test personal_edition_contract` | PASS（3/3） | `bins/zen-personal` 强制 `local_dev_single_user`，实测 `init-profile` 与拒绝 `team_enforced`/团队子命令 |
| `E1-T4` | `5875da2f` | `cargo test --locked -p zen-team --test edition_dependency_boundaries`、`cargo test --locked -p zen-agent-app --test business_crate_boundaries` | PASS（2/2 + 4/4） | `cargo metadata --locked` 实测 `zen-team` 零桌面/客户端生产依赖、轻量客户端零服务端依赖、双入口互不依赖 |
| `E1-T5` | `5875da2f` | `rustfmt --check`、`cargo check --locked --workspace --lib --bins`、`cargo clippy --locked --workspace --lib --bins --no-deps`、`cargo test --locked -p zen-agent-client --lib`、`bash -n packaging/editions/build-*.sh`、`node --test`、`packaging/team/tests/` | PASS（全 25 包 0 错误，client lib 51/51、JS 11/11、Python 15/15） | 新增 `packaging/editions/`、更新 `.github/workflows/ci.yml` 三层门禁与根 `README.md` |
| `E2-T1` | `41fdc011` | `cargo test --locked -p zen-agent-sandbox-protocol`、`v0200_m2_init_contract` 源码守卫、`v0200_m5_source_closure`、`edition_dependency_boundaries` | PASS（3/3 + 7/7 + 2/2 + 1/1 + 4/4） | `init_runtime.rs` 迁入 `zen-agent-sandbox-protocol`，`crates/* → bins/*` 反向依赖清零并机检锁死 |
| `E2-T2` | `41fdc011` + P0/P1 修复 | `cargo tree --locked -p zen-team`、`cargo test --locked -p zen-team -p zen-personal`、同环境 release 冷编译与体积实测 | PASS（详见 [E2 Gate #4 基准报告](evidence/e2/e2-compile-and-size-benchmark.md)：`zen-team` 572→514 crate、冷编译 2219.34s→1732.15s `-22.0%`、stripped 65.73→58.08 MiB `-11.6%`；`--no-default-features` 471 crate / 54.92 MiB `-16.4%`；`zen-personal` 572→568 crate、冷编译 2099.63s→1906.61s `-9.2%`） | `zen-agent-adapters`/`app`/`http`/`service` 物理隔离与单特性组合全通，`zen-team` 零 `keyring`/`zbus`/`secret-service`/`windows-sys`，`zen-personal` 零 `zen-agent-channel-composition` 与 Team HTTP/Web 模块 |
| `E2-T3` | `41fdc011` | `cargo check --locked -p zen-agent-http --no-default-features --features team-http`、`--features personal-http`、`cargo test --locked -p zen-agent-http --lib` | PASS（3/3） | `zen-agent-http` 拆分为 `shared` + `team`（`team-http`）+ `personal`（`personal-http`），`zen-team` 不再编入个人 Mobile 路由 |
| `E2-T4` | `41fdc011` | `cargo test --locked -p zen-agent-core --lib edition_profiles` | PASS（2/2） | 新增 `team_profile`（FHS、缺失 `service.json` 不回退）与 `personal_profile`（`.zen-agent/`、拒绝 `team_enforced`/飞书） |
| `E2-T5` | `41fdc011` | `packaging/personal/tests/`、`packaging/team/tests/`、`rustfmt --check`、`cargo check --workspace`、`cargo clippy --workspace` | PASS（3/3 + 15/15 + 全 25 包 0 错误） | `Dockerfile`、`zen-agent-team.service`、`init-team-node.sh`、`packaging/team/README.md` 切至 `zen-team`（容器保留 `zen-agent-service` 软链）；新增 `packaging/personal/` 与 CI 覆盖 |
| `T-M2-1` | `7c53b046` | `sqlite_dual_pool_concurrency_smoke`、`governance_routes_preserve_scope_atomicity_and_revoke_download_batches`、`team_auth`、`team_deployment_preflight`、`team_governance` | PASS（3/3 + 1/1 + 15/15 + 3/3 + 3/3） | WAL 读写双连接池（1 writer `synchronous=NORMAL` + 6 readers）、64 KiB 恒定内存真流式下载 + 撤权广播/5s TTL 复验、`list_sessions` 批量汇总消 N+1、`GET /workspaces` 读路径去写锁、进程内事件广播总线替代 100ms 轮询 |
| `T-M2-2` | `416469e3` | `team_capacity_and_recovery_smoke`、`cargo check --locked -p zen-team` | PASS（3/3 + `zen-team` 0 错误） | `sandbox.max_global_sessions` 与容器 CPU/内存/PID/tmpfs 全面配置化、`freeze_session_inputs` 原子检容零孤儿记录、`session.container_capacity` 返回 `429` + `Retry-After`、Team `SIGTERM` 即刻 `/health/ready=503` + 25s 优雅排空与重启残留 `EXECUTING`/`WAITING_TOOL` 收敛 |
| `T-M2-3` | `7f692fb8` | `cargo test --locked -p zen-agent-http --lib`、`test_init_team_node.py`、`cargo check --locked -p zen-agent-adapters --bin zen-agent-session-worker`、`cargo check --locked -p zen-team -p zen-personal` | PASS（4/4 + 8/8 + 全目标 0 错误） | `DockerSessionContainers::stop` 追加 `docker rm -f`、`session_worker` 启用 `PR_SET_CHILD_SUBREAPER` + `-pgid` 强清扫、Axum `TeamRateLimiter` + Nginx `limit_req_zone` 双层限流、公网屏蔽 `/health/*`、新增 `packaging/team/Caddyfile.template` |
| `T-M2-4` | `e1e93a39` | `cargo test --locked -p zen-agent-adapters --test mcp_multi_user_and_ssrf_smoke --test mcp_sse_smoke`、`cargo check --locked -p zen-team -p zen-personal` | PASS（3/3 + 7/7 + 双版 0 错误） | Stdio MCP `Frame::Terminate → Frame::Exit` 协议对齐与 80 槽后台周期驱逐；HTTP/SSE MCP 按 `(user_id, session_id, server_id)` 会话隔离与 SSE 单请求超时/取消不伤全局流；新增 `McpOutboundPolicy` + DNS Pinning 阻断云 IMDS（`169.254.0.0/16`、`100.64.0.0/10`）、私网及 Team 环回 SSRF |
| `T-M2-5` | `7c868d91` | `cargo test --locked -p zen-agent-adapters --lib knowledge::zenkb::tests`、`--test team_isolation_m2_5_smoke`、`cargo check --locked -p zen-team -p zen-personal` | PASS（1/1 + 3/3 + 双版 0 错误） | 修复 ZenKB per-session 目录前缀校验与越权拒止；跨会话历史检索放行 Team `RemoteHttp`/`RemoteSse` 同 `owner_id` 兄弟会话；自动记忆沉淀/归档按 `sessions`/`runtime_events`/`team_workspaces` 归属真实 Team `owner_id`；`claim_scheduled_automation_runs` 过滤禁用成员、禁用项目及已归档 Workspace |
| `T-M2-6` | `95bc3b1b` | `cargo test --locked -p zen-agent-adapters --test team_governance_and_tokens_m2_6_smoke`、`cargo check --locked -p zen-team -p zen-personal` | PASS（2/2 + 双版 0 错误） | `SwitchableChatModel` + `ModelRouteScope` 会话/项目/Profile 隔离路由；更准确 token 估算与上游 429/5xx/超时退还预占配额；新增 `GET /api/v1/team/usage`、`PATCH /api/v1/team/users/:id`（含 `org_role` 最后一名管理员防降权）、`PATCH /api/v1/team/projects/:id`、单设备令牌列表与精准吊销 API；共享内核新增只读工具并行批处理与 `Queued` 委托子任务消费者；`team-risk-policy.toml` 默认开启 `workspace.publish_document` Maintainer 审批 |
| `T-M2-7` | `1389c311` | `node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs`、`cargo test --locked -p zen-agent-service --lib team_web`、`cargo check --locked -p zen-team -p zen-personal` | PASS（11/11 + 2/2 + 双版 0 错误） | 新增 `GET /api/v1/sessions/:id/events` SSE 实时事件流（接入进程内事件与撤权广播）、`POST /api/v1/sessions/:id/cancel` 取消端点、`submit_prompt` 可选 `async_mode`、消息与待办审批分页；修复飞书回调 `encrypt_key` fail-closed 与常量时间签名校验；升级单二进制内嵌 Team Web（安全 DOM Markdown 渲染、可折叠工具卡、SSE 订阅与断线回退、停止生成、拖拽上传、真实错误码映射及完整成员/角色/项目/用量/单设备令牌管理） |
| `P-M1-1` | `82d78196` | `cargo test --locked -p zen-agent-adapters --test native_local_sandbox_p_m1_1_smoke` | PASS（1/1） | 新增跨平台无 Docker 本地原生受控沙箱 `NativeLocalSandboxRuntime`（工作区边界 + 符号链接逃逸拦截 + TOCTOU 资源身份复验 + 环境变量清空防密钥泄露 + Linux `setpgid`/`PR_SET_NO_NEW_PRIVS`/`RLIMIT` 与进程组超时强杀）；接入 `opaque_shell_admission` 与个人模式 `runtime_builder`（`team_enforced` 保持 Docker fail-closed）；`zen-personal init-profile` 默认生成受控原生沙箱与监督审批配置 |
| `P-M1-2` | `82d78196` | `cargo test --locked -p zen-agent-cli --test personal_daemon_auto_launch_p_m1_2_smoke` | PASS（3/3） | `bins/zen-agent-cli/src/daemon.rs` 实现本地回环自动探测、并发启动锁、按需初始化 `.zen-agent/` 并拉起 `zen-personal serve`、就绪等待与异常退出 stderr 诊断透传，以及隐藏子命令 `zen daemon status|start|stop`；远端 `--endpoint` 绝不触发本地拉起 |
| `P-M1-3` | `82d78196` | `cargo test --locked -p zen-agent-app --test plan_mode_hooks_and_parallel_readonly_p_m1_3_smoke`、`personal_daemon_auto_launch_p_m1_2_smoke` | PASS（2/2 + 3/3） | 共享内核 `zen-agent-app` 落齐只读工具并行预取批处理 + 严格单调顺序记账、`PlanModeRegistry` + `PlanModeGuardInterceptor` 只读计划模式、可阻断/可改写 `PreToolUse` / `PostToolUse` `ToolHookChain`（`zen-personal` 与 `zen-team` 共享），以及 `zen chat --plain` `/model` 与 `/profile` 快捷切换 |
| `P-M1-4` | `82d78196` | `python3 -B -m unittest discover -s packaging/personal/tests -v`、`bash -n packaging/editions/build-*.sh`、`cargo check --locked -p zen-team -p zen-personal` | PASS（5/5 + 脚本校验 + 双版 0 错误） | 同步更新 `packaging/personal/init-personal-workspace.py` 与 `README.md`，新增跨平台发行包打包脚本 `packaging/personal/build-release-bundle.py`（支持 Linux/macOS `.tar.gz` 与 Windows `.zip`、`manifest.json`、`SHA256SUMS.txt` 并剔除 `zen-team`），在 `.github/workflows/ci.yml` 补齐 Track T/P 冒烟与 `ubuntu-24.04`/`macos-14`/`windows-2022` 个人版跨平台矩阵门禁 |
| `E3-Wave1` | `4242d4c8` | 四路独立审评整改 Wave 1 核心安全与崩溃阻断测试套件 + `cargo check --workspace` | PASS（全项通过） | 修复 Docker inspect 限额一致性、`session_worker` 清扫 fail-closed、MCP `.no_proxy()`、禁用项目触发器、飞书加密回调预验签与常量时间比较、`/cancel` 协同取消、`edition_profiles` 安全校验恢复、原生沙箱诚实声明/防死锁/Job Object、以及 `daemon.rs` OS 文件锁与进程指纹核验 |
| `E3-Wave2` | `399ebe25` | `cargo check --workspace`、`local_profile_smoke`、`business_crate_boundaries`、`plan_mode_hooks_and_parallel_readonly_p_m1_3_smoke`、`team_web_behavior.test.cjs`、adapters 核心 6 套件 | PASS（51/51 + 全工作区 0 错误） | 补齐 Team 历史多租户授权、User 级记忆去重与 owner 查询隔离、`SwitchableChatModel` 启动注册与未知 Profile fail-closed、委派子任务原子 CAS 认领与后台消费循环、Plan Mode 配置/HTTP 端点与 Hook 闭环、真实只读工具白名单与预算/取消门禁、SQLite 读池迁移与零孤儿回滚、SSE 吊销/并发优雅停机、Token 精确退费与 CLI 端点防护 |
| `E3-Wave3` | 本次提交 | `python3 -B -m unittest discover -s packaging/personal/tests -v`、`packaging/team/tests`、`mcp_multi_user_and_ssrf_smoke`、`native_local_sandbox_p_m1_1_smoke`、`sqlite_dual_pool_concurrency_smoke`、`cargo check --locked --workspace --lib --bins` | PASS | 补全 `.github/workflows/ci.yml` 漏网用例（`mcp_sse_smoke`/`knowledge::zenkb::tests`/`v0200_m2_init_contract`）与 Windows Python 探测；`init-personal-workspace.py` 对齐字面回环 IP 与非零端口、`build-release-bundle.py` 未知 OS fail-closed；Nginx 认证限流调至 `30r/m` 兼容设备 5s 轮询并补齐 Caddyfile 边缘限流说明；强化 `native_local.rs` 真实字节 SHA-256 TOCTOU/Windows 环境/macOS 披露、`daemon.rs` Windows 标志、`mcp_ssrf.rs` IPv6 过渡协议与 IMDS 不可豁免、`stewardship_store.rs` `governance_stop_required` 过滤与 WAL 真实断言；正式确立 E3 口径（保留零构建 `app.js` 与独立 `zen-agent-channeld`） |
