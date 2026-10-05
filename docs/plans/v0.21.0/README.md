# v0.21.0 技能优化开发任务索引

日期：2026-10-05。状态：按用户要求在当前主工作区 master 顺序执行，不使用子代理；`release_ready=false`。

## 文档入口

- [正式设计方案](../../architecture/v0.21/v0.21.0/2026-10-05-zen-agent-v0.21.0-skill-reliability-and-daily-use-design.md)
- [详细开发任务计划](../../superpowers/plans/2026-10-05-v0.21.0-skill-reliability-and-daily-use-implementation-plan.md)
- [原始讨论草案与三阶段路线](../../superpowers/specs/2026-10-05-skill-daily-use-simplification-design.md)
- [实施进度与验证记录](2026-10-05-zen-agent-v0.21.0-implementation-progress.md)

计划版本 `v0.21.0 — Skill Reliability and Daily Use`；开发预览 `0.21.0-alpha.1`。当前源码版本仍为 `0.20.0-alpha.1`，设计基线 `a8281cb47626ac9b1e2338d2fe191c6e3ec282e7`。

## 本版交付与推进顺序

基础缺陷修复及回归 → 第一阶段日常使用优化 → 真实协议/终端集成 → 发行资格。

本版包括 SK01—SK04、一张摘要内明确确认、CLI/Chat/TUI 简化入口和真实使用状态。第二阶段推荐和第三阶段会话授权范围内自动使用保留后续路线，不在本版增加相关表、权限或默认开关。

## 任务矩阵

| 任务 | 交付 | 前置 | 优先级/追踪 | 状态 |
|---|---|---|---|---|
| M0-T1 | manifest/legacy/关联文件统一受限读取 | 无 | P1 SK01、P2 SK02 | 完成 |
| M0-T2 | 目录深度/数量/总读取与 fingerprint 预算 | M0-T1 | P2 SK02 | 完成 |
| M0-T3 | 单包诊断隔离与来源遮蔽保护 | M0-T1/T2 | P2 SK03 | 完成 |
| M1-T1 | 四入口权威准入与模型 index | M0 出口 | P2 SK04 | 进行中 |
| M1-T2 | 最近根轮次存储级有界证据查询 | M0 出口 | UX03 | 未开始 |
| M1-T3 | 日常合同、prepare/confirm、原子提案去重 | M1-T1 | UX02 | 未开始 |
| M1-T4 | 正交状态、分页、来源解释 | M1-T1/T2/T3 | UX03 | 未开始 |
| M2-T1 | additive RPC/client、默认关闭开关 | M1 出口 | UX02/UX03 | 未开始 |
| M2-T2 | CLI use/remove/status、TTY/JSON | M2-T1 | UX02 | 未开始 |
| M2-T3 | Chat 唯一 review、无 ID 确认与兼容 | M2-T1 | UX02 | 未开始 |
| M3-T1 | TUI 只读列表、内联一次确认 | M2 出口 | UX01/UX02 | 未开始 |
| M3-T2 | 呈现、范围说明和旧服务回退 | M3-T1 | UX03 | 未开始 |
| M4-T1 | 全链路资格、度量和操作员指南 | M3 出口 | 全部 | 未开始 |
| M4-T2 | alpha/正式版本与准确提交绑定证据 | M4-T1、发行基线 | 发行 | 未开始 |

## 里程碑检查点

- [x] M0：超限和损坏包反例通过；正常包、V1/V2 身份兼容；技能扫描无界 I/O 和链接跟随被阻断；平台权限边界详见实施记录。
- [ ] M1：目录/index/review/挂载准入一致；prepare/confirm 原子边界成立；最近根轮次与 unavailable 正确。
- [ ] M2：一次确认、非交互无默认接受、Chat 不跨会话/审批目标；全部旧命令兼容。
- [ ] M3：浏览页面零 proposal，卡片仅一次确认；来源、预算 skip 和真实使用清楚。
- [ ] M4：必需资格在最终集成 source/version/lock/config 上通过；Windows/Linux 适用边界和回退有证据。

用户已指定当前主工作区顺序实施，不使用子代理。本次保持 master，不创建 worktree 或派发其他任务。每任务先反例/RED、最小实现、GREEN，再独立提交和审阅。

## 发布阻断与记录要求

- 当前 v0.20.0 仍是 alpha；本版开发完成不代表前序发行基线或 v0.21.0 正式发行已完成。
- 正式集成后重新验证准确提交；历史审评测试和相邻版本 PASS 不能作为本版资格。
- 资源不足、平台权限不足、必需检查失败/未执行时记录具体阻断并保持 `release_ready=false`。
- 本版默认 `ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED=false`；开启需原提案和会话继承能力，关闭保留数据和旧明确命令。
- 新增索引若确有必要，按原初始化方式验证重复执行；本版不重写历史附件或建立自动授权表。

执行时建立 validation notes 和 release closure，模板字段在详细任务 M4 中已列出；当前不创建空白通过报告。

## 后续入口

Q01 中文描述漏召回及推荐标注评估进入下一阶段；推荐依据、资源收益和误选/漏选门槛通过后，才独立设计自动使用的会话授权、排除、撤销与并发注入边界。后续版本号由独立范围审阅决定。
