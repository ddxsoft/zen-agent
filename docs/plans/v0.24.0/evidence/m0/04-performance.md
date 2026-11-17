# M0-T1.4 性能采样与测量边界

环境 `win10-x64-rust1991`，源码基线 `ab8cfbbc`；产品源码无修改。原始命令、UTC、退出码和时长见对应 `logs/t14-*.json`。探针仅使用合成数据，不连接用户数据库。此文件中的未采样项不填 0，也不用于估算收益。

## 构建

专用目录 `target/v024-m0/win10-x64-rust1991/default` 在开始前确认不存在；主仓库原有 target 未删除。命令为 `cargo build --locked --offline -j1 -p zen-agent-cli -p zen-agent-service --target-dir <目录>`，默认 dev profile，service 默认 local-embeddings。Cargo registry/git 下载缓存已预热；这测量空 target 的构建，不是空下载缓存的全新安装。

| 指标 | 状态/证据 |
|---|---|
| Windows debug 空 target 构建 | PASS：`t14-cold-debug`，退出 0，1,150.841 秒（Cargo 日志 19m 10s） |
| 紧随其后的同命令无变更构建 | PASS：`t14-noop-debug`，退出 0，1.740 秒；不得称为增量重编译 |
| CLI/service 产物字节数 | zen.exe 40,589,312；zen-agent-service.exe 100,925,952；不含 PDB/依赖缓存；`t14-artifacts.json` 含 SHA256 |
| 构建全过程进程树峰值内存 | NOT_RUN：未从启动前安装进程树采样器；中途单进程 PeakWorkingSet 不能补成全过程峰值 |
| 注释变更后的增量重编译 | NOT_RUN：本轮未建立隔离源码副本的预热/补丁样本，主 checkout 的生产源码保持未改；M3 需对隔离实验副本预热后改一个 CLI 文档注释、保留补丁，再测真正重编译 |
| Windows release / Linux debug、release | NOT_RUN / BLOCKED：本轮未采样 release；无 Linux Rust target 和可用 Linux Docker daemon。必须建立各自独立 target/profile 基线后才能比较 |

## CLI 真实进程

探针 [cli-startup.cjs](probes/cli-startup.cjs) 使用本机 Codex 自带 Node v24.22.1，顺序运行 `zen --help`、`zen ops approval approve --help`、`zen completions powershell`。先保存 help 确认参数；每场景 5 次预热、30 次测量，记录每次退出码、输出字节数、样本及中位数/p95。包含 spawn、进程启动、解析和输出生成/捕获，不是纯 parser 时间；预热操作系统文件缓存。

`t14-cli-startup` 退出 0；3 ×（5 次预热 + 30 次测量）共 105 次进程全部退出 0。样本间未并发运行其他测试/编译。统计单位毫秒：

| 场景 | 中位数 | p95 |
|---|---:|---:|
| --help | 53.288 | 63.8651 |
| ops approval approve --help | 51.67045 | 56.5673 |
| completions powershell | 92.82675 | 101.596 |

参数核对日志 `t14-root-help`、`t14-nested-help`、`t14-completions-help` 均退出 0；其 PowerShell 捕获耗时不混入 Node 样本。

## 服务就绪

打包支持基线为 `packaging/team/service.team.example.json` 的 Linux + Docker + SQLite WAL + HTTPS 反代配置。当前 Docker CLI 查询 daemon 退出 1（01 环境证据），Linux target 未安装，故此配方的首次安装/已有库各 10 次真实进程就绪为 BLOCKED。没有把仅监听端口或 service 首条日志当作就绪，也未关闭鉴权/沙箱。

复跑：在独立 profile 使用打包模板、真实受信任 Session 镜像和正确所有者/Docker endpoint；为每次首次安装创建新合成库，已有库先完成初始化并关闭服务。用 `zen-agent-service serve --bind-address 127.0.0.1:<空闲端口> --database-url sqlite://<隔离库> --profile-dir <隔离profile>` 启动，从创建进程到公开 `HealthControl.Check` 返回 `SERVING` 计时，再单列 `zen ops readiness` 的实际检查结果。HealthControl 的 shell 状态不证明工具执行/模型就绪。每组 10 次，记录失败、超时、shutdown 及进程退出；不得使用生产库。

## SQLite readiness 与完整召回

