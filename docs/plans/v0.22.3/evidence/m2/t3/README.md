# M2-T3 历史搜索工程与评测证据

2026-10-30，基线提交 `2b690ca1`，`master` 主工作区，顺序执行、无子代理，M2 尚未提交。T1/T2 的上一批证据保留在父目录，其 source-state 描述当时源码，不改写为本批状态。

定向验证共 74 项：domain 6、store 41、access 26、history80 执行器 1，全部执行且无 ignored/skip。access 在常规 Windows 进程环境验证实际 junction。当前私有 search/引用接口尚未接入模型工具，因此存在 dead-code 提示，不声称无警告或全工作区测试通过。

行为 RED：`t3-search-red.log` 为 6 项实际 search setup-needed 失败；`t3-source-budget-red.log` 为首次回读未给返回边界复核预留预算、错误返回 3 条而非 2 条的单项失败。最终实现与回归见 `t3-final-*.log`。测试模块导入曾有编译错误，修正后通过；未将该编译错误计入行为 RED。

history80 实际调用 SQLite search，固定事件 ID/时间，连续两次逐题输出相同，见 repeat 日志与 hash。`history80-summary.json` 和 `history80-results.json` 是实际评测输出：有答案 Hit@5=14/60、nDCG@5=0.20833、关键精确题未命中 15 题、20 道无答案题中 10 题返回非空结果。中文有答案 0/30，混合语言 0/15，英文 14/15；测试通过仅代表评测执行及记录成功。

这份结果不满足产品效果验收。自然语言改写与正文不存在的语料族标识仍有召回缺口；未把 fixture ID/标题添加到消息正文，未修改冻结标签或门槛。没有模型回答轨迹，非空结果不能当成错误回答率。当前也没有历史 100k 搜索性能或 Linux M2 证据。

原始捕获位于忽略目录 `target/v0223-eval/m2`；归档日志仅转 LF 并保留一个结尾换行，JSON 保留评测器原始字节。`source-state.json` 绑定本批真实源码和冻结输入摘要，`SHA256SUMS.json` 校验本目录材料。M0/M1、父目录 T1/T2 的日志与摘要均保持原样。

T4 消息引用/原文回读和 T5 guard/audit/取消/配置/生产工具尚未实施。当前搜索游标的配额及租约不代表 read 引用或完整工具生命周期已交付。实现、命令与边界详见[实施记录](../../../2026-10-30-zen-agent-v0.22.3-m2-validation-notes.md)。
