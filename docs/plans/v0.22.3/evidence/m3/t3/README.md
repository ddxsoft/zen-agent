# M3-T3 反馈工具、人工入口与报告证据

日期：2026-10-30–31。master，基线2b690ca1；主工作区顺序执行，无子代理。M2/M3改动未提交。

最终301次定向执行/301个不同测试名通过，无失败；1个既有帮助快照生成辅助用例按原标记忽略：core 14、domain 8、adapters 116、client 3、app 120、service 27、service-unit 1、cli 12。[test-results.json](test-results.json)记录完整命令、测试名、平台与边界；八份`*-final.log`对应最终源码。四份`*-red.log`保留实际未就绪行为；初始产品日志中的两个夹具预期错误不列作额外产品RED。兼容清单/帮助的前置失败、一次protoc DLL环境失败单独归档，不作为效果或性能证据。

[source-state.json](source-state.json)绑定当前Rust、增量proto/help、依赖锁和既有冻结输入；不把旧任务源码快照误作当前源码。[static-checks.json](static-checks.json)记录格式、diff、分支/版本和实际profile开关；[SHA256SUMS.json](SHA256SUMS.json)绑定本目录产物，旧归档摘要复核详情见test-results。旧归档保持原样。

交付模型固定AgentObservation的Write工具、Read报告、本地固定UserFeedback的RPC/CLI、默认关闭配置和有界维护。实际listener/peer与session/search/root/version共同验证；诊断失败开放，显式写失败不假回执，超时用同request_id重试核对。报告使用/引用不等于正确性，旧版本标签不转移。

真实文件/SQLite/本机gRPC和脚本模型覆盖产品链；CLI正例使用wire夹具；远程负例使用生产validator与transport扩展夹具。没有真实模型回答、物理磁盘满、跨主机、Linux M3、整版240题或最终性能资格。history80仍14/60；实际feedback未启用、服务未重启。M3-T4/T5及整版验收待做，implementation_complete=false、release_ready=false。

配置和命令示例见[M3验证记录](../../../2026-10-30-zen-agent-v0.22.3-m3-validation-notes.md)。
