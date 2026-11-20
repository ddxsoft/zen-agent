# M2-T1 跨包契约保留与 C11 递归保护

日期：2026-11-20；本批起点 `05c9d3e1`，M2 比较起点 `a55d9019`。主工作区顺序执行，无子代理。输入为 [M0 C01–C35 映射](../m0/06-contracts.md)、原逐测试门禁清单与失败清单；本表记录具体保留和替代去向，不授权后续批量删除。

## 契约处置

| 映射 | 当前保护／本批处置 | 后续变更门槛 |
|---|---|---|
| C01 | [扩展元数据](08-dependency-count-consumers.md)及[operator reader](09-operator-reader-protection.md)已用行为接替3个丢弃计数及其对应字符串断言；runtime snapshot 的身份、拓扑、13行计数与 session-skill 等消费者继续保留；channel 计数未删 | T3/T4 按每域的真实事务、一次调用、独立 store 和生命周期核对，不能按新数字替换旧数字；渠道行为仍受 T4.4 限制 |
| C03 | [历史接线冻结](10-frontier-contract-protection.md)只退役4条否定字符串，纯函数／显式输入／重算上限保留；[selection/materialize](11-frontier-private-tests.md)和[fold/validation/semantic](12-frontier-fold-validation-semantic-tests.md)原纯测试已内聚；剩余 planner／bounded／semantic 组合测试导出有活动消费者，保留 | 逐消费者迁移；沿用 M1 证据须明确原始执行范围，不扩大为新 QA |
| C04/C05 | [递归越层保护](01-test-protection.md)、Port object-safe／Send-safe／公共 API 编译契约保留 | 修改依赖与入口时验证当前 feature/target 下的图与编译；文本规则不冒充完整 Rust 名称解析 |
| C06 | 其余 app 架构断言默认全部保留；旧 facade 已不存在而提前 return 的历史测试不能算当前行为覆盖 | T3/T4 修改某方法前按原测试逐条配对授权、事件、事务、取消和错误，不整删布局类测试 |
| C07 | [28项静态进程专项](07-process-module-cfg.md)已闭合；精确 allowlist、调用数量、拒绝反例与私有进程保护保留；本批无生产进程或扫描器修改 | 新进程／移动调用须重新审查 argv/env/权限/失败并精确登记；Windows 证明不代替 Linux 镜像／进程树行为 |
| C10 | `cli_dispatch_boundary_smoke` 的入口归属、dispatch 不格式化、output 不发 RPC、无根命令重复规范化等原断言保留 | T7 或入口调整先提供一次 dispatch/RPC 与输出／错误职责保护；本批不移动生产 CLI |
| C11 | 原门禁只读取 dispatch/launch/output/args 一层目录，嵌套 `.rs` 可漏检；本批以4个子树的深层输入反例补递归扫描，保持原3个禁用词与原仓库断言 | 保留输入集中在根 capture 的边界；词法守卫不是 AST／别名／宏分析，不声称完全静态证明 |
| C12 | `v0.18.0-m2-cli-root-boundary.txt` 的 entry、Cli::parse、completions、zen-cli-runtime、OutputSink 等 fixture 原样保留 | root/nested help、输入、退出与默认栈／原16MiB栈证据充分后，才在归属任务改具体布局 |
| C13 | canonical_execution 的 conversation/session/task、resource、ops/config 三组禁旧根 fallback 原样保留 | 代表请求和一次 canonical dispatch 先验证，再改路径；不重新引入第二套业务链 |
| C14 | validator 的14条串行命令、jobs=1、非零发现、7项检查、restore_failure 及不并行要求全部保留，脚本未改 | 校验器的零发现／任一失败／restore_failure 行为覆盖先于版本／文本布局调整 |
| C15/C16 | TUI 单向包依赖、一次 launch、无嵌入终端／子进程、旧 runtime 路径和符号退役断言保留 | T2 normal/all 图、实际启动／异常恢复／旧 flag 行为与打包消费者先于包装包合并 |
| C20 | gRPC root/子模块2200行、子模块至少8个的原布局规则保留，本批未调整 | M3-T4 实际 RPC route/owner/状态码/流/分页/取消及安全投影保护先于布局退役 |
| C21/C22 | skill preview/daily/recommendation、unified ingress 的 mapping-only 规则及其余 RPC 行为断言保留；没有隐藏或删除跨包消费者 | 修改 transport 时运行对应公共 RPC 目标；fixture 前置未达断言不能算已覆盖 |
| C30 | ACP normal/dev、SDK 边界、有界队列／背压／取消；TUI-app/presentation 的纯呈现与脱敏规则保留。ACP/presentation 已有递归源码扫描，与本批 CLI 缺口作对照 | T2 记录 normal/all/feature 图；文本 manifest 规则不等于传递依赖证明，不能因 dev service 存在误判生产边 |
| C31 | CLI 输出／退役／呈现安全目标保留：stdout/stderr/退出归属、canonical 输出、旧 UI flag 拒绝、敏感内容不进投影 | T7/M3-T6 对受影响输入／输出与终端恢复定向验证，不用路径调整删除责任 |
| C32 | init 协议／bundle、Docker control／prepare／seam／snapshot 的逃逸、未知字段、资源、quiesce→Exit→export 顺序继续保留；此前登记调整只覆盖其记录范围 | Linux 镜像内进程／子孙退出与导出屏障仍需真实证明；T4.4 未放行 |
| C33 | service artifact/release 与 CLI format gate 保留；本批未改 manifest/lock/包/镜像/部署身份，现有 `0.20.0-alpha.1` 不因设计名称 v0.24 自动改写 | 版本升级与发布身份单独授权／验证，历史文档不是新增发布承诺 |
| C34/C35 | docs/unified ingress、skill、安全 Wire 以及其余配置/SQL/schema/签名/实际资源读写断言默认保留；fixture 内容等于行为输入，不统一视为源码布局 | 触及具体符号或资源前按原领域输入、未知值拒绝、授权、预算、无宿主执行／无副作用保护逐项审阅 |

