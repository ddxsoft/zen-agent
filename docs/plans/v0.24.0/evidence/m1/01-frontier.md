# M1-T1 Frontier 执行证据

起点 `7c547de5f2dfbb792060ffe74df2d05894990cfb`，master 主工作区、顺序执行、无子代理。M0 原始证据不修改。命令元数据和对应未提交源码快照位于 [logs](logs/)；快照 SHA256 绑定每次运行，不把起点 commit 当作修复源码。

## T1.1：有来源的事实投影

- `t11-red-01`：2 tests，1 PASS / 1 FAIL；真实 app/fenced SQLite/实际模型请求在 12 轮压力后缺少 `EARLY_RULE_A_NET_OFF`。与 M0 R01 缺失一致。
- `t11-red-02`：来源/去重用例实际失败，用户事实数量 0，期望 2。
- `t11-green-01`：3 PASS，但不足以证明发生折叠；自查发现最终请求仍保留原始消息。未将其计作折叠验收。
- `t11-red-03`：加强 store 检查时发生 fixture 类型编译错误，不计行为 RED；`t11-red-04` 修正后为 2 PASS / 2 FAIL，分别是没有真实提交 Frontier、敏感约束被投影为空历史引用。
- `t11-diagnose-01`：3 PASS / 1 FAIL，5 次 NotTriggered、10 次 SummaryBudgetExceeded。临时 stderr 诊断仅存在该次快照，已移除；保留不含载荷的结构化决策 debug 日志。
- `t11-green-02`：4 PASS。真实提交投影包含规则及 P314；最终实际模型请求 2 条消息，System 含 `ZEN_AGENT_DETERMINISTIC_FRONTIER_V1` 和规则，User 含最近保护输入；原始历史可回读。
- `t11-regression-01`：bounded 6 PASS；compression 67 PASS / 1 FAIL，保留 M0 已知 cargo 摘要膨胀断言；cargo 随后停止，不能声称余下目标已运行。
- `t11-final-01`：五目标联合回归 **86 PASS / 0 FAIL / 0 ignored**，exit 0；bounded 6、compression 68、fold 5、既有安全投影 3、新用例 4。cargo 摘要回归修复通过，新增实际请求与提交投影断言通过。

实现保持公开函数签名。用户指令/决策与已提交助手决策保留引文、真实序号和来源；安全工具结果只读取现有 sanitizer envelope 的 scalar 结果字段，不回退原始 `output_json`，文字标记为不可信工具观察。内容摘要 key 去重相同事实，冲突引文保留各自来源；逐轮 guard 测量仅保留最新状态，重复运行事实去重。原有 2048-byte delta / 4096-byte projection 硬限不变，溢出拒绝候选。

敏感约束返回固定、无原文的显式错误；app 不再吞错后生成空的成功摘要。普通敏感/畸形片段、未提交助手 delta 不晋升为事实。引文 key 为 `quoted.*`，不是 `shareable.*`：词法过滤不构成外部语义处理的隐私授权，未知引文走确定性降级。

必要范围调整：修复 mandatory compression 回归中 cargo summary 四个缺失元数据字段被写成 null、令摘要大于原文的问题。只省略 absent/null 字段，保留实际 workspace/path 来源值及所有原断言。无历史发布兼容迁移要求。

测试使用 synthetic CaptureModel，16 MiB observer/Tokio 栈，证明请求构造和持久化；不证明真实模型问答质量、默认生产栈或 Linux/Docker。T1.2 尚未验收，父任务 T1 及整个 M1 均不计完成。

按用户禁止子代理的要求完成作者自审，核对来源/去重、原历史、敏感错误传播、工具不晋升、摘要硬限与 cargo 实际来源字段；未新增公共 `_for_test` API、未削弱断言。`git diff --check` 通过。T1.1 完成，下一包 T1.2；父任务仍 0/5，M1 工作包 1/16。
