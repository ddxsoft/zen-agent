# Zen Agent Phase 4 开发里程碑与规划约束

**目的：** 定义 `Phase 4` 的里程碑层，使 `zen-agent` 补齐长期个人使用所需的记忆、恢复、工具迁移与策略硬化能力。

**范围：** 本文档定义 `Phase 4` 的里程碑、验收边界和规划护栏。它不是实施计划。

## Phase 4 的阶段目标

`Phase 4` 的目标是把平台从“可运行”提升到“适合长期使用”，重点是 memory、compression、恢复、工具兼容与策略 contract。

## 当前架构约束

每一个 `Phase 4` 里程碑都必须保持以下约束：

- memory 仍然是个人场景 memory，不演化为企业知识平台
- compression / recovery 必须服务于长会话和长期任务
- 工具迁移优先高频路径，不追求一次性全量 Rust 化
- policy / budget / sandbox 应保持个人级而不是企业级

## Phase 4 里程碑路线图

### P4-M1：个人记忆基座与上下文注入

**目标：** 建立个人记忆、会话记忆、工作区记忆的最小 substrate。

**实施计划：**

- [2026-05-05-p4-m1-personal-memory-substrate-and-context-injection-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p4-m1-personal-memory-substrate-and-context-injection-implementation-plan.md)
- [2026-05-05-zen-agent-personal-memory-substrate-and-context-injection-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-personal-memory-substrate-and-context-injection-baseline.md)

**成功标志：**

- memory object 与 storage 成立
- prompt/context 能注入最小记忆块
- memory 与 session/task 关系明确

**主要验收证据：**

- memory adapter 测试通过
- context injection 集成测试通过
- memory baseline 文档冻结 `USER/WORKSPACE/SESSION` scope 与 deferred items

### P4-M2：Compression 与恢复硬化

**目标：** 让长会话、长任务、断点恢复具备正式语义。

**实施计划：**

- [2026-05-05-p4-m2-compression-and-recovery-hardening-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p4-m2-compression-and-recovery-hardening-implementation-plan.md)
- [2026-05-05-zen-agent-compression-and-recovery-hardening-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-compression-and-recovery-hardening-baseline.md)

**成功标志：**

- compression policy 成立
- recovery path 可测试
- resume 不是脆弱的最佳努力行为

**主要验收证据：**

- compression/recovery 测试通过
- 中断恢复回归测试通过

### P4-M3：工具兼容层与原生高频工具基线

**目标：** 在不阻塞整体迁移的前提下，建立旧工具兼容层与新原生工具路径。

**实施计划：**

- [2026-05-05-p4-m3-tool-compatibility-and-native-tools-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p4-m3-tool-compatibility-and-native-tools-baseline-implementation-plan.md)
- [2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-tool-compatibility-and-native-tools-baseline.md)

**成功标志：**

- 高频工具路径可用
- compatibility adapter 可承接尚未原生化的能力
- 工具注册和执行边界稳定

**主要验收证据：**

- tool adapter 集成测试通过
- 核心高频工具 smoke tests 通过
- 未注册工具失败路径回归通过

### P4-M4：Policy、budget 与 sandbox contract 硬化

**目标：** 把个人级策略约束正式化。

**实施计划：**

- [2026-05-05-p4-m4-policy-budget-and-sandbox-contract-hardening-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-05-p4-m4-policy-budget-and-sandbox-contract-hardening-implementation-plan.md)
- [2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-05-zen-agent-policy-budget-and-sandbox-contract-baseline.md)

**成功标志：**

- budget policy 成立
- tool allowlist / approval policy 成立
- sandbox contract 清晰

**主要验收证据：**

- policy / budget / sandbox 测试通过
- 审批与限制路径回归通过
- policy/budget/sandbox runtime smoke、tool approval/runtime 回归、gRPC tool event stream 回归通过

### P4-M5：Phase 4 收口与产品稳定性入口冻结

**目标：** 把长期个人使用的核心 contract 收口成产品稳定前提。

**成功标志：**

- 长会话、长任务、memory、工具、策略不再依赖临时性实现
- Phase 5 可以在稳定平台之上做产品化与发布

**主要验收证据：**

- memory、compression/recovery、tool compatibility/high-frequency tool path、policy/budget/sandbox 的集成回归测试通过
- 至少一条长会话和一条长任务恢复路径的端到端 smoke test 通过
- 至少一份阶段收口文档明确列出已稳定的长期使用 contract、仍保留的兼容层边界，以及进入 `Phase 5` 后的产品化/发布前提

## 后续规划规则

1. Phase 4 只补齐个人长期使用能力，不扩展成通用平台研究。
2. 工具迁移必须按高频路径优先，而不是追求覆盖率数字。
3. 任何新策略抽象都必须回答“个人助手为什么需要它”。

## 当前建议

当前应将 `Phase 4` 的推进理解为：

- 先让 memory 成立
- 再让 compression / recovery 可靠
- 再补工具兼容层和原生高频路径
- 最后把 policy / budget / sandbox 正式化
