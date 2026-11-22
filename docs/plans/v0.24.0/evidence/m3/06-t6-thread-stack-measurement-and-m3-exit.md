# M3-T6 线程栈实进程测量、条件优化与 M3 阶段出口审查

- 对应任务：`M3-T6`（`M3-T6.1`、`M3-T6.2`，RD09）及 M3 阶段硬出口核对
- 分支：`master`
- 目标目录：`target/v024-m1/win10-x64-rust1991/default`
- 实测平台：Windows 10 x64（`rustc 1.99.1`）；**Linux x64/aarch64 尚未实机运行，明确记录为平台缺口**
- 口径区分：
  - **Windows PE 主线程默认栈**：1 MiB（由链接器 PE 头决定，本次未移除外层工作线程包装，故 `default` 对应新线程默认栈而非主线程栈）。
  - **Rust `std::thread::Builder` / Tokio 未显式配置 `.stack_size()` 的默认栈 (`default`)**：在 Windows 10 x64 上经 `GetCurrentThreadStackLimits` 实测为 `2,097,152` 字节（2 MiB，即 Rust `DEFAULT_MIN_STACK_SIZE`）。
  - **已验证尺寸 / 失败区间**：通过子进程真实执行与 Windows `GetCurrentThreadStackLimits`（`high - low`）逐一核对每条路径的候选保留栈大小及 `STATUS_STACK_OVERFLOW`（`-1073741571` / `0xc00000fd`）退出码；**本测试未对栈高水位进行逐帧插桩采样，因此不虚报精确字节级峰值**。

---

## 1. M3-T6.1：5 处 16 MiB 线程栈实进程测量基线（优化前）

### 1.1 非默认探测门控与正常构建隔离

- 在 `bins/zen-agent-cli/Cargo.toml` 与 `bins/zen-agent-service/Cargo.toml` 分别增加非默认特性 `stack-probe = []`（零新增 crate 依赖）。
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

| # | 二进制 | 构建模式 | Profile | 测试结果 | 关键实测输出 |
|---|---|---|---|---|---|
| 1 | `zen` (`zen-agent-cli`) | 默认构建 | `debug` | `v024_stack_launch` **1/1**, `cli_completion_migration_smoke` **2/2**, `cli_dispatch_boundary_smoke` **11/11** | `STACK_DEFAULT_ISOLATION bin=zen profile=debug status=ok`（忽略探测变量，无握手输出，CLI 根边界保持） |
| 2 | `zen` (`zen-agent-cli`) | `--features stack-probe` | `debug` | **1/1** | 4 处路径 × 6 尺寸（`16MiB`/`8MiB`/`4MiB`/`2MiB`/`1MiB`/`default`=2MiB）全部 `overflow=false`，OS 边界逐字节吻合 |
| 3 | `zen-agent-service` | 默认构建 | `debug` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=debug ready=true status=ok` |
| 4 | `zen-agent-service` | `--features stack-probe` | `debug` | **1/1** | `help`/`init-profile`/`check-team-open-gate` 全 6 尺寸通过；**`serve` 在 `default`（2MiB）、`2MiB`、`1MiB` 均触发 `STATUS_STACK_OVERFLOW`（`-1073741571` / `0xc00000fd`），`>= 4MiB` 通过** |
| 5 | `zen` (`zen-agent-cli`) | 默认构建 | `release` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen profile=release status=ok` |
| 6 | `zen` (`zen-agent-cli`) | `--features stack-probe` | `release` | **1/1** | 4 处路径 × 6 尺寸全部 `overflow=false`，`bash`/`powershell`/`zsh` 与 `spawn_blocking` 全部命中 |
| 7 | `zen-agent-service` | 默认构建 | `release` | **1/1** | `STACK_DEFAULT_ISOLATION bin=zen-agent-service profile=release ready=true status=ok` |
| 8 | `zen-agent-service` | `--features stack-probe` | `release` | **1/1** | 含 `serve` 在内全部 4 场景 × 6 尺寸均 `ready=true`, `overflow=false` |

### 1.3 5 处路径优化前已验证尺寸与失败区间汇总（Windows 10 x64）

| 路径与位置 | 线程名 / 实测默认栈 (`default`) | Windows `debug` 已验证通过尺寸 | Windows `debug` 实测失败区间 | Windows `release` 已验证通过尺寸 | Windows `release` 实测失败区间 | Linux 实测 |
|---|---|---|---|---|---|---|
| 1. `service` (`bins/zen-agent-service/src/main.rs`) | `zen-agent-service` / `2,097,152 B` (2 MiB) | `serve`: `4MiB`, `8MiB`, `16MiB`（短命令含 `1MiB`/`default`） | **`serve`: `<= 2 MiB`（`default`=2MiB、`2MiB`、`1MiB` 均 `0xc00000fd` 栈溢出）** | 全部场景 `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | 未运行（平台缺口） |
| 2. `cli-parser` (`bins/zen-agent-cli/src/entry.rs`) | `zen-cli-parser` / `2,097,152 B` (2 MiB) | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | 未运行（平台缺口） |
| 3. `cli-completions` (`bins/zen-agent-cli/src/entry.rs`) | `zen-cli-completions` / `2,097,152 B` (2 MiB) | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | 未运行（平台缺口） |
| 4. `cli-runtime` (`bins/zen-agent-cli/src/entry.rs`) | `zen-cli-runtime` / `2,097,152 B` (2 MiB) | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | 未运行（平台缺口） |
| 5. `cli-tokio-blocking` (`bins/zen-agent-cli/src/entry.rs`) | `tokio-rt-worker` / `2,097,152 B` (2 MiB) | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | `1MiB`, `2MiB`, `default`(2MiB), `4MiB`, `8MiB`, `16MiB` | 本矩阵未观察到溢出 | 未运行（平台缺口） |

（`M3-T6.2` 栈帧有条件优化、5 处路径逐一最终裁定、全工作区门禁与 M3 硬出口核对见下文第 2–3 节，在 `M3-T6.2` 中补充。）
