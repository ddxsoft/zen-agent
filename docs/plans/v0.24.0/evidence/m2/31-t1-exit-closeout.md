# M2-T1 完整出口审查与父任务收口

日期：2026-11-21；起点 `c4680fe5`，M2 比较起点 `a55d9019`。在当前 master 顺序执行，无子代理。汇总 M2-T1（等价测试保护与测试导出收敛）全部 31 份工作包证据（`01`–`31`），核对总实施计划与 M2 可实施计划的四项硬出口，将 M2-T1 父任务标记为完成（M2 父任务 `1/7`、全版 `8/21`），正式开放无前置阻塞的 **M2-T2、M2-T3、M2-T6、M2-T7**。M1 T4.4 继续延期，`implementation_complete=false`、`release_ready=false`。

---

## 1. M2-T1 契约与硬出口逐项核对

| 出口要求（总计划 M2-T1 & 可实施计划 Task 1） | 实际交付与证据闭环 | 状态 |
|---|---|---|
| 1. 禁止 app service 反向引用 facade／具体 SQLite 等真实约束建立递归规则；逐条说明旧断言及跨包源码／allowlist 契约接替去向；处置 `v0200_m3_sqlite_authority` 基线差异 | [01](01-test-protection.md) 建立递归 SQLite 依赖与 `services→facade/完整容器` 禁止规则（含嵌套子模块与 alias 反例）；[02](02-schema-baseline.md) 对齐 `scoped_approval_requests_v1` 当前4列并补 `approval.route_immutable` 拒绝保护；[03](03-document-process-boundary.md)–[07](07-process-module-cfg.md) 闭合 C07 静态进程 allowlist 全部28项检查；[08](08-dependency-count-consumers.md)–[10](10-frontier-contract-protection.md) 用行为与单次 reader 调用接替3个丢弃计数与4条 Frontier 历史否定字符串；[13](13-cross-package-contract-review.md) 补齐 C11 递归扫描并建档 C01–C35 全部保留／替代门槛 | **通过** |
| 2. 私有纯函数测试迁至所属模块 `#[cfg(test)]`，行为测试保留公共 API 入口；核对迁移前后场景和断言等价并经真实变异（RED→GREEN）证明 | [01](01-test-protection.md)、[11](11-frontier-private-tests.md)–[12](12-frontier-fold-validation-semantic-tests.md)、[14](14-frontier-planner-private-tests.md)–[18](18-ecosystem-mapper-private-tests.md)、[21](21-replay-private-tests.md)–[29](29-memory-scheduler-private-tests.md) 累计将 **135+ 项纯单测场景** 原样迁回所属模块 `#[cfg(test)]`（涵盖诊断脱敏、Frontier selection/materialize/fold/validation/semantic/planner、semantic preflight/breaker、memory quality/privacy/hybrid gate、tool projection、gRPC ecosystem mapper、replay frames/projection、context estimator/renderer/candidate、prompt sections、compression、LLM compaction breaker、pressure guard/reduction stages、scheduler/stewardship），退役 15 个纯测试包装二进制目标，每批均附真实断言变异 RED→GREEN 与公共入口集成核心日志 | **通过** |
| 3. 按消费者收敛 `*_for_test` 和虚假 `dependency_count`，保留有实际用途的诊断与组合夹具；不按 `lib.rs` 行数盲删导出 | [08](08-dependency-count-consumers.md)–[09](09-operator-reader-protection.md) 删除3个无消费者 `dependency_count` 方法及4处丢弃调用；[19](19-unused-root-exports.md)–[20](20-source-only-consumer-review.md) 及各纯测试批次累计使 M0 259 项候选符号中 **74 项彻底退役（零引用）**，[29](29-memory-scheduler-private-tests.md) 移除 `recall_memory_on_demand_for_test` 等3项 `MemoryAppService` 1行重复转发器；[30](30-retained-fixtures-and-handoff-ledger.md) 对剩余 16 项仅源码／`cfg(test)` 符号、169 项 `tests/` 组合夹具、13 处活动 `dependency_count`、28 项 `grpc_smoke` 历史失败及 26 项 `dead_code` 警告逐一建档保留依据与 T2–T7 交接门槛 | **通过** |
| 4. 迁回单测、架构保护及跨包门禁验证通过或具备零源码漂移证明 | 见下表第 2 节最终出口验证矩阵 | **通过** |

---

## 2. 最终出口验证矩阵

