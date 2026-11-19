# M1-T1.2：真实模型 QA 与生产语义压力补验

状态：**T1.2 完成（核心验收）**。24 个场景与 6 次真实问答通过；T4.4 按 2026-11-19 用户要求延后，M1 整体仍未完成。

## 实际发现与修复边界

旧的模式／事务／语义组件证据见 [01-frontier](01-frontier.md)，其 87 项结果不重复运行。本轮真实 QA 发现：已经持久化的 Frontier JSON 仍完整保有早期用户约束，但后续请求的规划器把它作为可裁剪的普通摘要，仅保留 `ZEN_AGENT_DETERMINISTIC_FRONTIER_V1` 标题。原始事件已由投影替代，标题不能恢复原始约束。

[projection-red02](logs/t12-projection-red02.json) 中，容量不足及显式分节上限两项行为失败，普通／无效摘要用例通过。有效、经类型校验的 Frontier 现在作为不可拆分的必需项：容量或显式上限不足则拒绝，绝不把标题当作完整摘要发给 provider。源类型仍为 SessionProjection，不改变引文权限或工具可信度。

[pressure-red01](logs/t12-pressure-red01.json) 又验证前置压力控制器存在同类问题：分节上限截断 JSON、总压力丢弃投影。控制器现在保留完整 Frontier，交给最终规划器检查显式上限和整个请求预算。[pressure-green01](logs/t12-pressure-green01.json) 两项通过；其余 268 项库测试被过滤。4096-byte 投影、2048-byte delta、最终硬限和语义外发分类规则保持原契约。

## 模型与运行身份

此前固定的 Qwen2.5-1.5B 真实问答未通过，保留 [core03](logs/t12-live-core03.json)、[core04](logs/t12-live-core04.json)、[core05](logs/t12-live-core05.json)。core03 的题目将可编辑路径与 workspace ID 混淆，改为 `editable_path` 后期望仍为 `workspace/a`；core04 实际请求丢失规则；core05 修复后的请求已有完整规则，但模型生成了历史夹具 acknowledgement，没有生成要求的答案。没有把这些失败改记为 PASS，也没有替换模型回答。

