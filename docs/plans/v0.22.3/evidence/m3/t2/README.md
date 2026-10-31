# M3-T2 搜索、读取、模型消费与最终引用关联证据

日期2026-10-30；master，基线2b690ca1，M2/M3修改未提交。见[实施与验证记录](../../../2026-10-30-zen-agent-v0.22.3-m3-validation-notes.md)。

最终156项执行/156个不同测试名通过，无失败或ignored，分组命令及用例名见[test-results.json](test-results.json)。tracking新增13项，覆盖真实文件/SQLite/RuntimeBuilder、流式与非流式、重试、取消、源修改/删除、诊断失败和持久最终事件失败；不使用真实回答模型评判知识正确性。原有流式/可靠性/取消/上下文证据38项亦回归。

搜索结果携带search_id，仅绑定已commit引用。消费从最终App请求的Tool角色、规范工具名、实际provider调用ID与消息完整SHA-256收据核对，成功请求后记录；引用在最终完成事件提交后绑定其真实UUID。不会把读取、消费、引用或正确性混为同一指标。元数据每session128、全局2048/8MiB、TTL15分钟，每句柄最多4份交付收据。默认关闭，App可显式注入；T3配置、工具、人工RPC/CLI及维护尚未实现。

六份RED为修补前实际行为，不冒充最终源码运行结果；其中超时反例为暂停时钟上的52ms，引用反例包含代码示例和重复读取的实际调用关联。最终[source-state.json](source-state.json)绑定源码、依赖锁与冻结输入，[SHA256SUMS.json](SHA256SUMS.json)绑定本目录证据。旧M2/M3-T1归档逐项校验，不拿历史源码快照对比已改源码。

50ms是诊断软I/O预算，非硬实时/native SQL中止保证；数据库整体不可写时持久dropped也可能失败，本地容量拒绝在运行时dropped中反映。故障注入使用SQLite ABORT，未做物理磁盘满/断电实验。引用解析仅支持既有形式及已测代码/转义边界，不能验证内容正确。仍保留一项等待T3调用方的user_feedback dead_code提示。服务测试只验证原链兼容，不构成T3产品验收。

history80仍14/60 Hit@5；未进行整版240题真实回答、Linux M3和完整性能验收。历史本地启用配置未改写，未启用反馈或重启服务，SurfSense暂缓。implementation_complete=false、release_ready=false。
