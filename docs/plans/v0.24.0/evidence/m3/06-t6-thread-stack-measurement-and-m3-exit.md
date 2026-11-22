# M3-T6 线程栈实进程测量、条件优化与 M3 阶段出口审查

- 对应任务：`M3-T6`（`M3-T6.1`：`9d68fceb`、`M3-T6.2`，RD09）及 M3 阶段硬出口核对
- 分支：`master`
- 目标目录：`target/v024-m1/win10-x64-rust1991/default`
- 实测平台：Windows 10 x64（`rustc 1.99.1`）；**Linux x64/aarch64 尚未实机运行，明确记录为平台缺口**
- 口径区分：
  - **Windows PE 主线程默认栈**：1 MiB（由链接器 PE 头决定，本次未移除外层工作线程包装，故 `default` 对应新线程默认栈而非主线程栈）。
  - **Rust `std::thread::Builder` / Tokio 未显式配置 `.stack_size()` 的默认栈 (`default`)**：在 Windows 10 x64 上经 `GetCurrentThreadStackLimits` 实测为 `2,097,152` 字节（2 MiB，即 Rust `DEFAULT_MIN_STACK_SIZE`）。
  - **已验证尺寸 / 失败区间**：通过子进程真实执行与 Windows `GetCurrentThreadStackLimits`（`high - low`）逐一核对每条路径的候选保留栈大小及 `STATUS_STACK_OVERFLOW`（`-1073741571` / `0xc00000fd`）退出码；**本测试未对栈高水位进行逐帧插桩采样，因此不虚报精确字节级峰值**。

---

## 1. M3-T6.1：5 处 16 MiB 线程栈实进程测量基线（优化前，提交 `9d68fceb`）

### 1.1 非默认探测门控与正常构建隔离

- 在 [bins/zen-agent-cli/Cargo.toml](../../../../bins/zen-agent-cli/Cargo.toml) 与 [bins/zen-agent-service/Cargo.toml](../../../../bins/zen-agent-service/Cargo.toml) 分别增加非默认特性 `stack-probe = []`（零新增 crate 依赖）。
- 正常构建（不启用 `stack-probe`）完全不读取 `ZEN_STACK_PROBE_PATH` / `ZEN_STACK_PROBE_BYTES`，不输出任何 `ZEN_STACK_PROBE` 握手行，保持 16 MiB 显式配置。
- `stack-probe` 构建强制校验 `ZEN_STACK_PROBE_PATH` / `ZEN_STACK_PROBE_BYTES` 必须成对且合法（非法路径或 `0` 字节立即返回非零退出码），并通过 Windows `GetCurrentThreadStackLimits` 在目标线程内输出 `ZEN_STACK_PROBE path=... requested=... thread_id=... thread_name=... native_stack_bytes=... status=...`。
- CLI 4 处设置均独立覆盖并确认命中：
  - `cli-parser`（`zen-cli-parser` 线程，覆盖 `--help`、子命令 help、长嵌套命令、配置错误、缺参等 7 组真实输入）
  - `cli-completions`（`zen-cli-completions` 线程，真实生成完整 `bash` `896,945 B` / `powershell` `368,631 B` / `zsh` `554,610 B` 补全脚本）
  - `cli-runtime`（`zen-cli-runtime` 线程，进入完整 Tokio `current_thread` 运行时并执行 `doctor --endpoint ...` 快速失败路径）
  - `cli-tokio-blocking`（独立 `tokio::task::spawn_blocking` 命中 `tokio-rt-worker` 阻塞池线程，输出 `status=completed` 与独立 `ThreadId(4)`，与外层 `zen-cli-runtime` `ThreadId(3)` 明确区分）
- Service 1 处设置覆盖 `service`（`zen-agent-service` 线程，涵盖 `--help`、`init-profile`、`check-team-open-gate` 与 `serve` 真实监听 + gRPC `HealthControl::check` 就绪 + 干净终止）。

### 1.2 RED → GREEN 基线验证与 8 组全矩阵实测结果（优化前）

- **RED（实现 `entry.rs` `stack-probe` 模块前）**：
  - `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --features stack-probe --test v024_stack_launch -- --nocapture --test-threads=1`
  - 结果：`0 passed; 1 failed`（非法 `ZEN_STACK_PROBE_PATH` 未被拒绝，返回 `Some(0)`）。
- **GREEN（8 组 `debug`/`release` × 默认/`stack-probe` 实进程验证全部通过，0 新增警告）**：