探针 [sqlite-readiness.cjs](probes/sqlite-readiness.cjs) 直接从当前生产 Rust 文件提取 SQL，在 Node SQLite 的内存合成库创建 memories、legacy/v2 FTS 和 v2 metadata；分别对 1,000/10,000/100,000 条执行 20 次预热、100 次测量。保留所有样本和 `EXPLAIN QUERY PLAN`，断言每次 indexed 数等于合成行数。

证据等级是**生产 SQL 的直接微基准**。最小合成 schema、Node SQLite 版本、内存库与真实 SQLx 文件库不同，不可当作服务端完整召回。v2 `ready_on` 包含总数、COUNT DISTINCT、LEFT JOIN/orphan 和 revision；legacy 探针只测 count/join 部分，完整 `memory_fts_is_ready` 还查 metadata 和 memories 总数，共 3 个语句（metadata 不存在时提前返回）。`memory_lexical_revision` 每次获取连接并调用 ready_on，连接开销不在本探针内。

`t14-sql-readiness` 退出 0，Node v24.22.1 / SQLite 3.53.4；在构建完成且尚未开始 history 测试编译时顺序采样。单位毫秒，p50/p95 为排序后第 50/95 个样本；每次计数断言通过：

| 行数 | v2 ready_on p50 / p95 | legacy count/join p50 / p95 |
|---:|---:|---:|
| 1,000 | 0.8427 / 1.3128 | 0.8507 / 1.4935 |
| 10,000 | 12.3849 / 15.2671 | 12.3762 / 15.2104 |
| 100,000 | 148.4952 / 165.5053 | 147.6982 / 169.8078 |

完整日志包含 600 个测量样本、SQL 和计划；每次探针调用发 1 个 SQL 语句。观察到本微基准随数据量增长的成本，不能直接外推真实请求时延、实际扫描行数或优化收益。

实际适配器调用链为 `memory_store.rs::load_fts_recall_channel` → lexical revision/readiness → FTS 查询/降级；`recall_memories_for_context` 则还会进入 `recall_fts_memories` 和连续性记录读取。下面补充实际 Rust 路径；服务/模型入口的可信 owner 绑定、完整召回融合、真实 Team 授权和实际扫描行数仍未动态覆盖，不能用局部查询过滤代替这些结论。EXPLAIN 只表示计划。

### 实际 Rust SQLite 适配器补充

[memory-runtime.rs](probes/memory-runtime.rs) 使用公开适配器 API，在临时 WAL 文件库按生产安装路径建 schema，CTE 生成 1k/10k/100k 条合成记忆并写 v2 FTS。固定 local owner、Workspace scope、workspace=m0-synthetic、query=needle、revision=2；另一个 owner 和另一个 workspace 各有一条匹配正文，断言只能返回本工作区的 P314 唯一记录。其余内容均为合成 garden 文本。未修改产品源码/计数路径。

配方：adapters default/full + local-embeddings（不启用 web-test-fixture）、test profile 的依赖、探针 opt-level=0/debuginfo=0；SQLx SQLite **3.46.0**。不能与 Node SQLite 3.53.4 的内存库直接作性能优劣比较。各组 20 次预热、100 次测量；包含 tracing observer 与质量断言开销。`t14-memory-probe-compiler3` 退出 0；`t14-memory-runtimer3` 退出 0、365.422 秒。900 个实际样本全部满足断言。

| 行数 | lexical revision p50 / p95 ms | FTS 通道 p50 / p95 ms | 存储层完整召回 p50 / p95 ms |
|---:|---:|---:|---:|
| 1,000 | 2.1843 / 3.8614 | 3.0226 / 5.3297 | 23.6439 / 27.8769 |
| 10,000 | 24.7137 / 30.1580 | 26.5369 / 32.2191 | 228.6090 / 256.1713 |
| 100,000 | 267.1607 / 274.7181 | 240.1682 / 272.2386 | 2089.0113 / 2228.0286 |

每次操作记录的 SQLx 完成查询事件数分别恒为 **1 / 2 / 4**，返回行数分别恒为 **1 / 2 / N+1**；原始日志保留每个样本的计数和首样本全部 SQL/事件。完整召回的连续性查询按 owner/scope 读取 N−2 条记录，加两次 readiness 各一行及 FTS 一行，100k 时共 100,001 行。这是实际返回/物化量证据，**不是 SQLite 扫描行数**；事件数也不包含 SQLite/FTS 的内部触发语句。真实路径的 SQLx 记录点依据本机依赖源码 `sqlx-core-0.8.6/src/logger.rs::QueryLogger::finish`（rows_returned 与 sqlx::query 事件），未把 planner 估值当实际计数。

