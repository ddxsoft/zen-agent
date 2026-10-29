# v0.22.0 内置工具修复开发任务索引

日期：2026-10-09，2026-10-10 开发结项。状态：按用户要求在主工作区 master 顺序实施，不使用子代理或 worktree；M0—M4 十八项完成，核心回归及原始镜像 Git 产品链通过；`release_ready=false`。

功能计划版本：**v0.22.0 — 内置工具可靠性修复与基础增强**。设计基线 `539610a544dd54d037eb31abc9e5ac6e278569dc`；Cargo 仍为 `0.20.0-alpha.1`，本次不发布。

## 文档入口

沿用项目既有分类，正式设计与里程碑按版本放在架构目录，详细计划放在 Superpowers 计划目录，本索引集中提供入口。实施进度和验证记录留在 `docs/plans/v0.22.0/`，操作指南已放入 `docs/operations/`，共用覆盖矩阵已更新。

| 文档分类 | 存放目录 |
|---|---|
| 正式设计、开发里程碑 | `docs/architecture/v0.22/v0.22.0/` |
| 总计划、三个详细子计划 | `docs/superpowers/plans/` |
| 版本索引、实施进度、验证记录 | `docs/plans/v0.22.0/` |
| 操作指南 | `docs/operations/` |
| 共用测试覆盖矩阵 | `docs/quality/` |

- [完整修复设计方案](../../architecture/v0.22/v0.22.0/2026-10-09-zen-agent-v0.22.0-builtin-tool-reliability-design.md)
- [开发里程碑与阶段出口](../../architecture/v0.22/v0.22.0/2026-10-09-zen-agent-v0.22.0-development-milestones.md)
- [总开发任务计划](../../superpowers/plans/2026-10-09-v0.22.0-builtin-tool-reliability-implementation-plan.md)
- [M0/M1 文件工具详细计划](../../superpowers/plans/2026-10-09-v0.22.0-filesystem-tools-implementation-plan.md)
- [M2 中文知识检索详细计划](../../superpowers/plans/2026-10-09-v0.22.0-knowledge-retrieval-implementation-plan.md)
- [M3 只读 Git 详细计划](../../superpowers/plans/2026-10-09-v0.22.0-readonly-git-implementation-plan.md)
- [M3 固定程序配置与真实验收入口](../../../packaging/sandbox/v0.22.0/README.md)
- [实施进度与任务验证记录](2026-10-09-zen-agent-v0.22.0-implementation-progress.md)
- [分阶段及 M4 同一候选验证记录](2026-10-09-zen-agent-v0.22.0-validation-notes.md)
- [内置工具使用指南](../../operations/2026-10-09-zen-agent-v0.22.0-builtin-tools-guide.md)
- [共用测试覆盖矩阵](../../quality/test-coverage-matrix.md)

## 本版任务范围

| 编号 | 修复 | 阶段 | 状态 |
|---|---|---|---|
| BT01 | 敏感路径、递归候选及链接访问统一保护 | M0 | 完成；平台限制见验证记录 |
| BT02 | 注册 schema、模型参数及执行器一致 | M1 / M3 | 完成；文件和 Git 参数投影合同通过 |
| BT03 | 有界文件读取、UTF-8 截断与大文件续读 | M1 | 完成；平台限制见验证记录 |
| BT04 | 目录、深度、时间、I/O 与结果预算 | M1 | 完成；平台限制见验证记录 |
| BT05 | filesystem 知识检索中文句内匹配 | M2 | 完成；真实 adapter/app 查询及引用回归通过 |
| BT06 | 专用隔离后端接通四个只读 Git 工具 | M3 | 完成；真实审批/隔离四查询、边界及清理通过 |
| 开发结项 | 核心回归、代码审阅及操作说明 | M4 | 完成；单代理自审及指南/覆盖映射，平台缺口单列 |

顺序：访问安全 → 文件可靠性 → 中文知识检索 → Git 接通 → 开发验证。不会仅修改 Git availability 来假装恢复功能。所有里程碑及验收条件以完整设计为准。

## 18 项开发任务

