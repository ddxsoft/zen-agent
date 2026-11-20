# M2-T1 fold、validation 与 semantic 纯测试迁移

日期：2026-11-20；起点 `8e8e61b7`。主工作区顺序实施，无子代理。原生产算法保持，本批将16项纯测试迁到各自模块的 `#[cfg(test)] mod private_tests`，并保留公共 workflow 集成场景。

## 场景与消费者对照

| 原位置 | 新位置与原场景 | 导出处置 |
|---|---|---|
| `frontier_fold_smoke.rs` 的5项 | `fold.rs::private_tests`：字节确定性／最新事实、Unicode／敏感内容拒绝、已存 base 安全扫描、可信 legacy 范围、精确预算与差1拒绝 | 删除 `fold_frontier_summary_for_test`、`FrontierFoldInputForTest`；删除无消费者的 `FrontierFoldOutputForTest`、`FrontierFoldErrorForTest` |
| `frontier_candidate_validation_smoke.rs` 的5项 | `validation.rs::private_tests`：完整消息／工具／协议开销重测、estimator／工具目录错误拒绝、工具元数据／系统片段保留、收益／硬限／保护消息拒绝、完整请求实质缩小 | 删除 `validate_frontier_candidate_for_test`、`FrontierCandidateValidationInputForTest`、`FrontierCandidateValidationDecisionForTest` |
| `v0192_m5_semantic_fact_projection_smoke.rs` 的3项 | `semantic_facts.rs::private_tests`：事件 allowlist 与精确来源范围、原始／范围外事件不提升、非法／未知 typed 值不分享 | 连同下一行迁移后删除 `project_semantic_fact_seeds_for_test`；删除无外部消费者的 `SemanticFactProjectionError` 根导出 |
| `v024_frontier_fact_retention_smoke.rs` 尾部3项纯测试及其 `event` fixture | `semantic_facts.rs::private_tests::retention_tests`：敏感／非法输入不提升、引用溯源／去重／默认不分享、危险约束显式错误 | 前述 semantic 函数的最后一组直接消费者迁入；同文件4项公共 workflow 测试、模型替身及其 fixture 保留 |

共删除9项库级导出，未以行数或测试数量代替消费者审阅。活动消费者扫描覆盖 `crates`、`bins`、`scripts`、`packaging`；8项 alias 零命中，`SemanticFactProjectionError` 只在所属生产模块内保留定义和使用。旧计划及证据快照不改写。

原 fixture、输入、断言、边界与错误期望保留。validation 的两个 estimator 调用直接使用原 wrapper 内完全相同的 `CharFallbackContextUnitEstimator.estimate_request`，planner 调用改用内部路径。纯测试模块之间通过直接私有入口调用，没有新增生产测试导出。semantic 的两组 `event` fixture 保持原样，使用嵌套模块避免混淆。

Frontier 内部无消费者的 fold 输出／错误和 semantic 错误重导出同时删除；具体返回类型仍在所属模块定义。`semantic_fold/assemble.rs` 和 planner 仍消费 validation，故 Frontier 内部三项 validation 重导出继续保留。保留的4项公共 workflow 正文及 fixture 与起点逐段核对，仅整理顶部 import 和格式；3个模块的生产前缀与原源码格式化参考完全一致。

## 核心验证

共同前缀：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`。

| 日志 | 目标与实际结果 |
|---|---|
| [mutation RED](logs/t13-frontier-fold-validation-semantic-red.log) | `--lib private_tests -- --test-threads=1`：临时移除 fold delta 字节上限、保护消息 subsequence 检查、semantic 来源范围上界；exit101，13 PASS／3 FAIL，分别在越界1字节、缺失保护消息、范围外 model event 提升处失败；不是编译错误 |
| [unit GREEN](logs/t13-frontier-fold-validation-semantic-green.log) | 恢复全部原算法，完成消费者／导出清理后，同一目标 exit0，16 PASS／0 FAIL／0 ignored；没有重复运行已通过且未改动的 selection／materialize 9项 |
| [public workflow](logs/t13-frontier-fold-validation-semantic-workflow.log) | `--test v024_frontier_fact_retention_smoke v024_t11_constraints_and_tool_fact_survive_fold -- --exact --test-threads=1`：exit0，1 PASS／0 FAIL，另3项过滤；使用实际 SQLite 和公开 session submit、捕获模型请求，验证工作区／网络约束、P314工具事实、完整尾段和持久历史保留 |

最终17项独立核心场景通过，全部非零发现。原输入／断言、生产前缀、保留 workflow 正文对照及源码／日志 SHA256 见 [manifest](frontier-fold-validation-semantic-manifest.json)。4个受影响文件的定向 rustfmt 检查和 `git diff --check` 通过；已有 deprecated／未使用依赖／共用 fixture warning 保留，不扩大为额外清理。

本次 workflow 使用确定性捕获模型替身及原有16MiB观察线程栈，不构成默认生产线程栈证明；不声称进行了新的真实模型 QA、完整模式矩阵、Linux／Team 或全量回归。作者自审按用户不使用子代理的要求执行。M2-T1 尚需其余消费者及跨包契约出口审阅，父任务完成计数不增加；M1-T4.4 继续延期。