本批开始时核对8个跨包门禁／fixture 文件与 `a55d9019` 无差异：TUI-app dependency、CLI dispatch/canonical/validator 与 root fixture、TUI crate boundary/retirement、service grpc。只有 CLI dispatch 的 C11 扫描在本批修改，其余7文件仍无差异。文件清单、SHA256 和差异范围见 [manifest](cross-package-contract-manifest.json)。这证明所列文件的源码保留，不能解释为它们全部重新运行通过，也不覆盖所有传递依赖或运行时行为。

此前迁走的 `frontier_selection_smoke`、`frontier_materialization_smoke`、`frontier_fold_smoke`、`frontier_candidate_validation_smoke`、`v0192_m5_semantic_fact_projection_smoke` 在活动 crates/bins/scripts/packaging Rust／脚本／JSON／manifest 中零命中；原计划和历史证据快照保持原样。剩余测试导出继续依实际消费者处理。

对 CLI/TUI/ACP/presentation 的源码／manifest、service grpc 源码和串行 validator 脚本另做 `a55d9019` 差异核对，本批无生产变动；具体范围记在 manifest，不扩大为全仓生产源码相同。

## 剩余消费者的具体去向

| M0 指定符号族 | 现消费者／实现位置 | 当前处置 |
|---|---|---|
| `plan_frontier_for_test` | `frontier_planner_smoke` 的5项纯规划测试；真正实现 `frontier/planner.rs` | 已按[证据14](14-frontier-planner-private-tests.md)迁回 planner 私有单测并删除函数 alias；`FrontierPlanInputForTest` 等实际使用类型仍供 semantic runtime/assembler/support 组合测试使用，保留到其消费者迁移 |
| `prepare_semantic_request_for_test` | `v0192_m5_semantic_preflight_smoke`；真正实现 `semantic_fold/preflight.rs`，同文件还测试 extractor 与 dispatch binding | 已按[证据15](15-semantic-preflight-private-tests.md)迁回7项原场景，其中三组绑定输入改用真实renderer并断言模型零调用；提取接口的组合消费者仍保留，资格命令同步迁移，未隐藏实际使用能力 |
| `build_memory_quality_snapshot_from_rows_for_test` | `diagnostics_runtime_smoke::memory_quality_metric_matrix_counts_rates_and_percentiles`；实现 `app/services/memory.rs` | 已按[证据16](16-memory-quality-private-tests.md)内聚纯矩阵／fixture，删除2项无外部消费者导出；实际查询／rollup故障／advisory核心3项继续通过，gRPC metadata-only保护保留未重跑 |
| `reduce_tool_output_projection_for_test` | `compression_recovery_smoke`；app/reduction wrapper 实际调用 adapters 的 tool output compactor | 已按[证据17](17-tool-projection-private-tests.md)迁回3项纯投影场景至adapters；原规则／截断／脱敏断言、Port降级和真实提交raw truth保护保持，app无职责转发器／结果类型已删除 |
| `map_local_ecosystem_snapshot_for_test` | `grpc_smoke::grpc_maps_local_ecosystem_snapshot_without_client_side_truth`；实现 `grpc/ecosystem_event_mappers.rs`，由 grpc 根重导出 | 已按[证据18](18-ecosystem-mapper-private-tests.md)内聚原场景、补12处未知／空值／权限元数据断言与10处真实RPC断言，删除唯一测试转发器／根重导出；2单测+1RPC通过。handler／鉴权不变，本地RPC只证明权限投影一致性，不代替Team认证／跨租户证明 |
| runtime snapshot／其余候选 | app 与 service HTTP/gRPC 的装配／身份／共享 gate 消费者，以及 M0 的逐符号清单 | [证据19](19-unused-root-exports.md)已完成259个M0候选名称首轮定位并删除13个无消费者根别名；[证据20](20-source-only-consumer-review.md)已审阅18项仅源码消费者，删除7个无用函数／4个根导出并保留11项实际消费者，HTTPfixture修正后4项核心通过；[证据21](21-replay-private-tests.md)已迁回replay11项纯场景并收敛7项根导出，保留有组合消费者的解码状态类型，12项核心通过；[证据22](22-breaker-private-tests.md)已迁回breaker5项原纯场景并收敛8项根导出，限定6项核心检查通过，生产调用保持；[证据23](23-context-estimator-renderer-private-tests.md)已内聚估算／renderer8项原场景，移除无职责重测API及2项根导出，有实际组合消费者的估算接口保留；[证据24](24-candidate-private-tests.md)已迁回candidate5项纯场景，保留section规范化组合场景及实际使用的其他测试入口，收敛2项根导出，限定6项核心通过；[证据25](25-prompt-sections-private-tests.md)已迁回section6项纯场景与3个专用fixture、收敛3项根导出，7项核心通过，原真实提交／恢复源码保留；[证据26](26-compression-private-tests.md)已迁回compression8项纯场景、收敛5项根别名，保留stub组合消费者及实际类型，9项核心通过；[证据27](27-llm-compaction-breaker-private-tests.md)已迁回LLM compaction breaker4项纯场景及专用fixture，收敛3项根函数别名／2项根类型导出，实际orchestrator生产调用保持，限定7项核心通过并完成仅导入清理后的编译确认；[证据28](28-pressure-reduction-private-tests.md)已迁回pressure guard／reduction stage16项纯场景／66处断言、收敛14项根测试函数／6项根类型导出并将 `reduce_fixture_for_test` 收敛至 `#[cfg(test)]`，限定19项核心通过；[证据29](29-memory-scheduler-private-tests.md)已移除 `recall_memory_on_demand_for_test` 等3项 `MemoryAppService` 1行重复转发器（10处集成调用改走同名公开入口）、内聚memory privacy／hybrid recall gate／scheduler／stewardship 20项纯场景／84处断言、收敛16项根导出并退役 `scheduler_time_semantics_smoke`，限定26项迁回单测与集成核心通过；[证据30](30-retained-fixtures-and-handoff-ledger.md)已复跑259项M0候选全量清单（74项无引用／16项仅源码或cfg(test)／169项tests命中），并将剩余组合集成夹具、13处 `dependency_count`、28项 `grpc_smoke` 历史失败及26项 `dead_code` 编译警告逐项登记保留依据与T2–T7交接门槛 |

