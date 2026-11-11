# v0.23.0 M0 实施与验收证据

日期：2026-11-12。分支：`v0.23-m0`。本轮起点：`d55d30da`。
状态：收口实施中；M0 硬出口尚未全部通过。Cargo 版本保持 `0.20.0-alpha.1`，`release_ready=false`。

## 本轮任务

- [x] T3：计划任务审批迁移到同一 scoped Once authority。
- [x] T3：生产依赖只注入 Legacy 只读历史 reader；移除 Legacy 运行期授权分支。
- [x] T3：默认显式提示使用统一 authority；关键回归与自行审查（按用户要求不使用子代理）。
- [x] T4：验收解析器移至测试支持；语义构造器与兼容别名。
- [ ] 离线门禁、已知失败处置及独立审查。
- [ ] Docker 真机旧 Git 查询与 Brokered Output 回写证据。

## 运行环境与限制

Windows / PowerShell 7 / Rust MSVC。Cargo 缓存使用工作区 `.dsh-target`；迁移测试 TEMP/TMP 指向工作区 `.dsh-tmp`。

2026-11-12 本轮预检：`docker version --format '{{json .}}'` 返回 Client 28.0.4、Server=null；连接 `dockerDesktopLinuxEngine` 命名管道失败（找不到文件）。`docker desktop start` 返回 already running，`docker desktop status` 为 running、engine 为 linux，但尚不能据此认为 Engine API 可用。真机验收仍待执行；未以 mock、fixture 或 target 编译冒充真机通过。

## 验证记录

后续逐条填写实际命令、平台、结果与退出码。未执行的命令不预填 PASS。既有 T1/T3 证据见实施计划与 `m0-approval-execution-inventory.md`，不作为本轮重跑结果。

## 2026-11-12 收口实现

- 计划审批改用 scoped `approval.prompt` Once：保留稳定请求 ID；批准消费、拒绝、过期和重复响应均复用现有权威账本，不派发工具。scheduler 使用配置的请求 TTL。
- composition、TaskService、SessionService、ToolService 只注入 `LegacyApprovalHistoryReader`；保留只读历史和旧拒绝记录的任务结算，删除 Legacy 授权、记忆许可与取消写入分支。
- 默认持久 runtime、gRPC/mobile 初始化使用 fenced SQLite；默认内存 runtime 使用同一 SQLite pool 的 authority；authority 装配失败直接返回错误。
- T4 实现：解析器迁入 `tests/support/m6_approval_count.rs`，删除生产导出；策略构造器改为 `new()`、沙箱目录改为 `standard()`，旧名称保留 deprecated 转发别名。
- 自行审查发现共享 authority 时 policy 查询会截获 process 请求，丢失原 handoff 的续跑注册；已补真实行为回归，正在完成 Red/Green。用户明确要求不使用子代理，因此本轮由主代理实施与审查，不声称独立审查已完成。

## 已执行的离线测试

环境变量：`CARGO_TARGET_DIR=E:\taiyi-soft\zen-agent\.dsh-target`，`TEMP/TMP=E:\taiyi-soft\zen-agent\.dsh-tmp`。

集成目标使用 `cargo rustc -p <package> --test <target> -- -C debuginfo=0 -C link-arg=/DEBUG:NONE`，随后直接执行对应测试二进制 `--test-threads=1 --nocapture`。仅最终测试目标关闭调试信息，依赖保持原配置。每目标开始时间、命令和退出码记录在 `.dsh-work/m0-<package>-results.json`；编译与测试日志分别为 `.dsh-work/m0-<target>-build.log`、`-test.log`。

| 包 | 目标 | 通过 / 失败 |
| :--- | :--- | :--- |
| app | autonomy_policy_smoke | 9 / 0 |
| app | legacy_approval_inactive（新增内存用例前） | 2 / 0 |
| app | single_track_approval_convergence | 3 / 0 |
| app | tool_approval_runtime_smoke | 33 / 0 |
| app | approval_expiry_fail_closed_smoke | 2 / 0 |
| adapters | static_personal_policy_smoke | 4 / 0 |
| adapters | sandbox_profile_smoke | 2 / 0 |
| adapters | v0200_m6_atomic_scope_admission | 11 / 0 |
| adapters | policy_tool_approval_atomicity | 9 / 0 |
| adapters | v0200_m3_approval_migration | 6 / 0 |
| adapters | v0200_m3_sqlite_authority | 22 / 0 |

