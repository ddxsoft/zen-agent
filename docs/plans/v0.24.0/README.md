# v0.24.0 架构收敛与减法重构

2026-11-22 执行进展：**M1 按 T4.4 延期进行阶段收尾，M2 全部七项父任务（M2-T1 至 M2-T7，7/7）与 M3 全部六项父任务（M3-T1 至 M3-T6，6/6，14/14 工作包）均已完成阶段出口审查（全版 20/21，仅 M1-T4.4 的 Team 试点现场验收延期）**。M1 实际计数仍为 15/16 工作包、4/5 父任务；T4.4 不记通过。后续任务仍遵循依赖及渠道限制，见 [M1 收尾与准入裁定](evidence/m1/15-conditional-closeout.md)、[M2-T7 有证据清理与 M2 阶段出口](evidence/m2/44-t7-evidence-backed-cleanup-and-m2-exit.md)、[M3-T1 缓存收敛与堆上界](evidence/m3/01-t1-handle-cache-convergence.md)、[M3-T2 记忆查询与 FTS v2](evidence/m3/02-t2-memory-query-and-fts-optimization.md)、[M3-T3 作业执行与恢复](evidence/m3/03-t3-job-execution-and-recovery.md)、[M3-T4 DTO 映射精简](evidence/m3/04-t4-dto-mapping-streamlining.md)、[M3-T5 Mobile/Team HTTP 兼容](evidence/m3/05-t5-mobile-team-http-and-data-compat.md) 与 [M3-T6 线程栈测量及 M3 阶段出口](evidence/m3/06-t6-thread-stack-measurement-and-m3-exit.md)。发布标志保持 false。

日期：2026-11-17；执行更新：2026-11-22。状态：**M0 基线出口通过，父任务3/3；M1 4/5、工作包15/16；M2 阶段出口通过，父任务7/7；M3 阶段出口通过，父任务6/6（14/14工作包），全版20/21 项（M0–M3）**。M1-T1/T2/T3/T5已完成，T1.2核心及真实QA完成，T4.4延后；详见[M1执行证据](2026-11-18-v0.24.0-m1-execution-evidence.md)。用户确认未发布新项目、无历史兼容需求，以 `5c72a0ec` 当前数据/配套客户端基线起步；保留新增写入/撤销、不重放未知效果的回退演练已完成。M2 7/7 与 M3 6/6 已完成出口审查，T4.4 的 Windows 与 Linux x86_64 核心已通过，Team 试点现场延期。见 [Linux 补验](evidence/2026-11-22-linux-follow-up.md)。

审评基线 f8e51cc4；原设计源码基线 00d7a7c7，两者 crates/、bins/ 无源码差异。执行时记录实际 commit。Cargo 0.20.0-alpha.1，implementation_complete=false、release_ready=false。

## 版本定位与开发次序