| # | 二进制 | 构建模式 | Profile | 测试结果 | 关键实测输出（优化前） |
|---|---|---|---|---|---|
| 1 | `zen` (`zen-agent-cli`) | 默认构建 | `debug` | `v024_stack_launch` **1/1**, `cli_completion_migration_smoke` **2/2**, `cli_dispatch_boundary_smoke` **11/11** | `STACK_DEFAULT_ISOLATION bin=zen profile=debug status=ok`（忽略探测变量，无握手输出，CLI 根边界保持） |
| 2 | `zen` (`zen-agent-cli`) | `--features stack-probe` | `debug` | **1/1** | 4 处路径 × 6 尺寸（`16MiB`/`8MiB`/`4MiB`/`2MiB`/`1MiB`/`default`=2MiB）全部 `overflow=false`，OS 边界逐字节吻合 |
| 3 | `zen-agent-service` | 默认构建 | `debug` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=debug ready=true status=ok` |
| 4 | `zen-agent-service` | `--features stack-probe` | `debug` | **1/1** | `help`/`init-profile`/`check-team-open-gate` 全 6 尺寸通过；**`serve` 在 `default`（2MiB）、`2MiB`、`1MiB` 均触发 `STATUS_STACK_OVERFLOW`（`-1073741571` / `0xc00000fd`），`>= 4MiB` 通过** |
| 5 | `zen` (`zen-agent-cli`) | 默认构建 | `release` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen profile=release status=ok` |
| 6 | `zen` (`zen-agent-cli`) | `--features stack-probe` | `release` | **1/1** | 4 处路径 × 6 尺寸全部 `overflow=false`，`bash`/`powershell`/`zsh` 与 `spawn_blocking` 全部命中 |
| 7 | `zen-agent-service` | 默认构建 | `release` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=release ready=true status=ok` |
| 8 | `zen-agent-service` | `--features stack-probe` | `release` | **1/1** | 含 `serve` 在内全部 4 场景 × 6 尺寸均 `ready=true`, `overflow=false` |

---

## 2. M3-T6.2：有证据的 Future 栈帧缩减与 5 处路径独立裁定

### 2.1 基于 `M3-T6.1` 实测溢出区间的 Future `Box::pin(...)` 栈帧缩减

`M3-T6.1` 实进程测量定位到唯一在 `<= 2 MiB` 触发 `STATUS_STACK_OVERFLOW` 的路径是 Windows `debug` 构建下的 `zen-agent-service serve`（在 `1MiB`、`2MiB` 与 `default`=`2,097,152 B` 下均以 `-1073741571` 栈溢出，仅在 `>= 4 MiB` 下通过）。根因是 `service_main()` 的 `Runtime::block_on` 顶层 Future 内联嵌套了完整装配与 19 个 Tonic gRPC 服务路由状态机。为此实施以下有针对性的 `Box::pin(...)` 边界切分（不删减任何 CLI 子命令，不触碰 `v0.18.0-m2-cli-root-boundary.txt`）：

1. [bins/zen-agent-service/src/main.rs](../../../../bins/zen-agent-service/src/main.rs)：将 `Command::Serve` 分支的 `zen_agent_service::run_with_config(config)` 用 `Box::pin(...).await` 移出 `service_main` 顶层枚举栈帧。
2. [bins/zen-agent-service/src/grpc.rs](../../../../bins/zen-agent-service/src/grpc.rs)：
   - 在 `ControlPlaneGrpc::new_with_test_overrides` 内对 `app_builder.build_with_chat_model_and_extension_catalog(...)` 两处分支使用 `Box::pin(...).await?`；
   - 在 `serve_with_listener_shutdown_config_and_test_overrides` 内对 `ControlPlaneGrpc::new_with_test_overrides(...)`、`ServiceComposition::from_grpc(...)` 与 19 个 gRPC 服务的 `Server::builder()...serve_with_incoming_shutdown(...)` 使用 `Box::pin(...)` 堆固定（替代栈内 `tokio::pin!(server)`）。
3. [bins/zen-agent-cli/src/entry.rs](../../../../bins/zen-agent-cli/src/entry.rs)：在 `zen-cli-runtime` 的 `runtime.block_on` 内对 `crate::dispatch::run_cli_typed_with_control(...)` 使用 `Box::pin(...).await`，隔离大型命令分发 Future 栈帧。

### 2.2 优化前后实进程对比与 8 组全矩阵复测结果（GREEN）

- **`zen-agent-service serve`（Windows `debug`）优化前后对照**：
  - **优化前（`M3-T6.1`）**：`4MiB`/`8MiB`/`16MiB` 通过（`ready=true`）；**`2MiB`（`2,097,152 B`）、`default`（`2,097,152 B`）、`1MiB`（`1,048,576 B`）全部 `STATUS_STACK_OVERFLOW`（`code=Some(-1073741571)`, `overflow=true`）**。
  - **优化后（`M3-T6.2`）**：**`2MiB`（`2,097,152 B`）与 `default`（`2,097,152 B`）全部转为通过（`ready=true`, `code=Some(1)`, `overflow=false`）**！仅 `1MiB`（`1,048,576 B`）在 `debug` 下仍触发 `STATUS_STACK_OVERFLOW`，实测将 Windows `debug` 下 `serve` 的栈溢出阈值从 `<= 2 MiB` 降至 `<= 1 MiB`（缩减超过 1–2 MiB 顶层栈帧占用）。
- **优化后 8 组 `M3-T6.2` Step 1 命令 + `grpc_smoke` 全量复测输出**：
  1. `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --test v024_stack_launch --test cli_completion_migration_smoke --test cli_dispatch_boundary_smoke -- --nocapture --test-threads=1` → `cli_completion_migration_smoke` **2/2**, `cli_dispatch_boundary_smoke` **11/11**, `v024_stack_launch` **1/1** (`STACK_DEFAULT_ISOLATION bin=zen profile=debug status=ok`)
  2. `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1** (`STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=debug ready=true status=ok`)
  3. `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --release --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1** (`STACK_DEFAULT_ISOLATION bin=zen profile=release status=ok`)
  4. `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --release --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1** (`STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=release ready=true status=ok`)
  5. `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --features stack-probe --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1**（4 路径 × 6 尺寸全部 `overflow=false`）
  6. `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --features stack-probe --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1**（`serve` 在 `16MiB`/`8MiB`/`4MiB`/`2MiB`/`default`=2MiB 全部 `ready=true`, `overflow=false`；仅 `1MiB` `overflow=true`）
  7. `cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --features stack-probe --release --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1**（4 路径 × 6 尺寸全部 `overflow=false`）
  8. `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --features stack-probe --release --test v024_stack_launch -- --nocapture --test-threads=1` → **1/1**（含 `serve` 全 4 场景 × 6 尺寸全部 `ready=true`, `overflow=false`）
  9. `cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default --test grpc_smoke v0231_s1_grpc_modules_stay_under_line_ceiling -- --nocapture --test-threads=1` → **1/1**（`src/grpc/` 9 个子模块与单文件 `< 2,200` 行门禁保持）

### 2.3 5 处路径逐一独立裁定表（RD09）

依据 `M3-T6.2` 与 RD09 契约（“只有在目标平台 `debug` 与 `release` 实进程下均证明对应线程的实际默认栈具备充足安全裕度时，才可移除显式栈配置；明确移除的是栈尺寸参数还是整个线程包装，前者的新线程默认栈不等于后者的 Windows 主线程栈。若候选仅启动成功而无裕度证据，继续保留配置；凡在 Windows `debug` 构建或深层 Clap 递归解析/补全下仍需显式大栈、或缺少 Linux 实机测量证据的路径，保留显式栈配置并写明已验证尺寸、失败区间与平台限制”）：

| # | 路径标识与源码位置 | 线程包装与实测 `default` 栈 | 优化后 Windows `debug` 已验证通过尺寸 / 失败区间 | 优化后 Windows `release` 已验证通过尺寸 / 失败区间 | 独立裁定与保留依据 |
|---|---|---|---|---|---|
| 1 | `service` (`bins/zen-agent-service/src/main.rs`: `"zen-agent-service"`) | `std::thread::Builder` 包装线程，`default = 2,097,152 B` (2 MiB)；若移除线程包装则退回 Windows PE 主线程 1 MiB 栈 | `serve` 通过：`2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；**失败区间：`<= 1 MiB`（`1MiB` 仍触发 `0xc00000fd` 栈溢出）** | 全部场景通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：未观察到 | **保留线程包装 + 16 MiB 显式栈（并保留 `Box::pin` Future 缩减）**：`debug` 下 `1MiB` 必现溢出，证明 `serve` 在 `debug` 下的实际高水位处于 `(1 MiB, 2 MiB]` 区间，2 MiB 默认新线程栈安全裕度不足 2x，且若移除线程包装退回 1 MiB Windows 主线程栈必崩；同时缺少 Linux 实机测量证据 |
| 2 | `cli-parser` (`bins/zen-agent-cli/src/entry.rs`: `"zen-cli-parser"`) | `std::thread::Builder` 包装线程，`default = 2,097,152 B` (2 MiB) | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：7 组代表性输入下未观察到 `>= 1MiB` 溢出 | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：未观察到 | **保留线程包装 + 16 MiB 显式栈**：未做逐帧栈高水位采样（仅证明 `>= 1MiB` 启动通过而无精确安全裕度证明），且缺少 Linux 实机测量证据 |
| 3 | `cli-completions` (`bins/zen-agent-cli/src/entry.rs`: `"zen-cli-completions"`) | `std::thread::Builder` 包装线程，`default = 2,097,152 B` (2 MiB) | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`（生成 896 KB `bash` / 368 KB `powershell` / 554 KB `zsh`）；失败区间：未观察到 `>= 1MiB` 溢出 | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：未观察到 | **保留线程包装 + 16 MiB 显式栈**：`clap_complete` 全命令树递归遍历随子命令演进存在深层递归波动，当前无逐帧高水位裕度采样且缺少 Linux 实机测量证据 |
| 4 | `cli-runtime` (`bins/zen-agent-cli/src/entry.rs`: `"zen-cli-runtime"`) | `std::thread::Builder` 包装线程，`default = 2,097,152 B` (2 MiB)；受 `v0.18.0-m2-cli-root-boundary.txt` 根边界保护 | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：`doctor` 快速失败路径下未观察到 `>= 1MiB` 溢出 | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：未观察到 | **保留线程包装 + 16 MiB 显式栈（并保留 `Box::pin(run_cli_typed_with_control)`）**：`"zen-cli-runtime"` 受 CLI 根边界夹具约束，且深层交互/流式命令完整高水位裕度与 Linux 实机尚未采样验证 |
| 5 | `cli-tokio-blocking` (`bins/zen-agent-cli/src/entry.rs`: Tokio `current_thread` `thread_stack_size`) | 控制 Tokio `spawn_blocking` 工作线程池 (`tokio-rt-worker`)，`default = 2,097,152 B` (2 MiB) | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`（`ThreadId(4)` `status=completed`）；失败区间：未观察到 `>= 1MiB` 溢出 | 通过：`1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB`；失败区间：未观察到 | **保留 16 MiB `thread_stack_size` 配置**：无逐帧高水位采样证明重型阻塞 I/O 下的安全裕度，且缺少 Linux 实机测量证据 |