## C11 核心验证与边界

命令前缀：`cargo test --locked --offline -j1 -p zen-agent-cli --target-dir target/v024-m1/win10-x64-rust1991/default --test cli_dispatch_boundary_smoke`。先用嵌套反例单例（`input_capture_guard_rejects_nested_sources_in_every_guarded_subtree -- --exact --test-threads=1`）运行旧扫描器，[RED 日志](logs/t13-cross-package-c11-red.log)为 exit101、0 PASS／1 FAIL：实际空列表，预期4个深层违规路径；不是编译错误。补递归遍历后运行该目标全部10项（`-- --test-threads=1`），[GREEN 日志](logs/t13-cross-package-c11-green.log)为 exit0、10 PASS／0 FAIL／0 ignored／0 filtered，包含原8项和新增2项；原3个禁用词、仓库输入边界和其余断言保留。测试路径期望按操作系统原生分隔符构造。本批不运行整个 CLI/TUI/gRPC 回归，也不重复未变的 C07、Frontier 单测或真实模型矩阵。

保留 M0 gRPC 历史28项 FAIL 的原名和前置错误：[原始失败清单](../m0/logs/t22-failures.json)。其中显式 auth fixture 6项、fenced path 18项、bridge 凭据1项、verified backend 1项、catalog 数字1项、health startup 1项。本批未重跑，也不宣称当前仍失败或已修复；后续触及对应领域时先复现，不能跳过初始化或关闭鉴权以取得通过。

本批补齐 C01/C03/C07/C10–C35 的保留／替代处置审阅；后续经 [证据30](30-retained-fixtures-and-handoff-ledger.md) 与 [证据31](31-t1-exit-closeout.md) 完成剩余测试消费者归口与完整出口核对，M2-T1 父任务完成（M2 1/7，全版 8/21）。T4.4 继续延期，implementation_complete/release_ready 保持 false。