项目定位与开发取舍见 [仓库 README](../../../README.md#开发定位)。本页记录 v0.24 的执行范围、阶段出口和验证证据。

本版优先修复上下文、记忆及已承诺能力，再按消费者逐项收敛纯透传和装配重复，保持数据、安全、协议及部署契约。按 **M0 → M1 → M2 → M3** 推进，本版收口后再推进 [v0.22.4 日常编程代理](../v0.22.4/README.md) 等新特性。

工作区同时支持个人本地服务和 10–20 人团队单机节点；保留团队权限、配额、审计与沙箱 fail-closed。删行数、包/trait/缓存/表数量、映射缩减比例、提速比例和移除 16MiB 配置均不作为硬出口。

M2 当前执行见 [可实施计划](2026-11-19-v0.24.0-m2-implementation-plan.md) 和 [首批测试保护证据](evidence/m2/01-test-protection.md)。T1.1/T1.2 已提交；[T1.3 schema 基线](evidence/m2/02-schema-baseline.md)已修正并通过3项核心场景，[C07文档worker边界](evidence/m2/03-document-process-boundary.md)已补保护与登记，[sandbox-init登记](evidence/m2/04-init-registration.md)已迁移，[Session通用进程边界](evidence/m2/05-session-process-boundary.md)已补保护与登记，[Repository bundle](evidence/m2/06-repository-bundle-boundary.md)已补可移植保护与登记，[C07测试模块归属](evidence/m2/07-process-module-cfg.md)已修正，静态进程专项28项通过；[C01首批消费者收敛](evidence/m2/08-dependency-count-consumers.md)已完成5项核心验证，[Operator reader保护](evidence/m2/09-operator-reader-protection.md)已接替两个丢弃计数及三项字符串断言，6项核心场景通过；[C03 Frontier保护](evidence/m2/10-frontier-contract-protection.md)已迁移历史接线冻结并通过9项核心检查；[Frontier私有测试](evidence/m2/11-frontier-private-tests.md)已迁回9项场景并删除6项无剩余消费者的导出，10项核心检查通过；[fold／validation／semantic纯测试](evidence/m2/12-frontier-fold-validation-semantic-tests.md)已迁回16项原场景、收敛9项库导出，17项核心检查通过；[跨包契约审阅](evidence/m2/13-cross-package-contract-review.md)已明确C01–C35保留／替代与剩余消费者，并修复C11深层源码漏检，10项CLI门禁核心检查通过；[planner私有测试](evidence/m2/14-frontier-planner-private-tests.md)已迁回5项原场景、收敛2项无消费者导出，7项核心检查通过；[semantic preflight测试](evidence/m2/15-semantic-preflight-private-tests.md)已迁回7项原场景、替换无生产调用的校验副本并收敛4项库导出，9项Rust核心及清单契约通过；[Memory quality矩阵](evidence/m2/16-memory-quality-private-tests.md)已内聚原场景／fixture并收敛2项库导出，4项核心检查通过；[tool projection测试](evidence/m2/17-tool-projection-private-tests.md)已迁回3项原场景至adapters并移除app测试转发器／结果类型，5项核心检查通过；[ecosystem mapper保护](evidence/m2/18-ecosystem-mapper-private-tests.md)已内聚原纯测试、补齐未知／空值与真实RPC保护并删除测试转发导出，3项核心检查通过；[剩余导出首轮审计](evidence/m2/19-unused-root-exports.md)已删除13个无消费者根别名、保存259项引用清单并通过2个目标编译，未重复运行旧用例；[仅源码消费者审阅](evidence/m2/20-source-only-consumer-review.md)已完成18项处置（删除7函数／4根导出，保留11项实际消费者）、修正HTTP测试fixture重复打开数据库，4项核心场景通过；[replay纯测试](evidence/m2/21-replay-private-tests.md)已迁回11项原场景／26处断言、收敛7项根导出，12项核心检查通过；[breaker纯测试](evidence/m2/22-breaker-private-tests.md)已迁回5项原场景／20处断言、收敛8项根导出，按限定范围通过6项核心检查；[上下文估算／renderer测试](evidence/m2/23-context-estimator-renderer-private-tests.md)已内聚8项原场景／36处断言并移除2项无消费者根导出；[candidate测试归属](evidence/m2/24-candidate-private-tests.md)已迁回5项纯场景／41处断言、保留1项组合场景／4处断言并收敛2项根导出，限定6项核心检查通过；[prompt section测试](evidence/m2/25-prompt-sections-private-tests.md)已内聚6项原场景／17处断言及3个专用fixture、收敛3项根导出，限定7项核心检查通过；[compression纯测试](evidence/m2/26-compression-private-tests.md)已内聚8项原场景／44处断言、收敛5项根别名，限定9项核心检查通过；[LLM compaction breaker测试](evidence/m2/27-llm-compaction-breaker-private-tests.md)已迁回4项原场景／18处断言及专用fixture，收敛5项根导出，限定7项核心通过并完成悬空导入清理后的编译确认；[pressure guard／reduction stage纯测试与零引用导出](evidence/m2/28-pressure-reduction-private-tests.md)已内聚16项原场景／66处断言、收敛20项根导出，限定19项核心通过；[on-demand recall转发器与memory／scheduler纯测试](evidence/m2/29-memory-scheduler-private-tests.md)已移除 `MemoryAppService` 3项重复 `*_for_test` 转发、内聚20项纯场景／84处断言、收敛16项根导出并退役 `scheduler_time_semantics_smoke`，限定26项迁回单测与集成核心通过；[剩余组合夹具、dependency_count、grpc_smoke历史失败与告警保留／交接台账](evidence/m2/30-retained-fixtures-and-handoff-ledger.md)已完成259项M0候选最新快照（74项零引用／16项仅源码或cfg(test)／169项tests命中）、13处 `dependency_count`、28项 `grpc_smoke` 历史失败及26项 `dead_code` 警告的逐项归口；[M2-T1完整出口审查](evidence/m2/31-t1-exit-closeout.md)已完成 `zen-agent-app --lib`（393通过／4既有环境限制／2忽略）、`runtime_architecture_smoke`（236通过）与 `app_smoke`（3通过）最终核验及跨包门禁零源码漂移确认，M2-T1父任务完成；[M2-T2批A Profile解耦](evidence/m2/32-client-profile-config-decoupling.md)、[批B Keyring与adapters穿透剥离](evidence/m2/33-client-keyring-and-adapters-secrets-boundary.md)与[批C特征统一及出口审查](evidence/m2/34-t2-package-boundaries-and-exit-review.md)已完成全客户端／终端 `normal` 后端依赖清零、`adapters/protected-secrets` 剥离、CLI dev `local-embeddings` 关闭、4个边界包证据化保留与全工作区编译核验，M2-T2父任务完成；[M2-T3批A-1至批E及出口收尾](evidence/m2/40-t3-session-stewardship-and-exit-closeout.md)（证据[35](evidence/m2/35-t3-memory-domain-convergence.md)–[40](evidence/m2/40-t3-session-stewardship-and-exit-closeout.md)）已完成全部非渠道请求域纯透传消除（累计164个 `RuntimeArchitecture` 透传、4个 `RuntimeCoordinator` 只读重复转发与5个内部重复转发，退役 `runtime_architecture_learning_delegates.rs`）与6个大型服务16个无环职责子模块拆分，M2-T3父任务完成；[M2-T4显式依赖组合与Store审计](evidence/m2/41-t4-dependency-composition-and-store-audit.md)已完成全量Store消费者/事务/生命周期矩阵审计、显式依赖组（`StorageRepos` / `RuntimeAdapters` / `RuntimeBootstrapContext`）替代24泛型33位置参数装配、6个故障注入测试builder去重与 `FaultInjectingAutonomyStore` 237行强制 `StewardshipStorePort` 清理、独立 `SemanticMemoryIndex` 注入与零 `adapters→app` 边验证，M2-T4父任务完成；[M2-T5上下文编排、故障隔离与Wire](evidence/m2/42-t5-context-orchestration-and-wire.md)已完成容量/ContextGuard、LLM Compaction、Frontier Store与Semantic Fold（6元组作用域）四故障域独立注入恢复验证、`preparation.rs`/`pipeline.rs` 公共编排抽取与零消费者 `compute_context_planning_shadow` 退役、`context_evidence_wire.rs` 分节纯映射模块化与领域 `parse_canonical` 复用及8192B根预算/防绕过脱敏回归，M2-T5父任务完成；[M2-T6审批语义与安全恢复](evidence/m2/43-t6-approval-semantics-and-safe-recovery.md)已完成五维正交审批语义/旧新映射/Role×Risk×Scope矩阵、`StructuredApprovalContinuation` 与 `SealedToolBinding` 及 `scoped_process_continuations_v1` 持久化恢复、临时 staging 密码学重建与漂移取消及执行中未知效果拒重放闭环，退役全部 `__zen_*_binding` 魔术键与内存 `pending` map 并保留 `approval_migration.rs` 活跃职责，M2-T6父任务完成；[M2-T7有证据的清理及M2阶段出口](evidence/m2/44-t7-evidence-backed-cleanup-and-m2-exit.md)已先建守护后退役 31 份零代码 CLI 占位文件、收紧 `constrained_process_descriptor` 为 `pub(crate)` 并迁回 3 项纯单测、同步拆分后 `tool` 源码契约，并按 T4.4 延期与活跃职责门槛保留 `http.rs` / `filesystem_broker` / `approval_migration` / fail-closed 本地执行器，完成 M2 七项出口核对（M2 7/7、全版 14/21；M1-T4.4 延期、M3 待实施，不宣称全版完成或发布就绪）。

## 文档入口

| 文档 | 用途 |
|---|---|
| [整体架构审评](../../architecture/2026-11-17-zen-agent-architecture-overdesign-and-overlap-review.md) | 统一规模口径、生产消费者取证、风险边界及优化优先级 |
| [Linux 小团队部署评审](../../architecture/2026-11-23-zen-agent-linux-team-deployment-review.md) | 小团队试点缺陷、修复顺序、实机验收和原生后端立项条件 |
| [重构设计方案](../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md) | RD01–RD09 修订决策、保留职责、候选优化与迁移约束 |
| [里程碑与任务台账](../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-development-milestones.md) | M0–M3 出口、21 项任务依赖、验收矩阵和真实执行记录 |
| [实施计划](2026-11-17-v0.24.0-architecture-convergence-implementation-plan.md) | 每项文件范围、契约、步骤、验证命令、回退与旧任务映射 |
| [M0 可实施任务计划](2026-11-17-v0.24.0-m0-implementation-plan.md) | 11/11工作包完成；父任务3/3，后续产品任务独立验收 |
| [M1 可实施任务计划](2026-11-18-v0.24.0-m1-implementation-plan.md) | 将M1五个父任务拆为16个顺序工作包；文件/接口、RED→GREEN、故障恢复与阶段出口明确；15/16包完成，T4.4平台待补，T1.2已完成，T4.4按用户要求延后 |
| [M2 可实施任务计划](2026-11-19-v0.24.0-m2-implementation-plan.md) | 七项结构收敛父任务全部完成出口审查（M2 7/7、全版 14/21，证据 01–44） |
| [M3 可实施任务计划](2026-11-21-v0.24.0-m3-implementation-plan.md) | 六个父任务（M3-T1–T6）、14 个顺序工作包（`M3-T1.1`–`T6.2`）全部完成阶段出口审查（M3 6/6、全版 20/21，证据 `evidence/m3/01`–`06`） |
| [执行证据与出口审查](2026-11-17-v0.24.0-execution-evidence.md) | 环境/命令/原始日志、R01–R07复现、支持/迁移/平台矩阵及后续交接；产品红测与未验证项保留 |
| [v0.23.1 验收报告](../../architecture/v0.23/v0.23.1/2026-11-16-zen-agent-v0.23.1-acceptance-report.md) | S0–S3 既有成果和前置基线 |

## 阶段范围

| 阶段 | 任务数 | 核心交付 | 出口重点 |
|---|---:|---|---|
| M0：基线与决策校正 | 3 | 消费者/normal+all 依赖/性能基线、回归矩阵、支持及迁移决策 | 删除候选（含 `http.rs`）逐项核实；跨包源码/allowlist 门禁与基线失败建档；数据/入口兼容与回退明确 |
| M1：正确性与核心能力 | 5 | Frontier 事实保留、模型授权正文、语义接线、daemon 和后台能力 | 真实入口鉴权/循环与 `RUNNING` 崩溃恢复可验收；Team 分区一致、operator 契约、授权、预算、降级及历史回读保持 |
| M2：结构收敛与公共机制 | 7 | 等价测试、逐包依赖、逐域拍平、Builder、上下文/审批公共机制、已证实清理 | 跨包源码/allowlist 保护先于旧断言退役；剥离 `adapters` 穿透；独立语义索引、故障域、权限维度和迁移职责保持 |
| M3：专项兼容迁移与测量 | 6 | 缓存、查询、作业、DTO、HTTP、线程栈分别验收 | 堆预算、FTS 全表扫描、恢复/结果未知、Team/Mobile HTTP 与前端兼容、5 处 16MiB 栈平台证据齐备 |

任务 ID 已从旧版 12 项重新分配，不能继续执行旧删除清单；对照表位于实施计划末尾。当前没有工期承诺，M0 出口后按范围、容量和兼容成本重估。

## 启动与完成规则

M0已从 `fa72497c` 建立执行证据，按用户要求在当前master顺序执行，无worktree/子代理，产品源码与Cargo未修改。用户范围决定及[当前格式恢复演练](evidence/m0/12-new-project-recovery.md)补齐后，M0出口通过；M1前置已满足，但M1各项仍需保护/修复/验证，不由基线完成推断产品通过。

活跃 filesystem_broker、approval_migration、Frontier 保护状态及 Wire 校验职责不能整块删除。兼容层按“补保护→建立兼容→切换→验证恢复/回退→满足窗口后删除”退役，并记录负责人、条件与期限。

每项任务须有真实命令/场景、环境、commit、结果和日志。21 项均有可审阅处置、阶段出口及适用平台/集成证据通过后，才能宣称本版完成；候选优化可凭证据保留现状，核心承诺未满足或环境未验证仍是缺口。发布另遵循既有流程，不由文档状态推导 release_ready。

已执行的检查、测试和恢复演练见执行证据。Team 试点现场仍待验收，`implementation_complete=false`、`release_ready=false`。

## P1 测试接口迁移

- `RuntimeArchitectureSnapshot::dependency_counts` 已移除。枚举已装配服务时使用 `service_names`。跨 crate 的依赖方向由 CI 中的 `business_crate_boundaries` 检查，读取 Cargo 解析后的依赖图。
- `TaskAppService::remember_approval_decision_for_test` 已移除。需要旧审批记录的测试，应通过与应用共用数据库的 `ApprovalRequestStorePort` 准备数据。现有用例给出了完整写法。 [审批回归测试](../../../crates/zen-agent-app/tests/tool_approval_runtime_smoke.rs)
- 直接引用 `RuntimeTestBuilder`、内存审批覆盖或受限进程夹具的外部测试，应在开发依赖中为 `zen-agent-app` 启用 `test-support`。服务端受限进程夹具和 `integration_test` 数据准备模块通过 `zen-agent-service` 的同名 feature 提供。仓库内的相关集成测试由开发依赖自动启用。
- `RuntimeBuilder::with_session_skill_deps` 仍接受分别注入的提案、状态、确认及运维端口。SQLite 默认装配通过 `SessionSkillStorePort` 共用一个端口，确认继续使用存储层的原子操作。