---

## 3. 全工作区编译门禁与 M3 阶段硬出口核对

### 3.1 全工作区编译与格式核验（`M3-T6.2` Step 2）

| 检查项 | 执行命令 | 实测结果 |
|---|---|---|
| 格式与空白检查 | `git diff --check -- bins/zen-agent-cli/src/entry.rs bins/zen-agent-service/src/main.rs bins/zen-agent-service/src/grpc.rs`（以及暂存区 `git diff --cached --check`） | **exit 0（0 错误）** |
| 全工作区库与二进制编译检查 | `cargo check --locked --offline -j1 --workspace --lib --bins --target-dir target/v024-m1/win10-x64-rust1991/default` | **exit 0（`Finished dev profile [unoptimized + debuginfo] target(s) in 1m 57s`）**；**0 新增警告**，`zen-agent-app (lib)` 维持 **25 个**代码警告（不高于 M2 出口基线 25 个），`zen-agent-adapters (bin "zen-agent-session-worker")` 维持既有 4 个平台条件编译 `dead_code` 警告，其余全部成员包 **0 警告** |

### 3.2 M3 六项父任务（M3-T1 至 M3-T6）阶段硬出口核对表

| 出口维度 | 验收标准核对结果 | 对应证据文件与提交 |
|---|---|---|
| **M3-T1 同质缓存算法复用（RD08）** | 五处缓存/句柄/追踪组件语义对比完备；app 内三处两阶段句柄租约缓存复用 `shared::handle_cache::ScopedLeaseCache`；`KnowledgeUseTracker` 保持三阶段领域反馈状态机与异步落盘；大 `String` spare capacity 与嵌套值（含 65,536 分页游标）实际 `.capacity()` 上界有单测与集成回归证明；`cargo tree -p zen-agent-adapters` 零 `zen-agent-app` 依赖 | [01-t1-handle-cache-convergence.md](01-t1-handle-cache-convergence.md)（`42dee10d`, `04fbe709`） |
| **M3-T2 记忆查询与 FTS v2（RD08）** | 首发采用 FTS v2 单索引（`c9d2ade0`）；1k/10k 数据集覆盖稳定读、受控写与外部连接污染失效（删除行、孤儿行、重复行），实测消除每次召回 `LEFT JOIN + COUNT(DISTINCT)` 全表就绪扫描；工具规则投影批量读取（16→1 次 SQL）与工作记忆前缀下推（1,000→2 行）通过；学习路由契约消除过时文案并保持确定性路由与 `DeferredReview` 边界 | [02-t2-memory-query-and-fts-optimization.md](02-t2-memory-query-and-fts-optimization.md)（`3e594c93`, `db865813`, `4e014004`, `c9d2ade0`） |
| **M3-T3 作业执行与恢复（RD09）** | 三类作业原生状态与幂等策略映射清晰；提取 `evaluate_expired_lease_recovery`、`evaluate_expired_maintenance_recovery`、`classify_scheduler_fence_miss`、`validate_scheduler_claim_bounds`；`CLAIMED` 按预算重试，未知非幂等副作用进入 `RECOVERY_REQUIRED`；maintenance `memory_fts.backfill` 过期 `RUNNING` 安全回排 `PENDING`、非法 payload 终结 `FAILED`、未知类型隔离；`memory_deposition.*` 与 `memory_evidence.*` 旁路作业彻底解绑伪 `TaskRecord` 生命周期与伪 transcript 事件；多表保留与跨表中断恢复演练通过 | [03-t3-job-execution-and-recovery.md](03-t3-job-execution-and-recovery.md)（`4db2fc37`, `40b5062c`, `f4ac7eb1`） |
| **M3-T4 DTO 纯复制映射精简（RD09）** | 全量区分 A 类同名无损复制与 B 类有语义转换/脱敏/8192B Wire 预算映射；仅对 91 处 A 类无损映射采用局部 `lossless_struct_mapper!` 精简（净减 921 行样板代码），domain 不直接暴露为协议；`grpc_smoke::v0231_s1_grpc_modules_stay_under_line_ceiling`（1/1，9 子模块均 `< 2,200` 行）及 Client/Service/TUI/CLI 兼容回归通过 | [04-t4-dto-mapping-streamlining.md](04-t4-dto-mapping-streamlining.md)（`691375f3`, `9925d1bd`） |
| **M3-T5 Mobile/Team HTTP 兼容（RD09）** | 单用户 Mobile 与 Team 模式互斥边界、同名资源（`/api/v1/me`、`/api/v1/sessions`）不同身份/授权语义及全量拒绝路径（缺/撤/过期 token、错误 origin/租户、跨用户会话、未迁移 RPC `team.migration_required`）有回归证明；修复 Windows 下 `mobile_common::Fixture::stop` 进程清理与 `mobile_access_sqlite` `user_version=4` 基线对齐；`SqliteAccessStore`/`SqliteRuntimeStateStore` 恢复及 `team_web_behavior.test.cjs`（10/10）通过 | [05-t5-mobile-team-http-and-data-compat.md](05-t5-mobile-team-http-and-data-compat.md)（`12207b17`, `96d2db04`） |
| **M3-T6 线程栈测量与条件优化（RD09）** | 5 处设置在正常/`stack-probe` 构建下各有 `debug`/`release` 真实进程证据，候选尺寸通过 `ZEN_STACK_PROBE` 握手与 Windows `GetCurrentThreadStackLimits` 原生边界逐字节确认生效，Tokio blocking pool 单独通过 `spawn_blocking` 命中；`Box::pin` 缩减使 `service/serve` 在 Windows `debug` 下的溢出阈值从 `<= 2 MiB` 降至 `<= 1 MiB`；5 处路径逐一作出有证据的 16 MiB 保留裁定，CLI 根边界保持，Linux 未验证如实记为平台缺口 | 本文件 §1–§2（`9d68fceb` 及本包提交） |
| **全工作区门禁与诚实状态** | `git diff --check` 与 `cargo check --workspace --lib --bins` 零新增警告；每包逐文件精确暂存，未夹带工作树既有外部修改；RD01–RD09 与 21 项任务台账（M0 3/3、M1 4/5 含 `M1-T4.4` 延期、M2 7/7、M3 6/6，全版 20/21）逐项归口；因 `M1-T4.4` 延期及 Linux/真实容器现场验证未执行，保持 `Cargo.toml` `0.20.0-alpha.1`、`implementation_complete=false`、`release_ready=false` | 本文件 §3 及五份 v0.24.0 跟踪台账 |