首次 rustc 构建混用 dev/test tracing（E0053/E0277），第二轮虽编译通过但误选 SQLx 宏构建用 host Tokio，运行退出 101（requires a Tokio context）；两者为测量工具问题，分别保留 `t14-memory-probe-compile` 与 `t14-memory-runtimer2`，不计产品失败/性能样本。经 `t14-probe-test-deps` 同 profile 构建、按 Cargo 依赖指纹匹配，r3 成功；`t14-probe-binding-validation.json` 记录探针 SHA256、目标指纹 SHA256，验证新的严格选择器与实际 r3 参数完全一致。

复跑（从仓库根、依赖缓存齐备的同一环境）：先执行 `t14-probe-test-deps.json` 中 `cargo test ... --features local-embeddings --test sqlite_memory_runtime_smoke --no-run` 的完整命令，仅建测量依赖，不算测试通过；再执行 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs/plans/v0.24.0/evidence/m0/probes/run-memory-runtime.ps1 -Suffix <新的唯一标识>`。脚本以测试目标 Cargo 指纹为根匹配所有 extern，不能按文件时间混选 host/target 库；保存完整 rustc 参数与对应日志。[capture.ps1](probes/capture.ps1) 为共同日志捕获器。大 target/二进制不入库。

M3-T2 前置：扩展到 MemoryService/真实授权入口及实际召回融合，固定上述配方和数据，加入实际 SQLite step/scan counter、分配归因与服务返回质量；保留原适配器配方作同条件对照。Rust 探针已有查询事件/返回行数，不能把尚缺的扫描、堆和服务端计数填成已测。

## 历史补充及堆分配

100k 历史用例需要 `--features local-embeddings` 和 `ZEN_V0223_HISTORY_EVAL_OUTPUT=<隔离输出目录>`；原计划不带这些条件可能过滤到 0 个测试，已记录执行裁定。运行过滤后必须核对实际用例数和 4 组查询各 20/100 样本。此用例测 runtime_events/history store，不替代 memory readiness/召回指标。

`t14-history-100k` 退出 0，实际 1 passed / 0 failed / 0 ignored / 12 filtered，执行 79.98 秒；命令含首次 test profile 编译共 843.892 秒。seed 1,963ms，projection 76,138ms，索引 100,000/100,000；每组 20 次预热和 100 次采样，返回唯一末尾证据的断言通过：

| 查询 | p50 / p95（ms） |
|---|---:|
| 末尾证据 | 1.475 / 3.252 |
| source_digest | 1.415 / 2.862 |
| 指纹 source_digest | 1.534 / 2.937 |
| 为什么需要核对末尾证据？ | 3.312 / 5.113 |

完整结果 `logs/t14-history-output/history-performance.json`。该工具报告数据库相关文件 163,528,936 bytes、peak_rss_bytes 22,949,888；Windows 实现在 support/v0223_semantic_live.rs:551 调 K32GetProcessMemoryInfo，返回整个测试进程生命周期的 peak working set，不能作为堆上界。`bins/zen-agent-cli/benches/output_baseline.rs` 测 formatter 和本地 fixture，不作为 parser/服务启动数据。

Windows 自带 WPR 10.0.19041 的 profiles 有 Heap，WPA 位于 `D:/Windows Kits/10/Windows Performance Toolkit`。本轮尚未建立 Rust 分配栈归因及嵌套值/String spare capacity 的容量测量；没有实际堆上界证据。RSS/working set 即使可取得也只能单列。M3-T2 需先建立进程专属 heap tracing、采样与导出/归因配方，再运行同一检索/句柄场景；不得把 RSS 或对象表面大小当成缓存堆容量。

## T1 出口约束

01–03 的消费者、依赖、调用链和 Port 证据与上述性能配方共同构成基线。`t14-sample-verification.json` 重新读取实际日志，核对 CLI 90、SQL 微基准 600、Rust 适配器 900、history 400 个测量样本及退出码，预热另计。Linux 依赖树已补齐；Linux 构建/部署、release、真正增量重编译、完整服务/模型计数、实际扫描行数和堆分配仍未验证。后续可据明确配方补测，不能声称跨平台通过或获得特定优化收益。
