# M2-T4 消息引用与原文回读证据

2026-10-30，基线 `2b690ca1`，`master` 主工作区，顺序执行、无子代理；M2 尚未提交。父目录 T1/T2 及相邻 T3 归档保持原样，本批 source-state 绑定 T4 实际源码。

最终 119 次定向测试执行通过：domain 6、store 48、App 52、既有 guard/audit 12、history80 执行器 1，无 failed/ignored/skip。App 的授权与回读两个私有模块目标重复执行相同的 5 项引用及 7 项 cancellation 用例，因此总执行数含 12 次重复；`test-results.json` 单独记录不同用例数。完整 App 目标在常规 Windows 进程环境运行实际 junction，没有绕过断言。

行为 RED 分别记录：5 项未实现 read、1 项未实现返回前来源核验、6 项搜索未签发消息引用。`t4-return-boundary-red.log` 为实际权限故障：来源检查结束后收紧目标权限，旧页仍成功返回。增加 commit 前的授权复查后纳入最终回归。owner 的 Serialize 编译错误已修正，不将编译错误当行为反例。

本批验证随机消息引用和分页句柄、跨 session/task/进程重放拒绝、类型隔离、单调时钟 TTL、批量配额预留/commit/drop、权限收紧、来源删改、Unicode/emoji/JSON 转义连续分页、0/10 邻域、巨型邻居读取预算、秘密源、全文 guard、Review/异常、检查期间取消、受阻长邻居跳过后继续读取。source receipt 不序列化，Debug 不输出原载荷，App 最终结果清除 receipt。SQLite 返回边界检查比较原事件完整字节，不第二次物化正文。

history80 本轮使用真实 SQLite 搜索，结果 JSON 与 T3 逐字节一致：Hit@5=14/60、nDCG@5=0.20833、15 项关键精确题漏召回、10/20 无答案题返回非空。这仍是既有召回缺口，不是产品质量验收；没有模型回答轨迹。冻结语料、标签、模型锁及上一批日志/摘要未修改。

归档日志仅转为 LF 和单个结尾换行；JSON 保留评测器原始字节。原始捕获保留在忽略目录 `target/v0223-eval/m2`。`source-state.json` 记录真实源码/冻结输入摘要，`SHA256SUMS.json` 校验本目录材料。

T4 只完成私有组件。T5 的默认关闭配置、后台投影与清理、工具注册/调度/审计、外层总 timeout/cancel、结束/关闭时引用物理回收和模型消费因果证据尚未实施。100k 搜索 p95、Linux M2、整版回答质量均未验收；暂有尚无生产消费者的私有接口 dead-code 提示。详见[实施记录](../../../2026-10-30-zen-agent-v0.22.3-m2-validation-notes.md)。
