# Zen Agent v0.2 Master Implementation Plan

> **For Claude:** REQUIRED SUB-SKILL: Use superpowers:executing-plans to implement milestone plans task-by-task.

**Goal:** 把 `v0.2` 的执行入口从单份大计划重构为“master plan + per-milestone implementation plan”，让版本级顺序、里程碑级实施和后续文档冻结可以分层维护。

**Architecture:** 本文档不再承载 `M1-M6` 的逐任务实施细节，而是作为 `v0.2` 的执行索引页：负责说明里程碑顺序、依赖关系、当前活跃计划和 release gate。每个里程碑真正开工时，再单独拆出可实施的 implementation plan，并在本页维护回链。这样可以保持 `design -> milestones -> master plan -> milestone plan` 的层次稳定，避免总计划膨胀成不可维护的混合文档。

**Tech Stack:** Rust workspace, `tokio`, `tonic`, `sqlx/sqlite`, `clap`, `ratatui`, profile-local JSON config, OpenAI-compatible HTTP adapter, native Rust tool adapters, Markdown planning docs

## Purpose

这份文档是 `v0.2` 的 master plan / 索引页，用来回答四个问题：

1. 当前 `v0.2` 应该按什么顺序推进。
2. 哪个里程碑已经具备独立实施计划。
3. 哪些里程碑还只是版本级目标，尚未细拆。
4. 发布前有哪些跨里程碑 gate 必须同时满足。

它不是 `v0.2` 的详细实施计划。详细步骤已经开始按里程碑拆分。

## How To Use This Plan

- 先读 `[2026-05-05-zen-agent-v0.2-design.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-design.md)`，确认产品目标、边界和非目标。
- 再读 `[2026-05-05-zen-agent-v0.2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md)`，确认里程碑依赖、验收证据和 release gate。
- 真正实施时，从下表进入当前活跃里程碑的独立 implementation plan。

规则：

- 本页只维护版本级索引、顺序、状态和回链。
- 任何新的逐任务实施细节，都应下沉到对应里程碑计划文档。
- 当某个里程碑完成后，本页只更新状态和链接，不再回灌任务细节。

## Execution Order

`v0.2` 当前冻结的推荐执行顺序如下：

1. `V0.2-M1`：真实模型与工具循环合同
2. `V0.2-M2`：OpenAI-compatible 模型适配器与本地 profile 配置
3. `V0.2-M3`：最小高频原生工具集
4. `V0.2-M4`：CLI/TUI 本地聊天工作流
5. `V0.2-M5`：审批、恢复与后台执行可运维化
6. `V0.2-M6`：本地 skill discovery 与版本合同冻结

这条顺序与 `v0.2 milestones` 文档一致，不在本页重新定义另一套优先级。

## Milestone Plan Inventory

状态约定：

- `ACTIVE`：当前默认实施入口
- `READY`：下一个应当拆分或开工的里程碑
- `QUEUED`：已定义顺序，但还不应开始细拆
- `DONE`：里程碑计划、baseline 和回链已经冻结完成

| Milestone | Status | Implementation Plan | Notes |
|------|------|------|------|
| `V0.2-M1` | DONE | [2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md) | 已由 [2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-m1-real-model-and-tool-turn-loop-baseline.md) 冻结 |
| `V0.2-M2` | DONE | [2026-05-05-v0-2-m2-openai-compatible-model-adapter-and-local-profile-config-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m2-openai-compatible-model-adapter-and-local-profile-config-implementation-plan.md) | 已落地 profile/config、tool threading、adapter 和 service wiring |
| `V0.2-M3` | DONE | [2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md) | 已落地 native fs/shell 工具、workspace boundary、policy/sandbox/approval 和兼容矩阵回链 |
| `V0.2-M4` | DONE | [2026-05-06-v0-2-m4-cli-tui-local-chat-workflow-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-06-v0-2-m4-cli-tui-local-chat-workflow-implementation-plan.md) | 已落地 CLI/TUI local chat workflow |
| `V0.2-M5` | DONE | [2026-05-06-v0-2-m5-operational-approval-resume-scheduler-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-06-v0-2-m5-operational-approval-resume-scheduler-implementation-plan.md) | 代码侧 approval/resume/background scheduler operational hardening 已落地；不新增 native tool capability |
| `V0.2-M6` | DONE | [2026-05-06-v0-2-m6-local-skills-and-release-closure-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-06-v0-2-m6-local-skills-and-release-closure-implementation-plan.md) | 已由 [2026-05-06-zen-agent-v0.2-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-06-zen-agent-v0.2-release-closure.md) 冻结 |

## Current Execution Entry

当前最近完成并已冻结的里程碑入口是：

