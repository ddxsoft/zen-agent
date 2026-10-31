# M2 T1 / T2 存储投影证据

基线 `2b690ca1`；2026-10-30，Windows 主工作区，顺序执行、无子代理。当前 M2 未提交。

最终测试 59/59：domain 6，store 33，access 20；其中 history access 目标包含 8 项历史授权和 7 项既有 cancellation 用例，另有 5 项入口策略回归。store 包含 7 项历史投影、14 项原事件存储和12项M1向量存储回归。源码和语料摘要见 source-state.json。

RED 单列：contract/store 初始日志是 API 缺失编译失败；discovery 是真实 4 项失败；runtime-identity 是实际对象重放反例 1 项失败。junction 常规环境测试成功；受限环境最初禁止创建 junction，详见验证记录。最终 access 全目标在常规进程环境运行，没有 skip/ignored。

日志只规范化为 LF 和单个结尾换行，原捕获保留在 target/v0223-eval/m2。source-state 记录本次工作区实际字节，后续源码变化不应改写历史证据。命令和范围边界见 ../../2026-10-30-zen-agent-v0.22.3-m2-validation-notes.md。

未验收：T3搜索、T4引用/回读、T5产品工具、history80及100k搜索p95、Linux M2、物理断电/磁盘耗尽。10万事件仅为真实分页完整性测试。