共同参数：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`；运行测试加 `-- --test-threads=1`。

| 目标命令 | 验证方式与日志 | 实际结果 |
|---|---|---|
| `cargo test -p zen-agent-app --lib` | 本批全量执行：[t13-exit-app-lib.log](logs/t13-exit-app-lib.log) | **393 passed / 4 pre-existing env failed / 2 ignored**（共399例）。M2-T1 迁回的所有私有模块单测 100% 通过；4 项失败均为与 `a55d9019` 零源码差异（`git diff a55d9019..HEAD` 为空）的宿主环境／沙箱前置限制：`document_delivery::execution::tests` 3项因无已验证容器后端报 `sandbox.backend_unavailable` / `setup_needed`，`app::services::tool::tests::workspace_binding_dispatch_revalidates_canonical_containment` 1项因受控终端沙箱限制 `mklink /J` |
| `cargo test -p zen-agent-app --test runtime_architecture_smoke` | 本批全量执行：[t13-exit-runtime-architecture.log](logs/t13-exit-runtime-architecture.log) | **exit 0：236 passed / 0 failed / 1 ignored**（含原232项架构契约及 T1.2 新增4项递归越层／sidecar 反例） |
| `cargo test -p zen-agent-app --test app_smoke` | 本批全量执行：[t13-exit-app-smoke.log](logs/t13-exit-app-smoke.log) | **exit 0：3 passed / 0 failed / 0 ignored** |
| `cargo test -p zen-agent-app --test tool_turn_loop_smoke` | [证据08](08-dependency-count-consumers.md) 核心场景 `[t13-c01-tool-flow.log](logs/t13-c01-tool-flow.log)` 通过；该目标自 `cd016ecf` 起源码零改动 | **1 passed / 0 failed**（事件基数、顺序及任务回读断言已执行，源码零漂移沿用） |
| `cargo test -p zen-agent-adapters --test v0200_m5_source_closure` | [证据07](07-process-module-cfg.md) 全量执行 `[t13-module-cfg-final03.log](logs/t13-module-cfg-final03.log)`；`git diff 4df40159..HEAD` 对扫描器、测试与 allowlist 为 0 | **exit 0：28 passed / 0 failed / 0 ignored**（附零源码漂移 SHA256 沿用） |
| `cargo test -p zen-agent-cli --test cli_dispatch_boundary_smoke` | [证据13](13-cross-package-contract-review.md) 全量执行 `[t13-cross-package-c11-green.log](logs/t13-cross-package-c11-green.log)`；`git diff a535fcdb..HEAD -- bins/zen-agent-cli` 为 0 | **exit 0：10 passed / 0 failed / 0 ignored**（含 C11 递归扫描2项新增反例，附零源码漂移沿用） |
| `zen-agent-tui-app --test dependency_boundary_smoke`、`zen-agent-cli --test cli_canonical_execution_source_contract --test m4_core_gate_validator_contract`、`zen-agent-tui --test tui_next_crate_boundary_smoke --test tui_v0_18_4_retirement_contract` | M0-T2.2 全量通过（见 [M0 06-contracts.md](../m0/06-contracts.md#L9-L12)）；`git diff a55d9019..HEAD` 对上述测试、fixture 及所属 `tui-app`/`cli`/`tui` 生产源码与 `Cargo.toml` 差异均为 0 | **沿用 M0 PASS 基线**（遵循“已通过且源码未变的测试不重复跑”全局约束，SHA256 记录于 [t1-closeout-manifest.json](t1-closeout-manifest.json)） |

---

## 3. 阶段进展更新与后续任务解锁

- **完成计数更新**：
  - M0：父任务 `3/3`、工作包 `11/11`（已完成）
  - M1：父任务 `4/5`、工作包 `15/16`（条件收尾，T4.4 延期保持不变）
  - **M2：父任务 `0/7` → `1/7`（M2-T1 完成）**
  - **全版（M0–M3）：父任务 `7/21` → `8/21`**
- **正式解锁的 M2 任务**：
  - **M2-T2（客户端依赖与包边界）**：前置依赖（M1 条件准入 + M2-T1）已满足，作为下一顺位主线任务启动；
  - **M2-T3（逐域消除纯透传与拆分职责）**、**M2-T6（审批语义与安全恢复）**、**M2-T7（有证据的清理及阶段出口）**：M2-T1 前置保护已就绪，按各自非渠道范围与依赖顺序推进（触及渠道运行时或平台打包的部分仍受 T4.4 门槛约束）。
- **保持不变的硬边界**：
  - M1-T4.4（Linux/Team/真实渠道现场）继续延期，不记通过；
  - `implementation_complete=false`、`release_ready=false`。