- [2026-05-06-v0-2-m5-operational-approval-resume-scheduler-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-06-v0-2-m5-operational-approval-resume-scheduler-implementation-plan.md)

当前最近完成并已冻结的里程碑入口是：

- [2026-05-06-v0-2-m6-local-skills-and-release-closure-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-06-v0-2-m6-local-skills-and-release-closure-implementation-plan.md)

当前 release closure 是：

- [2026-05-06-zen-agent-v0.2-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-06-zen-agent-v0.2-release-closure.md)

最近完成并已冻结的基线是：

- [2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md)

`M4` 已冻结 CLI/TUI direct local chat workflow。`M5` 的 approval/resume/background scheduler operational hardening 已按当前代码状态落地完成，不新增工具能力，也不改变 service-owned runtime ownership。

`M6` 已完成 filesystem-backed local skills、direct CLI prompt skill injection，以及 `v0.2` operator/release contract 收口；它没有扩张 marketplace、dynamic loading、skills sync、MCP、WASM、plugin runtime 或新的 client ownership。

`M2` 拆分时已根据现有代码基线补入一个关键隐含任务：把结构化 tool definitions 传进真实 provider request；否则 `M1` 已成立的 tool-call loop 无法在真实 OpenAI-compatible adapter 上稳定复现。

当前 `M2` 的正确验收出口已经冻结为：

- adapter 层 request/response mapping smoke
- service config/profile contract smoke
- service + gRPC `StartSession -> SubmitPrompt` real-provider smoke

`M2` 不把 CLI/TUI direct chat 当作完成条件；那部分仍属于 `M4`。

## Split Policy For Later Milestones

后续里程碑拆分时，沿用 `v0.1` 的工作方式：

- 每个里程碑一份独立 implementation plan
- 每份计划只覆盖一个明确能力边界
- 每份计划都要给出精确文件路径、失败测试、执行命令、预期结果和提交切片
- 里程碑完成后，补一份对应 baseline / closure 文档，并回链到 `milestones` 和本页

建议后续文件名沿用如下约定：

- `docs/plans/v0.2/2026-05-05-v0-2-m2-openai-compatible-model-adapter-and-local-profile-config-implementation-plan.md`
- `docs/plans/v0.2/2026-05-05-v0-2-m3-native-workspace-tools-implementation-plan.md`
- `docs/plans/v0.2/2026-05-06-v0-2-m4-cli-tui-local-chat-workflow-implementation-plan.md`
- `docs/plans/v0.2/2026-05-06-v0-2-m5-operational-approval-resume-scheduler-implementation-plan.md`
- `docs/plans/v0.2/2026-05-06-v0-2-m6-local-skills-and-release-closure-implementation-plan.md`

## Cross-Milestone Constraints

所有 `v0.2` 里程碑计划都必须保持以下约束：

- 不重新打开 `v0.1` 已冻结的 workspace、crate、binary、gRPC ownership
- `zen-agent-service` 继续是唯一 runtime owner
- CLI/TUI 只能消费 control-plane，不拥有 session/task/runtime truth
- 工具能力必须经过 policy、budget、sandbox 和 approval contract
- 先建立一条真实可用主路径，再扩展广度
- 不把 `v0.2` 演化成 Hermes 全量 parity 计划

## Release Gate Summary

即使里程碑逐个拆分，`v0.2` 的最终发布 gate 仍然保持版本级统一判断：

- `zen-agent-service init-profile` 和 `serve` 可完成本地 profile 启动
- 一个真实 OpenAI-compatible model path 可配置并可调用
- CLI 可以完成 session、prompt、approval、transcript workflow
- TUI 可以完成至少一个 chat-oriented workflow
- 模型可以触发并完成至少一个 native tool call
- approval-required tool 可以 approve 和 deny
- policy、budget、sandbox 的约束被测试覆盖
- local skills 可以从 `.zen-agent/skills` 与 `<workspace>/skills` 发现，并通过 `prompt --skill` 注入 context
- service scheduler 可以执行 due background job
- `cargo test -q` 全 workspace 通过

## Related Documents

- [2026-05-05-zen-agent-v0.2-design.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-design.md)
- [2026-05-05-zen-agent-v0.2-development-milestones.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.2/2026-05-05-zen-agent-v0.2-development-milestones.md)
- [2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m1-real-model-and-tool-turn-loop-implementation-plan.md)
- [2026-05-05-v0-2-m2-openai-compatible-model-adapter-and-local-profile-config-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.2/2026-05-05-v0-2-m2-openai-compatible-model-adapter-and-local-profile-config-implementation-plan.md)
- [2026-05-05-zen-agent-v0.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md)
- [2026-05-04-zen-agent-module-mapping-from-hermes-agent.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-module-mapping-from-hermes-agent.md)
