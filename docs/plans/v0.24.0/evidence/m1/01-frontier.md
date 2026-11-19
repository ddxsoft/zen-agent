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

## T1.2：模式、重开与故障（执行中）

`t12-red-01` 的故障用例通过，矩阵因误要求可选诊断字段必填而失败；修正为实际请求重算与最终 guard 数值相等。`t12-red-02` 的默认/显式 bounded 四组及重开均通过；legacy 允许既有压缩层投影，原测试误将其等同 Frontier 提交，修正为禁止 `deterministic_frontier_v1`。

`t12-red-03` 为新增测试错误转换的编译错误，不计行为 RED。`t12-red-04` 为 **2 PASS / 1 FAIL**：完整八组模式/预算及重开、实际 SQLite 事务故障通过；语义成功用例实际失败，生成摘要保留 `[fact:shareable.goal.primary]`，却丢失其 `deliver the canary` 正文。

| 模式 | provider window 默认预算 / 6000 受控预算 | 重开同库 |
|---|---|---|
| release default | 两组 COMPLETED，规则/事实/后缀保留 | 两组 COMPLETED |
| explicit bounded/planner | 两组 COMPLETED，规则/事实/后缀保留 | 两组 COMPLETED |
| legacy/planner-off | 两组 final_guard_blocked，无末轮 provider 请求 | 同样明确拒绝 |
| shadow | 默认预算 COMPLETED，6000 明确拒绝 | 同样结果 |

逐个实际 provider 请求与 allowed guard 一一对应，包含协议开销的估算值相同且不超过各自硬限。短前缀未触发 Frontier，压力后支持路径确有投影。默认预算用 512 次 filler 重复制造压力，6000 配方沿用 M0 的 128 次；均为 12 轮。

真实 fenced SQLite 注入 `AfterCheckpointInsert`：投影/checkpoint 同一事务回滚，store breaker 留证；未将失败候选当作提交。模式/重开/故障均检查原始历史可读。

语义修复保留已验证确定性 delta 的正文、稳定 key、原始来源范围，再补充生成摘要，重新经过原有 fold/最终 guard；空间不够则保留原确定性候选。`assemble.rs` 是实际缺陷位置，故纳入本包范围，而非仅修改计划预列的 preparation/pipeline 文件。语义成功与 provider/store 故障测试为组件证据，不能替代真实模型 QA 或声称未知引文已获外发授权。

`t12-green-01`：87 PASS / 0 FAIL。自审补齐安全运行元数据的类型保留后，`t12-final-01` 对最终源码再次运行全部五目标：**87 PASS / 0 FAIL / 0 ignored，exit 0**；bounded 6、compression 68、final guard 2、semantic fault 4、新 Frontier 7。作者自审代替子代理审查，原有保护断言全部保留。

真实模型问答 **NOT_RUN**，完整生产语义成功/失败压力交叉矩阵尚未验证；T1.2 不勾完成，父任务 T1 仍未通过，M1 保持未完成。T1.1 提交为 `7441e7da`；普通 GitHub HTTPS 推送多次失败（空响应、连接超时、连接重置），不等于远端已同步。


## T1.2 最新出口

2026-11-19：T1.2 核心与真实模型 QA 完成，24 个模式／预算／语义场景和 6 次真实问答通过，详见 [完整补验](14-frontier-live-qa.md)。此前未验证结论由本次实际证据补齐；旧 87 项未重复。M1 15/16、父任务4/5；T4.4 延后，整体未完成。
