# v0.22.1 网络检索与知识调用开发任务索引

日期：2026-10-10。验收更新：2026-10-28。状态：M0—M5 完成，18/18 开发结项；OFFLINE_CORE_PASS、PRODUCT_FIXTURE_PASS、TAVILY_LIVE_PASS 同候选通过。最终源码候选 `c212bb37b9559a4bc71640eb1958c79cdb1390c7`；初轮 M5 候选 `ce758020d209ea624a1c0736729939c56405ba34` 为历史记录；设计基线 `ba19dcdacb69095ef74ebbe2271c5f4358b8498b`，文档起点 `02a5d931`。功能版本 v0.22.1，源码仍 `0.20.0-alpha.1`，`release_ready=false`。主工作区 master、无子代理/新 worktree。

## 文档入口与分类

沿用项目既有分类，正式设计只保留一份；本版本目录集中提供入口、实施状态与证据，不将不同职责文档复制为多份正文。

| 分类 | 入口 |
|---|---|
| 设计方案 | [网络检索与知识工具设计](../../architecture/v0.22/v0.22.1/2026-10-10-zen-agent-v0.22.1-web-and-knowledge-design.md) |
| 开发里程碑 | [M0—M5及阶段出口](../../architecture/v0.22/v0.22.1/2026-10-10-zen-agent-v0.22.1-development-milestones.md) |
| 总开发计划 | [18项执行计划与M5收尾](../../superpowers/plans/2026-10-10-v0.22.1-web-and-knowledge-implementation-plan.md) |
| M0—M2网络详细计划 | [合同、准入、Tavily搜索与正文续读](../../superpowers/plans/2026-10-10-v0.22.1-web-retrieval-implementation-plan.md) |
| M3—M4知识及接线计划 | [知识引用、内容检查、模型及service接线](../../superpowers/plans/2026-10-10-v0.22.1-knowledge-runtime-implementation-plan.md) |
| 实施记录 | [逐任务进度与提交记录](2026-10-10-zen-agent-v0.22.1-implementation-progress.md) |
| 验证记录 | [候选及实际验证证据](2026-10-10-zen-agent-v0.22.1-validation-notes.md) |
| 操作指南 | [配置、四工具、审批/预算与停用](../../operations/2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md) |
| 覆盖矩阵 | [WK01—WK08 永久测试与资格边界](../../quality/test-coverage-matrix.md) |
| 总设计依据 | [v0.22.0总设计及后续扩展路线](../../architecture/v0.22/v0.22.0/2026-10-09-zen-agent-v0.22.0-builtin-tool-reliability-design.md) |
| 前版验证 | [v0.22.0开发结项](../v0.22.0/README.md) |

操作指南与共用覆盖矩阵已更新；2026-10-28公网资格通过，18/18完成，详见最终验证记录。

## 本版交付

| 工具 | 目标 |
|---|---|
| `native.web.search` | Tavily搜索，域名/时间过滤、有界摘要与来源 |
| `native.web.fetch` | Tavily批量正文提取，逐URL失败、同快照续读 |
| `knowledge.search` | 当前会话获准filesystem来源的主动查询 |
| `knowledge.fetch` | 对本会话已签发引用句柄读取，重新检查范围与内容时效 |

采用内置工具合同+Tavily直接API适配器；MCP仍保留现有扩展能力，本版不另交付Tavily MCP映射。网络默认关闭，付费POST不自动重试；网页短期快照与长期知识归档分开。文档写作、导出、知识写入和持续编程进程仍留给后续版本。

## 18项任务

| 任务 | 交付 | 前置 | 状态 |
|---|---|---|---|
| M0-T1 | typed合同、schema与严格解析 | v0.22.0基线 | 完成，`0bfb710f` |
| M0-T2 | 默认关闭、URL及Network/凭据准入 | M0-T1 | 完成，`4ab7618d`、`1786356d` |
| M0-T3 | 原子credit与并发预留 | M0-T2 | 完成，`75f33082` |
| M1-T1 | 真实有界Tavily HTTP传输 | M0出口 | 完成，`0887d5e8` |
| M1-T2 | 搜索过滤、来源与引用 | M1-T1 | 完成，`97a10fb3` |
| M1-T3 | provider错误/usage与不重试 | M1-T2 | 完成，`5194f7bf` |
| M2-T1 | 批量extract及部分结果 | M1出口 | 完成，`b027a136` |
| M2-T2 | 会话快照、TTL与配额 | M2-T1 | 完成，`7e575939` |
| M2-T3 | UTF-8与最终JSON分页 | M2-T2 | 完成，`1128f73e` |
| M3-T1 | scoped knowledge.search | M2出口 | 完成，`4062ef86` |
| M3-T2 | 引用签发与scoped fetch | M3-T1 | 完成，`7b0d7d2d` |
| M3-T3 | 四工具逐来源guard | M3-T2 | 完成，`5c7157f6` |
| M4-T1 | 注册、readiness与LLM schema | M3出口 | 完成，`c26b2f54` |
| M4-T2 | 配置、审批、runtime接线 | M4-T1 | 完成，`8565637f` |
| M4-T3 | 审计与安全结果压缩 | M4-T2 | 完成，`81d5aadc` |
| M4-T4 | service/gRPC模型产品夹具 | M4-T3 | 完成，`581caadf` |
| M5-T1 | 同候选核心与真实Tavily资格 | M4出口 | 完成，c212bb37真实公网通过 |
| M5-T2 | 指南、覆盖矩阵与开发收尾 | M5-T1 | 完成，18/18开发结项 |

## 阶段检查点

