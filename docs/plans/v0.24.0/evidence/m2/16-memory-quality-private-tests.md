# M2-T1 Memory quality 统计矩阵私有化

日期：2026-11-20；起点 `49e4eaca`。主工作区顺序执行，无子代理。按[消费者审阅](13-cross-package-contract-review.md)将 diagnostics 中的纯统计矩阵迁回实际实现所属模块。

## 场景和消费者

原 `diagnostics_runtime_smoke::memory_quality_metric_matrix_counts_rates_and_percentiles` 与仅供它使用的 `recall_row` fixture 原样迁到 `app/services/memory.rs::quality_tests`，直接调用私有 `build_memory_quality_snapshot_from_rows`。4行输入及7处原断言保留：样本4、skipped比例0.5、keyword fallback比例0.5、no_terms比例0.25、importance覆盖0.10、deposition接受0.40、paraphrase proxy大于0。原测试名称含 percentiles，但原断言没有百分位期望，本批不据此声称验证百分位算法。

删除两个没有其他外部消费者的根导出：`build_memory_quality_snapshot_from_rows_for_test`、`MemoryQualityStoreCounts`。构造函数、计数类型及其字段改为所属模块私有，实际 `fetch_workspace_memory_quality_snapshot` 仍按原样读取 store 和 deposition，再调用同一聚合实现。没有改变指标算法、时间窗口、workspace 归属、存储接口或 RPC/Wire。

旧纯测试及其专属 fixture／import 从 diagnostics 删除；其余整份测试源码与“只删除这两段和专属 import”的格式化参考完全一致。新 memory 全文件与“原生产源码仅收紧上述可见性＋原纯测试／fixture 仅替换导入／alias”的格式化参考完全一致，防止迁移夹带行为改变。

活动 crates/bins/scripts/packaging Rust／脚本／JSON 中，退役 builder alias 零命中；`MemoryQualityStoreCounts` 只在所属模块内定义和使用。公共 Port 的 `MemoryQualityRecallEvent` 仍有真实跨包消费者，保持原样。原 gRPC metadata-only 场景及生产 grpc 源码未变，本批不重复运行，也不把源码保留解释为新的 RPC 通过证据。

## 核心验证

共同前缀：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness `-- --test-threads=1`。

| 日志 | 目标与实际结果 |
|---|---|
| [RED](logs/t13-memory-quality-private-red.log) | `--lib app::services::memory::quality_tests::memory_quality_metric_matrix_counts_rates_and_percentiles -- --exact --test-threads=1`：临时漏计 keyword fallback，原占比断言实际0.0／预期0.5，exit101，0 PASS／1 FAIL；不是编译错误 |
| [unit GREEN](logs/t13-memory-quality-private-green.log) | 恢复真实统计实现并完成消费者／可见性收敛后，相同单例 exit0，1 PASS／0 FAIL／0 ignored，非零发现 |
| [retained runtime](logs/t13-memory-quality-private-runtime.log) | `--test diagnostics_runtime_smoke memory_quality_ -- --test-threads=1`：exit0，3 PASS／0 FAIL／0 ignored，分别为 synthetic events 的 workspace 归属、rollup 故障降级、vector readiness 仅 advisory 与原非目标源码边界；其余151项过滤，未运行全量 diagnostics |

最终4项独立核心场景通过。相关格式检查、消费者扫描、源码对照和 SHA256 见 [manifest](memory-quality-private-manifest.json)。原 gRPC 场景 `grpc_memory_quality_round_trip_is_metadata_only` 继续保留；本批未动它的 fixture、RPC 字段与安全断言，没有新增模型／网络／发布或真实环境验证。

按用户要求作者自审，不使用子代理；原有编译 warning 保留，不增加假读取压制。M2-T1 本项完成，剩余 tool output projection、service mapper、其他消费者处置及完整出口核对继续推进；T4.4 仍延期，父任务完成计数不增加。