原子准入展示测试先复现 10 passed / 1 failed；断言仍按旧 1024 字节限制构造输入，而领域限制已为 2048。现从领域常量派生边界，验证恰好上限合法、UTF-8 字节超限拒绝，完整 11 项通过。

服务测试首次编译在 CLI 依赖产物生成时遇到磁盘不足，不能计为测试失败或通过；已清理工作区 Cargo PDB 与增量缓存，保留源码和日志。应用单元测试正在重编译。整库单元测试、更多集成回归、服务回归、两个 live target 编译及 all-targets check 仍待完成。

## 路由修复验证与测试范围收窄

进程审批新回归先得到 `approval.continuation_orphaned`（0 passed / 1 failed）；修复 policy 分支只处理 `policy_tool_once` 后，完整应用单元测试 276 passed / 0 failed / 2 ignored。命令：`cargo rustc -p zen-agent-app --lib --profile test -- -C debuginfo=0 -C link-arg=/DEBUG:NONE`，随后执行对应 `zen_agent_app-*.exe --test-threads=1`；日志 `.dsh-work/m0-app-lib-build.log`、`.dsh-work/m0-app-lib-test.log`。两项 ignored 为显式 Docker live 环境测试，未作为真机通过证据。

用户要求“不重复和过度测试”后，已停止尚未执行的广泛集成队列；只验证新增内存装配用例和 T4 直接受影响的 count 目标。已通过测试不重复运行。服务 deadline、整库 adapters 单元、all-targets、live target 编译及 Docker 真机验收仍未形成新的通过证据，不勾选完整 M0 硬出口。

新增默认内存用例已通过：`legacy_approval_inactive-*.exe default_memory_runtime_serves_scoped_explicit_prompt --nocapture`，1 passed / 0 failed / 2 filtered out（不重复运行该目标既有用例）。日志 `.dsh-work/m0-default-memory-build.log`、`.dsh-work/m0-default-memory-test.log`。所有改动 Rust 文件的逐文件 `rustfmt --check` 通过，`git diff --check` 通过。

T4 计数解析器目标编译成功，实际执行 4 passed / 0 failed / 0 ignored；日志 `.dsh-work/m0-v0200_m6_product_approval_count-build.log`、`-test.log`。本次 runner 总退出码为 1，原因是其累计 JSON 仍包含早先服务 protocol/deadline 编译磁盘失败；本次 count 行的 build_exit/test_exit 均为 0。未将累计 runner 退出码作为全部服务测试通过的依据。

最终边界：T3/T4 本轮代码与直接相关验证已完成；完整 M0 验收未完成。保留未执行的服务/全目标及 Docker 验收项，不启动后续里程碑。

## M0 代码审评整改（2026-11-12）

按四项审评意见完成修复：

1. Pending/Approved policy 请求在未到期、任务仍 WaitingApproval 且 session/turn/workspace/路径与持久 binding 匹配时，允许恢复 turn 上下文；终态任务不恢复。
2. 新 policy ToolCall ID 纳入 provider_tool_call_id；同一调用重试保留原执行 ID、ToolCall ID、创建时间和 expiry，不延长 TTL，兼容既有请求。
3. 恢复查询同时覆盖 ToolCall 已终态但任务未结算，以及 CONSUMED 后尚无 ToolCall 的窗口；终态调用不会被改写，任务可继续完成失败结算，不自动重派。
4. 启动对账内部循环读取批次直至清空，保留每批 limit，完整结算后再次运行返回 0。

只执行三个定向行为用例（`m0_review` 过滤器）：初次 0 passed / 3 failed，分别复现 request_conflict、turn.terminal_lost、批次只处理 1 条；修复后 3 passed / 0 failed / 278 filtered out。恢复用例以 limit=1 处理三个真实审批，覆盖运行中调用、已拒绝调用和缺失调用，断言所有任务 Failed、再次对账为 0、无文件副作用；标识用例验证同一调用幂等及不同调用独立；重启用例验证持久请求重启后批准才写文件。

命令：`cargo rustc -p zen-agent-app --lib --profile test -- -C debuginfo=0 -C link-arg=/DEBUG:NONE`，随后执行对应 `zen_agent_app-*.exe m0_review --test-threads=1 --nocapture`。日志 `.dsh-work/m0-review-red-build.log`、`m0-review-red-test.log`、`m0-review-green-build.log`、`m0-review-green-test.log`。未重跑整库或广泛集成测试；Docker 真机及完整 M0 出口状态保持待验收。