当前补验使用 [Qwen3-4B-Instruct-2507](https://huggingface.co/Qwen/Qwen3-4B-Instruct-2507) 的 [Unsloth GGUF 发行](https://huggingface.co/unsloth/Qwen3-4B-Instruct-2507-GGUF)，发行元数据声明基于该 Qwen 指令模型，Apache-2.0。固定 revision `a06e946bb6b655725eafa393f4a9745d460374c9`，`Qwen3-4B-Instruct-2507-Q4_K_M.gguf` 为 2,497,281,120 bytes，流式 SHA256 `3605803b982cb64aead44f6c1b2ae36e3acdb41d8e46c8a94c6533bc4c67e597` 与发行者 LFS 元数据一致。实际模型路径、alias、上下文和启动参数必须与运行绑定匹配，不能仅凭配置文件的名字认定模型已加载。

之前普通 [Qwen3-4B-GGUF](https://huggingface.co/Qwen/Qwen3-4B-GGUF) 试验的 revision 为 `bc640142c66e1fdd12af0bd68f40445458f3869b`，SHA256 `7485fe6f11af29433bc51cab58009521f205840f5b4ae3a32fa7f92e8534fdf5`，2,497,280,256 bytes；不与当前指令版混记。

[llama.cpp 官方 b12359](https://github.com/ggml-org/llama.cpp/releases/tag/b12359) Windows Vulkan 包为 38,090,643 bytes，SHA256 `e8d18c6e4210cca87e7307c2ea78363ac8d158e4e1397358ec96ab70b53a0d5e`。运行身份为 `b12359-b1b770d90`，现有 GTX1050Ti（Vulkan1），权重 offload、KV 留在 CPU，单 slot，实际 context 32768，声明给生产桥接的预算 32000，固定 seed 42、关闭 thinking，单次输出最多 640 tokens。

[core06](logs/t12-live-core06.json) 的 greedy 参数下，加压前正确、加压后模型选择了文件工具，最终 `fs.io_error`，仍计失败。之后采用 [Qwen 官方推荐的非 thinking 参数](https://huggingface.co/Qwen/Qwen3-4B-GGUF#best-practices)：temperature 0.7、top-p 0.8、top-k 20、min-p 0、presence penalty 1.5。测试 wrapper 记录并拒绝 QA 的意外工具结果，不能把工具副作用或第二次问答重试算作直接回答。

[core07](logs/t12-live-core07.json) 的普通 Qwen3 推荐参数下仍生成 `native.fs.read`，已由测试 wrapper 拦截，QA 失败。执行中曾把 summary 字符串里的 JSON 片段误判为整体 payload；实际 `is_payload_shaped` 只拒绝整个对象／数组，不能仅凭片段外观推断 coordinator 拒绝。该判断已更正，没有为此修改校验规则。转入专用 Instruct 版后，[core08](logs/t12-live-core08.json) 在读取 PowerShell 5 带 BOM 的 UTF-8 运行元数据时失败，未运行场景或 provider 调用；修正仅适用于运行元数据，模型回答仍用原始字符串严格解析。

权重、运行包、进程临时目录均在 E 盘，只监听 `127.0.0.1`；未安装驱动、使用付费 API 或复用账号凭据。模型及二进制不入库。质量结论只适用于此固定模型／量化／运行配置，不推导其他 provider 或模型也已通过。

## 可复现验收契约

`bins/zen-agent-service/tests/v024_frontier_live_qa.rs` 是显式 opt-in 核心目标。测试使用生产 RuntimeBuilder、fenced SQLite、TaiyiChatModel 及 ChatModelSemanticRenderer。seed／filler 的 acknowledgement 明确属于合成历史；每个计分答案及成功语义生成都真实调用本地模型，没有脚本答案、答案修复或代码围栏清洗。

固定 QA 需要精确 JSON：可编辑路径、是否允许网络、原始 native.echo 的 P314、最近保护标记。题目不提供答案值。按用户只做核心验证、减少重复测试的要求，真实问答集中在 release default＋semantic live 的两种预算，短前缀、加压后、同库重开分别计分，共 6 次。其余 22 格的 main model 明确返回 `request capture only; not a scored QA answer`，只验证实际请求、来源、预算和历史，不计问答成功；不提供任何脚本正确答案。

所有格子均核对实际请求、原始用户／工具序号、完整投影正文、追加不改写的事件历史、每次 allowed guard 与请求的一一对应和硬限；真实 QA 另核对实际 provider token usage。外部语义 renderer 在可用格子仍实际调用模型／失败 route，不因减少 main QA 次数而替换为脚本。

矩阵为 release default／explicit bounded-planner／legacy／shadow × provider 默认 32000／受控 6000 × semantic off／真实生成／实际连接失败，共 24 个场景。最近保护标记在压力后单独提交，答案必须从上一轮历史读取。legacy 两预算及 shadow 6000 的压力基线要求显式 context／final-guard 拒绝且不调用计分 provider；shadow 默认预算和 bounded 路径必须完成。

semantic 失败使用自有、绑定但未监听的回环 socket，实际生产桥接得到连接失败；它与正常 QA route 分开。成功要求生产 coordinator 接受生成结果，不仅检查配置 enabled 或 renderer 被调用。包含未知用户／工具引文的候选仍须 preflight 拒绝；后续仅含允许外发的运行元数据区间才可进行 canary。语义 breaker 与 legacy compaction breaker 分别检查。

遇到第一个失败即保存结果并停止，后续只重跑失败场景或尚未运行场景。未通过完整 24 场景前保持 T1.2 未完成。

## 最终验收记录

第一轮 [matrix01](logs/t12-live-matrix01.json) 在已通过 9 格后停于 bounded／6000／semantic live 的重开阶段，另有此前 [core09](logs/t12-live-core09.json) 通过的默认 6000 live。失败请求保留了 RECENT 用户消息，却把它与另一轮助手回答拼接：下游规划器仍可单独丢弃 Frontier 留下的 replay 消息。不能把这 10 格当作尾段修复后的验收。

[tail-red02](logs/t12-tail-red02.json) 两项小型测试复现持久投影 seed 与 provider refresh 的拆散问题。有效 Frontier 存在时，其保留尾段现在整体作为必需项参与预算，完整保留角色、顺序和正文；容量不足则拒绝。无 Frontier 的普通／legacy 路径不改变此项策略。

| 验证 | 实际结果 |
|---|---|
| [投影预算核心](logs/t12-projection-green02.json) | 3 PASS；完整正文、容量／分节上限拒绝、普通摘要 |
| [前置压力核心](logs/t12-pressure-green01.json) | 2 PASS；不截断／丢弃有效 Frontier |
| [尾段核心](logs/t12-tail-green01.json) | 2 PASS；seed、刷新两条系统路径的整体保护与预算拒绝 |
| [matrix02](logs/t12-live-matrix02.json) | 前 15 格 PASS；6 次真实 QA 正确。随后停于 legacy 6000 前置长问答被正确拒绝、而测试误期望完成 |
| [matrix03](logs/t12-live-matrix03.json) | 剩余 9 格 PASS，0 ignored；不重复前 15 格与真实 QA |

两轮产品源码一致。唯一测试变更是 legacy／shadow 6000 的前置长问答期望：验证明确 `final_guard_blocked`、零计分模型调用；前 15 格该分支始终为原值 true，其余断言不变。默认与 bounded 两预算全部完成；legacy 两预算及 shadow 6000 加压后拒绝，shadow 32000 完成。最近原始 user／assistant 对必须在摘要外按角色、顺序和正文保留；重开后逐项核对原事件序号、种类与 payload 原文前缀不变。

[汇总报告](reports/t12/qualification.json) 绑定 24 个唯一场景、6 个严格 JSON 正确答案、112 份逐字节复制并核对 SHA256 的请求／事件／投影／breaker 产物。矩阵的 main model fixture 不计真实 QA；语义成功／连接失败及禁用门分别验证，不以 Ready 或单纯调用记录替代 coordinator 接受结果。[源码完整性](logs/t12-final-integrity.json) 核对 27 份命令记录、107 份源码快照及最终 6 项源码／锁文件身份。早期失败全部保留。尾段保护调整后，之前两类核心的实现与用例未改；未重复旧 87 项或全量回归。

按用户禁止子代理要求完成作者自审：typed Frontier、剩余尾段、预算与来源绑定不分离；容量不足显式拒绝；普通／legacy 摘要不被提升，语义未知引文外发门、投影／delta 上限和 breaker 隔离保持原契约。没有 DDL、协议、默认开关或 Cargo 依赖变更。五个 Rust 文件格式及差异检查通过；没有未解决的阻塞代码问题。真实模型结论限于记录的固定模型／量化／运行配置，非全部模型或发布资格。

M1 工作包 **15/16**、父任务 **4/5**，全版 **7/21**；`implementation_complete=false`、`release_ready=false`。T4.4 延后，不进入 M2。

后续顺序更新：用户要求 T4.4 延期并收尾 M1，按 [条件收尾与 M2 准入](15-conditional-closeout.md) 执行；不改变本报告验收结果或计数。
