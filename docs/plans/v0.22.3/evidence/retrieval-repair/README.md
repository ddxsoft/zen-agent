# 检索效果修补原始证据

日期：2026-10-31。详见[验证记录](../../2026-10-31-zen-agent-v0.22.3-retrieval-repair-validation-notes.md)。

- [v1](v1/summary.json)：首轮文件51/60、历史39/60；277次组件通过、1次组合夹具竞态失败。源码绑定为该轮实际代码，原始失败保留。
- [v2](v2/summary.json)：最终279次组件执行/265个不同测试名通过；最终只有answer_quality=unverified，整体未通过。Windows符号链接子断言因1314跳过1组，Rust ignored=0。
- [development](development/)：文件/历史/疑问词/节选RED→GREEN、组合故障诊断与等待夹具修正、dev诊断、对比脚本及实际输出。
- [test-results.json](test-results.json)：测试命令对应结果、性能与边界；[static-checks.json](static-checks.json)：静态检查、旧183个归档及源码/模型复核；[SHA256SUMS.json](SHA256SUMS.json)：本目录所有文件摘要（不含清单自身）。

v1/v2各自完整保存原始结果、逐题JSONL、源码绑定、组件摘要、实际命令及全部日志。`component-sha256.json`是最终资格聚合前的输入清单，`execution.json`另在聚合后补入资格失败，不能把该清单误当作整个归档摘要；整个归档以本目录SHA256SUMS.json为准。

没有回答轨迹人工复核，不构成真实回答质量或发行资格。旧M0/M1/M2/M3证据保持原样。未包含模型或二进制副本，精确身份见model-artifacts/provenance及既有锁；不改实际profile或重启用户服务。