- [x] M0：严格参数、默认关闭/缺凭据拒绝、并发费用预留实际反例通过；同候选 58 个入口 passed，详见进度/验证记录。
- [x] M1：真实 loopback HTTP 搜索正向、过滤/状态/限体/密钥回显反例通过；HTTP 11、search 12、费用 16 个入口 GREEN，实际记录见进度/验证文档。
- [x] M2：真实 extract 9、快照 13、分页 12 个入口 GREEN；部分 URL 失败、隔离/TTL/LRU、65,536 游标、UTF-8/JSON 重组和输出错误边界通过。
- [x] M3：知识工具 19、guard 9 个入口 GREEN；真实 filesystem 查询/引用读取、范围/禁用/变更、全文检查和引用回滚反例通过。
- [x] M4：注册、配置、原审批和审计/压缩接通；真实 adapter/retriever 经 service/gRPC/client/model 工具循环验证，PRODUCT_FIXTURE_PASS（11/11，含完整正文重组和引用回收）。
- [x] M5：OFFLINE_CORE_PASS、PRODUCT_FIXTURE_PASS、TAVILY_LIVE_PASS同候选证据齐全，指南和18项记录闭合，维持不发布。

## 验证和执行边界

文档编制阶段未执行产品代码或付费请求。随后按用户指令在主工作区 master 单代理完成 M0—M4，不另建 worktree；逐任务 RED/GREEN、明确文件提交和记录已完成。有界 HTTP/search/extract、快照/分页、session 知识查询/引用读取及四路径 guard 组件已验证；四工具已注册并经原 runtime/审批/审计和 service 产品链验证；2026-10-28 M5同候选核心、产品与真实公网均通过。

核心及产品夹具默认不联网公网。真实Tavily验证显式启用，已有凭据引用、默认basic、一次search+一次extract、最多4 credits保守预算；缺环境时记BLOCKED/NOT_RUN，不能以fixture替代。额度/游标/引用句柄为进程内，重启清零/失效是明确限制，数据库不迁移。

## 后续版本

v0.22.0基础修复已开发结项 → **v0.22.1网络检索与知识调用（本版18/18完成）** → v0.22.2文档写作 → [v0.22.3记忆检索与历史证据增强](../v0.22.3/README.md) → [v0.22.4日常编程代理](../v0.22.4/README.md)。后两版顺序由用户于2026-10-29确认调整；功能版本与实际源码/发行版本分开，后续独立设计与计划。

## M4 本批实施出口

主工作区 master、无子代理/新 worktree；起点 `0e4cad10314cd3f0806b8167e60b1e2a5ba25f50`，源码候选 `2fa9a1f43739c1bbca344cdc87d3c5b112b3579c`。M4-T1 `c26b2f54`、T2 `8565637f`、T3 `81d5aadc`、T4 `581caadf`，复合审计故障自审补强 `2fa9a1f4`。同候选实际发现/执行 376/376，failed/ignored 为 0；产品夹具 11/11。详细命令、日志摘要/哈希及内部跳过边界见版本验证记录。M4 出口时 M5 核心全集与公网 Tavily 资格未运行；本批 M5 结果见下节，`release_ready=false`，源码仍 `0.20.0-alpha.1`；未发布、push、tag、迁移数据库。

## M5 首轮实施与历史阻断（2026-10-10）

起点 `7d7d1133abe1926c169bf6a32a5d5dd27d01d60b`，已提交源码候选 `ce758020d209ea624a1c0736729939c56405ba34`。生产凭据池已为启用的 Tavily 独立引用登记 `TAVILY_API_KEY`；原模型/MCP 引用冲突拒绝。共享原 service/gRPC/client/审批产品链，替身只提供模型响应；公网 runner 默认禁止付费、预算最多 4、拒绝 dirty candidate。

同候选实际发现 389，passed 388、failed 0、ignored 1：OFFLINE_CORE_PASS（376 个离线核心/回归/门禁检查）、PRODUCT_FIXTURE_PASS（12/12）成立；唯一 ignored 是显式付费公网用例。旧 filesystem symlink 断言因 Windows OS 1314 内部 SKIP，未把它计为已执行。TAVILY_LIVE_PASS 为 BLOCKED：已有 `.zen-agent/service.json` 缺 `web_retrieval`，启动进程缺 `TAVILY_API_KEY`；runner exit 2、preflight、provider dispatches 0，未发公网请求，未消耗 Tavily credits。

[操作指南](../../operations/2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md)及 WK01—WK08 永久测试/提交映射已更新；[完整命令、候选和日志 SHA、RED/GREEN、实际阻断证据](2026-10-10-zen-agent-v0.22.1-validation-notes.md)。缺真实公网资格时 M5-T1/T2 保持验收阻断，16/18 是已闭合任务数；指南已实施不等于版本结项。单代理自审，独立第二审阅、全 workspace、正式发行资格未运行；不发布、不 push/tag、不升版、不迁移数据库。


## 2026-10-28 公网资格闭合

`c212bb37` 上实际发现404个普通入口，403 passed / 0 failed / 1 paid ignored；其中离线核心391项、产品夹具12项。公网用例再显式1/1通过，真实HTTP派发2次，保守2 credits、上游两个独立request_id各报告1 credit。正文6,572字节、2段JSON分页，同快照续读零新增派发；跨会话游标拒绝，密钥未回显，所属资源已清理。原Windows filesystem symlink断言OS1314内部跳过仍单列。

三项同候选资格齐全，M5-T1/T2及18/18已闭合；旧章节BLOCKED/16/18描述保留为当时历史，以[最终实际验证记录](2026-10-10-zen-agent-v0.22.1-validation-notes.md)为准。主工作区顺序实施、单人自审，无子代理；全workspace、独立第二审阅、R4及正式发行仍未声明，源码版本不变，不push/tag/发布。
