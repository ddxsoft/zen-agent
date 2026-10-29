# M0 可评审证据

本目录记录当前主工作区的未提交实现，基线 HEAD、源码摘要、模型锁摘要及待验项见 [evidence-manifest.json](evidence-manifest.json)。源码摘要是实验时工作区文件字节的 SHA-256；跨平台换行改变源码字节时，应结合 Git diff 核对。语料、模型锁及本目录结果固定 LF。

| 证据 | 内容 |
| --- | --- |
| [旧版基线](lexical-v1-summary.json) / [逐题结果](lexical-v1-results.jsonl) | 恢复 HEAD 适配器逻辑后实际采集；修正了文件资料的分段落盘 |
| [当前词法结果](lexical-v2-summary.json) / [逐题结果](lexical-v2-results.jsonl) | 相同冻结语料，memory/file 共 160 题；history 80 题明确未实现 |
| [Windows 模型实验](model-probe-windows.json) | 真实本地推理、相关性、内存及 native 中止；后续禁网验证见用户确认记录 |
| [Linux 模型实验](model-probe-linux.json) | 同一模型锁，已在独立网络空间禁网运行 |
| [测试统计](test-results.json) | 每轮最终 GREEN 和预期 RED 的实际发现数，重跑不累计为覆盖率 |
| [环境](environment.json) | 两平台工具链、CPU、可用内存口径和 Linux 网络空间 |
| [坏文件 CLI](m0-t3-negative-results.json) | 损坏模型与缺 tokenizer 均非零退出，没有成功报告 |
| [评测脚本反例](m0-t1-script-negatives.json) | 缺模型或未实现模式明确非零退出 |
| [人工复核确认](human-review-confirmation.json) | 用户确认语料及模型锁人工复核完成；绑定冻结文件 SHA-256 |
| [Windows 禁网验证确认](windows-network-verification-confirmation.json) | 用户确认禁网验证完成；具体执行方式及原始日志未提供 |

2026-10-29，用户确认“语料及模型锁已经人工复核”。确认记录绑定[来源与题目](../../../../crates/zen-agent-app/tests/fixtures/v0223_retrieval/holdout.json)、开发集、故障目录、[标注 manifest](../../../../crates/zen-agent-app/tests/fixtures/v0223_retrieval/manifest.json)及[模型锁](../../../../packaging/embeddings/v0.22.3/model-lock.json)的实际摘要。未补写用户没有提供的审核人姓名、人数或审核过程。

冻结 manifest 中的审核状态、原始实验 JSON 和先前确认记录保留采集时内容；当前状态以最新确认记录及 evidence-manifest 为准。用户于 2026-10-29 针对 Windows 进程禁网验证确认“已经验证”；该项按用户确认完成，不补写未提供的执行方式、联网反例或原始日志。语料审核不等于 M1–M3 回答轨迹正确性或效果门槛已验收。模型锁本身保持原始字节，继续匹配两平台探针报告；[许可证与操作说明](../../../../packaging/embeddings/v0.22.3/README.md)同步更新状态。

完整命令、读数含义和状态见[验证记录](../2026-10-29-zen-agent-v0.22.3-validation-notes.md)。当前 `m0_acceptance_complete=true`，生产语义索引尚未实现；`implementation_complete=false`、`release_ready=false`，改动未提交。
