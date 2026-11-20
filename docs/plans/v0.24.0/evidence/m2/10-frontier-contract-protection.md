# M2-T1.3 C03 Frontier 契约与历史接线冻结

日期：2026-11-20；起点 `966949d6`。主工作区顺序执行，无子代理；本批只改架构测试，不改生产算法、模式、存储、预算或公开 API。

## 旧断言与等价保护

原 `v0191_m2_frontier_planner_is_pure_and_not_product_wired` 和 `v0191_m3_frontier_commit_is_bounded_and_not_product_wired` 混合了两种职责：planner/materializer 不依赖存储、模型、时钟、随机身份，以及 submit/tool-loop 不能出现某函数调用字符串。后者是早期“尚未接线”的历史布局约束；当前真实路径已经经 `run_bounded_frontier` 包装接入，原测试名称与四条否定断言不能证明生产没有使用 Frontier。

先实测下列既有行为保护，再删除四条 submit/tool-loop 中 plan_frontier／commit_frontier_with_recompute 的字符串否定；测试分别改名为 `v0191_m2_frontier_planner_and_materializer_keep_pure_boundaries`、`v0191_m3_frontier_commit_keeps_bounded_deterministic_coordination`。原 planner/materializer 的 ContextProjectionStorePort、await、Uuid::new_v4、now_utc、ModelProviderPort 禁止项，以及 coordinator 的显式身份／时间输入和 MAX_CONFLICT_RECOMPUTES=2 保护全部保留。

| 行为 | 精确断言／保护 |
|---|---|
| 相同完整输入规划两次 | 完整 candidate 相等；覆盖区间、checkpoint delta、system 投影和受保护 current user 保持 |
| 两次冲突后成功 | CAS=3、重算=2、同一个 ledger 消耗页数=2 |
| 第三次仍冲突 | ConflictExhausted，CAS=3、重算=2，没有第四次盲写 |
| breaker 读失败、commit 错误、拒绝、无 candidate、ledger 用尽、reload 失败 | 保留既有具体决策、次数、错误分类与预算断言，不靠源码字符串推定运行结果 |
| 已有胜者覆盖 frozen target | 不加载、不重算 candidate、页数消耗0 |

## 当前核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness `-- --test-threads=1`，单例另带 `--exact`。

| 日志 | 目标与实际结果 |
|---|---|
| [determinism](logs/t13-c03-determinism.log) | `--test frontier_planner_smoke planner_returns_identical_candidate_for_identical_complete_input`：exit0，1 PASS |
| [commit-bounds](logs/t13-c03-commit-bounds.log) | `--test frontier_commit_coordinator_smoke`：exit0，5 PASS |
| [covered-winner](logs/t13-c03-covered-winner.log) | `--test bounded_frontier_workflow_smoke recompute_stops_without_loading_when_winner_covers_frozen_target`：exit0，1 PASS |
| [pure-planner](logs/t13-c03-pure-planner.log) | 架构目标内新 planner/materializer 纯边界单例：exit0，1 PASS |
| [pure-commit](logs/t13-c03-pure-commit.log) | 架构目标内新 commit 有界输入边界单例：exit0，1 PASS |

合计9项核心场景通过，全部非零发现。无生产变化，采用先运行等价行为、后调整测试冻结的顺序；没有重跑全量回归或真实模型矩阵。

## M1 真实入口证据沿用范围

与 M1 补验提交 `ba602878` 比较，Frontier planner/materializer、commit、bounded workflow、submit/tool-loop 接线，以及 M1 修复的 candidate/context_pressure/prompt_sections 等相关生产路径无差异，原 service live QA 测试也未变。具体路径、SHA256 和 changed_paths 记录见 [manifest](frontier-contract-manifest.json)。

因此沿用 [M1-T1.2 原始证据](../m1/14-frontier-live-qa.md) 中已限定的真实 submit/tool-loop、预算、事实／完整尾段、重启和故障隔离结论，含原24格矩阵与6次真实 QA；不将旧运行时间冒充此次重跑，不把 request capture 场景称为评分 QA，也不扩大为当前全软件／全平台通过。

本批没有移除仍被组件集成测试使用的 Frontier 测试 alias、输入类型或替身契约。纯函数测试继续内聚和导出收敛需逐个消费者迁移，不能先隐藏仍有使用者的 API。M2-T1 尚未整体完成，下一步继续私有测试／测试导出与跨包保留／替代出口审阅；T4.4 仍延期。