| 任务 | 交付 | 前置 | 状态 |
|---|---|---|---|
| M0-T1 | 统一路径策略与分类 | 无 | 完成 |
| M0-T2 | Unix/Windows 安全句柄与父目录身份 | M0-T1 | 完成 |
| M0-T3 | 全文件入口、遍历候选及修改阶段接入 | M0-T2 | 完成 |
| M1-T1 | 可选参数与共享严格解析 | M0 | 完成 |
| M1-T2 | 有界 I/O、UTF-8 续读和变化检测 | M1-T1 | 完成 |
| M1-T3 | 有界 walker 与实际 I/O 计费 | M1-T2 | 完成 |
| M1-T4 | 流式结果、完整性与安全压缩 | M1-T3 | 完成 |
| M1-T5 | schema/LLM/真实执行合同 | M1-T4 | 完成 |
| M2-T1 | 中文词项匹配及 rank 接入 | M1 出口 | 完成 |
| M2-T2 | 来源、引用和 app 查询回归 | M2-T1 | 完成 |
| M3-T1 | 固定静态 Git worker 可行性门 | M2 出口 | 完成 |
| M3-T2 | typed Git query、schema/ref 兼容 | M3-T1 | 完成 |
| M3-T3 | 完整受限 Git 快照 | M3-T2/M0-T2 | 完成 |
| M3-T4 | 四查询与 worker 内部过滤 | M3-T3 | 完成 |
| M3-T5 | authority/bridge/runtime/readiness 接线 | M3-T4 | 完成 |
| M3-T6 | 真实产品链、取消和宿主不变 | M3-T5 | 完成 |
| M4-T1 | 合并核心回归与功能缺口修复 | M0—M3 出口 | 完成 |
| M4-T2 | 开发审阅、指南和验证记录 | M4-T1 | 完成 |

现有 sandbox 镜像不含 Git；M3 先证明静态固定程序满足已有 workload ABI，再接线启用。没有真实后端正向证据时，Git 保持 SetupNeeded，M3 不标为完成。

## 验证记录边界

审评基线的五组相关 adapters 测试共 96 项通过；合成反例仍确认敏感文件访问、UTF-8 边界和中文漏召回问题。这是修复前证据，不是本版修复完成或测试通过的声明。

实施后分别记录新增反例、修复后定向回归、Git 实际隔离后端的正向验证及未执行限制。文件基础、中文知识检索、受控只读 Git 和开发收尾已完成 M0—M4；未迁移数据库或升级 Cargo 版本。

M0/M1 历史源码候选 `41a441d765f937405aac2c859be772496c45b232` 的 207 个入口结果单独保留。M2 历史源码候选为 `de955f7c677a4a684195fb7ffe1a7eae96232e38`；116 个测试入口无失败，其中两处 Windows symlink 断言因权限内部 skip，Unix 未运行。中文与中英混合匹配、来源筛选、稳定/新鲜引用及实际应用入口通过；额外修复同时伪造 chunk ID 和 URI 片段仍能 fetch 的缺口。M3 预算修正候选 `6b132205` 的历史产品链证据独立保留；M4 在干净已提交候选 `3ea309ee` 重新执行七组核心测试和真实 service gate，共发现 426 个入口、424 Cargo passed、0 failed、2 ignored，另有 3 处 symlink 断言内部 skip。新产品链 21 个场景、10 次实际启动及所属资源清理通过。默认未注册固定 Git 程序时仍隐藏；指南与覆盖矩阵已同步，`release_ready=false`。

## 后续版本安排

- v0.22.1：网络检索与知识调用；Tavily 为首个 search/extract 后端，[交付状态与验证记录](../v0.22.1/README.md)。
- v0.22.2：文档写作与 PDF 交付；[交付状态与验证记录](../v0.22.2/README.md)。
- v0.22.3：[记忆检索与历史证据增强](../v0.22.3/README.md)；真实嵌入、中文检索、历史原文回读及知识反馈，优先开发。
- v0.22.4：[日常编程代理](../v0.22.4/README.md)；持续进程和代码理解工具，推后开发。

版本安排最初由用户于 2026-10-09 指定；2026-10-29 用户确认优先开发记忆增强，原日常编程代理顺延为 v0.22.4，记忆增强采用 v0.22.3。两个版本均未开始开发；本段更新规划顺序，不改变 v0.22.0 的实现或历史验证证据。
