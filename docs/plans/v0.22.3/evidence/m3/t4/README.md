# M3-T4 自动验收证据

2026-10-31，master主工作区顺序执行，无子代理。**自动部分完成，整体资格验收未通过**：最终12个组件249次执行/235个不同测试名通过，无失败/忽略；另1次最终验收因`answer_quality=unverified`失败。复核重复保留同一逐题摘要并再次拒绝放行。用户明确“暂无，先完成自动验证”，未提供240题回答轨迹独立复核。

- [v2最终聚合](v2/summary.json)、[逐题240结果](v2/results.jsonl)、[组件命令与测试](v2/execution.json)、[40故障](v2/faults.json)、[真实组合产品](v2/product.json)、[具名旧二进制迁移](v2/migration.json)是最终自动证据。
- v1保存首轮原始失败，包含SQLite busy夹具竞态与多行日志漏计，不能作为最终合格证据。development保存修正/重复、日志解析RED/GREEN、环境、兼容源码审计及构建来源；不补造未保留日志。
- [test-results.json](test-results.json)汇总实际统计、限制和复核结果；[static-checks.json](static-checks.json)记录最终静态检查；[human-review-status.json](human-review-status.json)只记录用户确认暂缺报告。
- [source-binding](v2/source-binding.json)绑定被测源码和输入，[component-sha256](v2/component-sha256.json)绑定复核组件，[SHA256SUMS.json](SHA256SUMS.json)绑定本归档全部文件（不含清单自身）。旧99份归档文件摘要继续保持不变。

记忆同义26/30，nDCG提升0.429661；文件29/60（中文0/30），历史14/60（中文0/30、混合0/15、关键精确缺失15）均如实保留。无答案非空检索不等于错误回答。真实嵌入与SQLite已测，聊天为脚本，仅验证生产工具因果链。性能为隔离store/index API的选择性查询，不是全链SLA；历史正文有界来自代码合同，非I/O计数。磁盘失败是SQL ABORT注入，非物理磁盘满。

兼容仅证明提交2b690ca1、二进制SHA `5813f4c3b5ed79a374d810c8da2c6e3cff0b533ef623810471facf91de07c569`与本轮数据库组合；其他旧版本需升级前备份。模型与二进制未复制入仓库。没有新增Linux M3、真实模型回答、跨主机或发行资格；实际profile未改、服务未重启、SurfSense暂缓，M2/M3未提交，版本不变。

完整结果与操作入口见[M3-T4验证记录](../../../2026-10-31-zen-agent-v0.22.3-m3-t4-validation-notes.md)。`qualification_passed=false`、`implementation_complete=false`、`release_ready=false`。
