# Zen Agent Phase 5 开发里程碑与规划约束

**目的：** 定义 `Phase 5` 的里程碑层，使 `zen-agent` 从内部稳定平台进入产品化、生态接口与发布姿态。

**范围：** 本文档定义 `Phase 5` 的里程碑、验收边界和规划护栏。它不是实施计划。

## Phase 5 的阶段目标

`Phase 5` 的目标是把已经稳定的个人 Agent 后端平台推进到可部署、可观测、可扩展、可发布的 v0.1 姿态。

## 当前架构约束

每一个 `Phase 5` 里程碑都必须保持以下约束：

- 产品化能力必须建立在已有稳定 contract 之上
- 生态接口优先服务个人版使用场景
- Python 旧路径的兼容与退休必须是有计划的，而不是突然切断
- 不引入企业版控制台、命名空间和团队治理语义

## Phase 5 里程碑路线图

### P5-M1：Gateway / plugin / skills 接入基线

**目标：** 为外围能力提供稳定入口，但不破坏核心运行时 ownership。

**实施计划：**

- [2026-05-05-p5-m1-gateway-plugin-skills-ingress-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p5-m1-gateway-plugin-skills-ingress-baseline-implementation-plan.md)
- [2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-gateway-plugin-skills-ingress-baseline.md)

**成功标志：**

- gateway 接入路径明确
- plugin / skills 可通过稳定接口消费 service
- 外围扩展不重新成为运行时 owner

**主要验收证据：**

- gateway/plugin/skills smoke tests 通过
- 扩展点 contract 被文档化
- extension catalog、gateway binding persistence、gateway ingress runtime、gRPC extension surface、CLI extension 命令回归通过

### P5-M2：运维、观测与诊断产品面

**目标：** 为用户和运维提供正式的状态、日志、指标和诊断入口。

**实施计划：**

- [2026-05-05-p5-m2-operations-observability-diagnostics-surface-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p5-m2-operations-observability-diagnostics-surface-implementation-plan.md)
- [2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-operations-observability-diagnostics-baseline.md)

**成功标志：**

- health / inspect / diagnostics surfaces 成立
- 任务、事件、审批和后台状态可被检查
- observability 成为产品能力而不是调试副产物

**主要验收证据：**

- inspect/diagnostics RPC 测试通过
- 关键日志与状态路径可回归
- app diagnostics smoke tests 通过
- proto diagnostics contract tests 通过
- gRPC diagnostics smoke tests 通过
- CLI/TUI diagnostics smoke tests 通过

### P5-M3：打包与部署姿态基线

**目标：** 形成可分发、可安装、可运行的最小发布姿态。

**实施计划：**

- [2026-05-05-p5-m3-packaging-and-single-user-deployment-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p5-m3-packaging-and-single-user-deployment-baseline-implementation-plan.md)
- [2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-packaging-and-single-user-deployment-baseline.md)
- [2026-05-05-zen-agent-local-self-host-quickstart.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md)

**成功标志：**

- 本地与单用户自托管部署路径成立
- 二进制打包和配置约定明确
- 发布产物不再依赖开发期假设

**主要验收证据：**

- local profile contract tests 通过
- config precedence smoke tests 通过
- packaging/deployment smoke tests 通过
- quickstart / install 文档可执行

### P5-M4：兼容收口与 Python 旧路径退休计划

**目标：** 把 Hermes 遗留兼容路径收口为明确迁移策略。

**实施计划：**

- [2026-05-05-p5-m4-compatibility-closure-and-python-legacy-retirement-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p5-m4-compatibility-closure-and-python-legacy-retirement-implementation-plan.md)
- [2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-compatibility-closure-and-python-legacy-retirement-baseline.md)
- [2026-05-05-zen-agent-hermes-compatibility-matrix.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-hermes-compatibility-matrix.md)

**成功标志：**

- 兼容层边界明确
- 旧 Python 路径的保留与退休策略明确
- v0.1 不再无限制依赖旧单体运行时

**主要验收证据：**

- compatibility matrix 文档化
- 关键旧路径替换状态可追踪
- compatibility app snapshot tests 通过
- proto compatibility contract tests 通过
- gRPC / CLI compatibility surface tests 通过
- retired `echo` alias regression tests 通过

### P5-M5：v0.1 发布收口

**目标：** 形成可对外定义的首个正式版本。

**实施计划：**

- [2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p5-m5-v0-1-release-closure-implementation-plan.md)
- [2026-05-05-zen-agent-v0.1-release-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-v0.1-release-closure.md)
- [2026-05-05-zen-agent-v0.1-release-notes.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md)
- [2026-05-05-zen-agent-v0.1-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md)
- [2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md)
- [2026-05-05-zen-agent-local-self-host-quickstart.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-local-self-host-quickstart.md)

**成功标志：**

- 项目边界、产品能力和已知限制清晰
- 发布标准和回归标准清晰
- v0.1 可被稳定安装和使用

**主要验收证据：**

- gateway/plugin/skills、diagnostics、packaging/deployment、compatibility retirement 相关发布回归通过
- v0.1 发布说明、安装文档、兼容矩阵和已知限制清单齐备且可执行
- 至少一份最终发布收口文档明确列出：支持能力、非目标、旧 Python 路径保留/退休状态、运维入口和回滚策略
- release docs contract tests 通过
- profile-backed release closure smoke 通过

## 后续规划规则

1. Phase 5 不应重新打开 Phase 1-4 的核心 ownership 假设。
2. 生态与发布必须围绕个人版边界，不做企业化外延扩张。
3. 兼容与退休路径必须被文档化，不接受隐式遗留。

## 当前建议

当前应将 `Phase 5` 的推进理解为：

- 先提供外围接入路径
- 再提供正式观测和诊断
- 再完成打包与部署姿态
- 最后完成兼容收口和 v0.1 发布定义
