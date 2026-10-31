# M3-T1 反馈存储与聚合工程证据

日期2026-10-30；master，基线2b690ca1，M2/M3修改未提交。详见[实施与验证记录](../../../2026-10-30-zen-agent-v0.22.3-m3-validation-notes.md)。

新增合同、原pool五表、版本及完整owner绑定、模型/人工来源区分、幂等反馈、去重使用事件、100k容量及TTL/500行清理、20组/16KiB有界报告和默认关闭的内部服务。auth摘要与完成事件ID为内部字段；模型输入不能指定origin或workspace，不存正文/查询/自由备注。报告样本数和dropped完整性另列，不把消费/引用计数叫正确率。

最终105次执行通过，无失败或ignored，命令与分目标计数见[test-results.json](test-results.json)。七份RED均为实际修补前行为；不宣称RED使用了最终快照。最终[source-state.json](source-state.json)绑定源码、依赖锁及既有冻结输入，[SHA256SUMS.json](SHA256SUMS.json)绑定本目录证据。

容量测试实际创建100,000条元数据记录，批量夹具使用SQL；故障用SQLite ABORT注入，没有物理磁盘耗尽或断电实验。App服务用真实临时文件search/fetch获得摘要；服务gRPC只回归M2/既有检索。T2实际模型消费关联、T3模型工具与人工RPC/CLI未实施，内部user_feedback因尚无T3消费者保留一项dead_code提示；不将该结果称为无警告或反馈产品验收。

旧M0/M1/M2归档原样；history80质量缺口仍未解决。本轮没有真实回答质量或Linux M3资格验证，implementation_complete=false，release_ready=false。历史本地配置的开启状态未被本任务改写，SurfSense继续暂缓。
