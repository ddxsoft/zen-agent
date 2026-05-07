# Zen Agent Gap Analysis And v0.4-v0.5 Roadmap

## Purpose

本文档用于评估 `zen-agent v0.3` 与 Hermes Agent 核心产品目标之间的能力差距，并给出 `v0.4` 与 `v0.5` 的建议演进路线。

本文档不重新定义 `v0.3` 发布合同，也不是逐任务 implementation plan。它的作用是为后续版本设计、里程碑规划和 implementation plans 提供方向约束。

## Scope

本文档聚焦以下问题：

- `zen-agent v0.3` 当前已经实现了什么
- Hermes Agent 的核心目标中，哪些能力尚未实现
- 哪些差距属于产品能力差距，哪些属于架构和运行时能力差距
- `v0.4` 应优先解决什么
- `v0.5` 应在什么前提下扩展到“通用助手”形态

本文档不直接展开具体协议、数据库 schema、RPC 或 UI 交互细节；这些应在后续版本设计和 implementation plan 中单独冻结。

## Reference Baseline

本分析以以下文档为准：

- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md`
- `docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md`
- `docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md`
- `docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md`
- `docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md`

## Hermes Core Product Thesis

本文采用如下 Hermes Agent 核心能力定义：

> 一个持续自我学习的通用 AI 助手。它应在长期交互中形成闭环学习，从经验中创建和优化技能，建立深度用户画像，并能在多平台上持续接管用户的日常任务。

按能力拆解，可分为四层：

1. 持续学习：从 transcript、tool outcome、approval、任务完成情况中提取经验。
2. 技能演进：将经验转化为 skill candidates，并支持评审、启用、迭代和回滚。
3. 用户建模：沉淀稳定的用户偏好、任务习惯、项目上下文和风险偏好。
4. 多平台接管：在多个入口持续接管任务，而不是仅限单一交互界面。

## What v0.3 Actually Delivers

`zen-agent v0.3` 已经完成的是“本地单用户 agent runtime”这一层，而不是完整的 Hermes 产品目标。

已完成能力主要包括：

- service-owned streaming runtime events
- thin-client CLI/TUI 交互控制面
- context pressure、memory、compression、recovery 的本地运行时闭环
- 最小 provider/profile/model switching
- approval、shell safety、remembered approvals
- v0.3 release closure、operator guide、known limitations 和 compatibility matrix

这说明 `zen-agent` 已经具备一个可长期运行、可恢复、可审计、可交互的个人本地运行时底座。

但这还不等价于“持续自我学习的通用 AI 助手”。

## Gap Summary

`zen-agent v0.3` 与 Hermes 核心能力的差距，可以归纳为五类。

### 1. Learning Loop Gap

当前系统已有 transcript、runtime events、memory、tool outcomes 和 approval records，但这些数据主要用于：

- 运行时可观察性
- prompt assembly
- context recovery
- operator diagnostics

它们尚未被组织成一个显式的学习闭环。当前缺失的是：

- experience record 抽取
- success/failure/blocked pattern 归纳
- operator correction capture
- skill candidate generation
- skill effectiveness measurement
- 从历史结果反向修正行为的机制

结论：`v0.3` 有学习数据，但没有 learning loop。

### 2. Skill Lifecycle Gap

`v0.3` 的 skills 本质上仍是 filesystem-backed prompt-context descriptors。它们可以被发现、注入和使用，但不具备完整 skill lifecycle：

- 没有 candidate queue
- 没有 skill versioning
- 没有 evaluation / rollout / rollback
- 没有从经验自动或半自动提炼 skill 的机制
- 没有 skill effectiveness feedback loop

结论：`v0.3` 有静态 skill surface，但没有技能演进系统。

### 3. User Profile Gap

`v0.3` 已经具备 memory substrate，但 memory 主要服务于运行时上下文和恢复，不是完整 user model。

当前缺失的是：

- 稳定的长期偏好 profile
- 风险偏好 profile
- 工作区/项目级 profile
- 用户常用任务模板与执行习惯
- user-specific routing / prompting / approval heuristics

结论：`v0.3` 有 memory and recovery substrate，但没有深度用户画像。

### 4. General Assistant Gap

`v0.3` 的交互入口仍然是本地 CLI/TUI。虽然这条路径已经收口，但距离“通用助手”还有明显差距：

- 没有统一多平台 ingress abstraction
- 没有 channel identity / thread identity mapping
- 没有跨平台会话持续性
- 没有 browser / voice / ACP / MCP integration
- 没有 channel-aware approval / autonomy policy

结论：`v0.3` 是本地 runtime，不是多入口通用助手。

### 5. Autonomy Gap

`v0.3` 已具备 background scheduler 和长运行时基础，但自治层仍较弱：

- 没有长期目标驱动的任务编排
- 没有 recurring task stewardship
- 没有 follow-up planning and review loops
- 没有跨会话的主动观察和继续执行策略
- 没有 autonomy level contract

结论：`v0.3` 擅长执行 operator-driven interaction，不擅长长期自我推进。

## Gap Matrix

| Capability | Hermes Core Expectation | Zen v0.3 State | Gap Judgment |
|------|------|------|------|
| runtime ownership | 稳定、可恢复、可观察的 agent runtime | 已实现 | 基本满足 |
| realtime interaction | 实时输出、审批、恢复、中断 | 已实现 | 基本满足 |
| local long-running memory/recovery | 长会话可恢复与可诊断 | 已实现 | 基本满足 |
| learning loop | 从经验中持续学习 | 未实现 | 核心缺口 |
| skill evolution | skill creation / optimization lifecycle | 未实现 | 核心缺口 |
| user profile | 深度用户画像 | 部分具备底座 | 核心缺口 |
| multi-platform ingress | 多平台无缝接管 | 未实现 | 核心缺口 |
| active task stewardship | 长期主动任务接管 | 未实现 | 核心缺口 |

## Roadmap Principle

后续路线不应直接从 `v0.3` 跳到多平台扩张，而应先把 runtime 升级成可学习系统。

原因如下：

- 没有 learning loop，多平台扩张只会复制当前能力，而不会增强 agent 本身。
- 没有 user profile，所谓“通用助手”无法稳定体现用户特征。
- 没有 skill lifecycle，经验会停留在 transcript 和 memory 中，不能转化为复用能力。
- 没有 autonomy contract，多平台接管只会增加安全与行为漂移风险。

因此，建议分两步走：

- `v0.4`：从“可长期运行的本地 agent runtime”升级到“可学习系统”
- `v0.5`：从“可学习系统”升级到“多入口通用助手”

## v0.4 Direction

`v0.4` 的目标不是扩平台，而是建立 learning loop、skill lifecycle 和 user profile substrate。

### v0.4 Goal

让 `zen-agent` 从“可运行、可恢复、可诊断的本地 agent”升级为“能从经验中积累长期能力的本地 agent”。

### v0.4-M1: Learning Event Schema

目标：

- 把 transcript、tool outcome、approval、provider error、task terminal state 组织成显式 experience records

建议工作：

- 定义 experience record schema
- 标准化 success / failure / blocked / abandoned outcome
- 记录 operator correction、approval denial、retry、resume 等学习信号
- 建立从 runtime events 到 learning events 的投影层

成功标志：

- 每次 task terminal 后都可生成可分析的 experience summary
- 后续 skill generation 和 user profiling 不必直接扫原始 transcript

### v0.4-M2: User Profile Substrate

目标：

- 建立与 runtime memory 分离的显式 user profile

建议工作：

- 定义 preference profile、risk profile、workspace profile
- 建立 stable update rules，避免 transient context 污染长期画像
- 允许 operator inspect / reset / explain profile facts

成功标志：

- agent 可以解释“它为何认为用户偏好某种执行方式”
- prompt assembly 和 approval suggestion 可使用稳定 profile，而不是只依赖近期 transcript

### v0.4-M3: Skill Candidate Pipeline

目标：

- 从经验中抽取可复用 skill candidates，但先不自动放权到执行面

建议工作：

- candidate generation
- candidate dedupe / merge
- operator review queue
- accept / reject / archive 流程

成功标志：

- 系统可以从反复成功的任务模式中提出 skill candidate
- operator 可以评审，而不是直接允许系统悄悄改变行为

### v0.4-M4: Skill Lifecycle

目标：

- 把 skill 从静态 descriptor 演进为可版本化、可回滚、可评估的能力对象

建议工作：

- skill versioning
- skill registry metadata
- rollout / rollback
- effectiveness metrics
- skill usage diagnostics

成功标志：

- skill 的变化有生命周期，而不是直接覆写文件
- agent 能区分“已有 skill”、“候选 skill”、“退役 skill”

## v0.5 Direction

`v0.5` 应在 `v0.4` learning substrate 稳定之后，再向“通用助手”推进。

### v0.5 Goal

让 `zen-agent` 从“可学习的本地 agent”升级为“可在多入口持续接管任务的通用个人助手”。

### v0.5-A: Multi-Channel Ingress

目标：

- 统一 channel ingress contract，再接入少量试点平台

建议工作：

- 定义 channel/session/thread identity mapping
- 抽象 gateway ingress baseline 到 multi-channel ingress
- 先接 1-2 个试点入口，例如 Slack / Telegram / Email 之一

成功标志：

- 同一用户可在多个入口延续同一任务语义
- channel 只是入口差异，不改变 runtime truth

### v0.5-B: Active Task Stewardship

目标：

- 让 agent 从“被动响应 prompt”升级到“主动跟进任务”

建议工作：

- recurring tasks
- follow-up tasks
- watch-and-react workflows
- goal-linked task memory

成功标志：

- agent 可以在会话间持续跟进目标，而不是每次都依赖显式重新下达 prompt

### v0.5-C: Safe Autonomy Contract

目标：

- 随着平台和自治增强，建立更严格的自主性边界

建议工作：

- autonomy levels
- channel-aware approval policy
- scoped delegation and revocation
- audit trail across sessions and channels

成功标志：

- 多平台接管不会绕过 approval、profile 和 runtime safety contract
- operator 可以解释 agent 何时自主、为何自主、依据什么自主

## Recommended Sequence

推荐路线如下：

1. `v0.4` 先完成 learning event schema、user profile substrate、skill candidate pipeline、skill lifecycle
2. `v0.5` 再推进 multi-channel ingress、active task stewardship、safe autonomy

不建议的路线：

- 直接从 `v0.3` 进入多平台接入
- 在没有 skill lifecycle 的情况下做自动技能生成
- 在没有 user profile 的情况下追求“通用助手”
- 在没有 autonomy contract 的情况下做主动任务接管

## Release Framing

从产品语义上，可以把版本定位理解为：

- `v0.3`：可长期运行的本地 agent runtime
- `v0.4`：可积累经验、可形成技能、可沉淀用户画像的 learning runtime
- `v0.5`：多入口、可持续接管任务的通用个人助手

## Non-Goals For v0.4

为了控制版本焦点，`v0.4` 不建议优先做：

- full provider router
- plugin marketplace
- browser / voice
- enterprise/team governance
- multi-tenant operator cockpit
- 大范围多平台接入

这些能力可以在 `v0.5+` 以后，基于 learning runtime 稳定后再考虑。

## Design Constraints For Future Versions

后续版本仍应保持这些架构约束，除非出现明确的高价值重构理由：

1. `zen-agent-service` 继续作为唯一 runtime owner。
2. 新的 learning、skill、profile、channel 语义必须围绕 service-owned runtime truth 建立。
3. CLI/TUI 和未来其他入口都应保持 thin-client / ingress client 角色。
4. learning loop 不能绕开 approval、diagnostics、audit trail。
5. multi-channel expansion 不能破坏本地单用户优先的安全边界。

## Recommendation

结论性建议如下：

- 认定 `v0.3` 已完成其设计目标，并停止继续向 `v0.3` 塞入新生态能力。
- 立即启动 `v0.4` 设计，聚焦 learning loop、user profile 和 skill lifecycle。
- 在 `v0.4` 结束前，不要把多平台接入当作主线。
- 将 `v0.5` 视为“通用助手化”版本，而不是 `v0.4` 的自然副产物。

## Related Documents

- [2026-05-06-zen-agent-v0.3-design.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-design.md)
- [2026-05-06-zen-agent-v0.3-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-06-zen-agent-v0.3-development-milestones.md)
- [2026-05-07-zen-agent-v0.3-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.3/2026-05-07-zen-agent-v0.3-release-closure.md)
- [2026-05-07-zen-agent-v0.3-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md)
- [2026-05-05-zen-agent-hermes-compatibility-matrix.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md)
