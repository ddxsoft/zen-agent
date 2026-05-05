# Zen Agent Phase 1 开发里程碑与规划约束

**目的：** 定义 `Phase 1` 的里程碑层，确保后续实现始终围绕 workspace、control-plane 与运行时骨架展开，而不是提前膨胀为完整 Agent 迁移。

**范围：** 本文档定义 `Phase 1` 的里程碑序列、验收边界，以及所有后续 `Phase 1` 工作必须满足的规划规则。它不是实施计划。

**Phase 编号约束：** 本文档采用冻结后的 `Phase 1-5` 编号体系；`Phase 0` 仅表示已完成的架构冻结前置阶段，不再作为执行中里程碑编号。

## 规划模型

`Phase 1` 规划分为两层：

### Layer 1：里程碑

里程碑回答：

- 这个阶段到底要证明什么能力？
- 需要哪些验收证据？
- 哪些内容必须明确排除？

### Layer 2：后续实施工作

后续实施工作回答：

- 当前到底要完成哪个窄切片？
- 哪些文件、测试和二进制边界会受影响？
- 这个切片补齐的是哪个里程碑验收缺口？

## 当前架构约束

每一个 `Phase 1` 里程碑都必须保持以下约束：

- `service` 必须成为运行时真相源
- `tui` 和 `cli` 必须是 thin client
- gRPC control-plane 必须先于复杂业务语义稳定
- workspace / crate 边界必须为后续阶段提供稳定承载
- 不把聊天 loop、memory、tools、scheduler 提前塞进骨架阶段

## Phase 1 里程碑路线图

### P1-M1：Workspace 与 crate 边界基线

**目标：** 建立可编译、可测试、可扩展的 Rust workspace 与核心 crate 图。

**成功标志：**

- `bins/` 与 `crates/` 目录结构成立
- `domain/core/ports/adapters/app/proto` 的职责拆分成立
- workspace 可通过最小 smoke test
- 文档中声明的目录结构与代码结构一致

**主要验收证据：**

- workspace 编译通过
- crate 依赖方向清晰且可记录
- 没有把 UI、adapter、domain 混在同一个 crate
- 实施计划：[2026-05-04-p1-m1-workspace-crate-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p1-m1-workspace-crate-baseline-implementation-plan.md)
- 边界冻结：[2026-05-04-zen-agent-workspace-crate-boundaries.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-workspace-crate-boundaries.md)

**不要把 P1-M1 扩展成：**

- 完整业务实现
- 工具系统迁移
- 数据库 schema 设计完结

### P1-M2：gRPC control-plane 与 service shell 基线

**目标：** 建立最小可启动的 `zen-agent-service` 与 gRPC service 边界。

**成功标志：**

- proto 文件和 codegen 流程成立
- `zen-agent-service` 可以启动并暴露最小 RPC
- health / version / session shell 等最小接口成立
- service 不依赖 TUI 才能运行

**主要验收证据：**

- gRPC smoke tests 通过
- service 进程可被独立启动
- proto 结构足够支撑 Phase 2 扩展
- 实施计划：[2026-05-04-p1-m2-grpc-control-plane-service-shell-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p1-m2-grpc-control-plane-service-shell-implementation-plan.md)
- 控制面基线：[2026-05-04-zen-agent-grpc-control-plane-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-grpc-control-plane-baseline.md)

**不要把 P1-M2 扩展成：**

- 完整聊天协议
- 事件日志平台
- 多任务调度

### P1-M3：TUI / CLI 薄客户端基线

**目标：** 让 `zen-agent-tui` 与 `zen-agent-cli` 成为真正消费 control-plane 的客户端。

**成功标志：**

- TUI 能连接 service 并显示最小状态
- CLI 能调用最小 RPC
- 前端无本地运行时事实源
- 前端断开不会影响 service 存活

**主要验收证据：**

- CLI/TUI 连接测试通过
- 断开重连语义清晰
- 没有把业务逻辑重新塞回前端
- 实施计划：[2026-05-04-p1-m3-tui-cli-thin-client-baseline-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p1-m3-tui-cli-thin-client-baseline-implementation-plan.md)
- Thin client 基线：[2026-05-04-zen-agent-thin-client-baseline.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-thin-client-baseline.md)

**不要把 P1-M3 扩展成：**

- 完整产品体验打磨
- transcript / markdown / tool activity 富渲染
- 本地逻辑 fallback runtime

### P1-M4：架构收口与 Phase 2 入口冻结

**目标：** 把 Phase 1 的 binary ownership、proto 边界、crate 依赖方向和文档关系冻结下来。

**成功标志：**

- Phase 1 之后不需要重新打开 binary ownership 假设
- control-plane、workspace、crate 边界被记录
- Phase 2 的扩展入口清晰

**主要验收证据：**

- 有正式的阶段收口结论
- 关键依赖 DAG 已记录
- 进入 Phase 2 不需要回头返工 Phase 1 的基本骨架
- 实施计划：[2026-05-04-p1-m4-phase-1-closure-and-phase-2-entry-freeze-implementation-plan.md](/e:/taiyi-soft/zen-agent/docs/plans/v0.1/2026-05-04-p1-m4-phase-1-closure-and-phase-2-entry-freeze-implementation-plan.md)
- Phase 1 收口：[2026-05-04-zen-agent-phase-1-closure.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-1-closure.md)
- Phase 2 入口：[2026-05-04-zen-agent-phase-2-entry-surface.md](/e:/taiyi-soft/zen-agent/docs/architecture/v0.1/2026-05-04-zen-agent-phase-2-entry-surface.md)

**不要把 P1-M4 扩展成：**

- Phase 2 的业务实现
- 对 future tooling 的提前抽象
- 插件生态设计定稿

## 后续规划规则

1. 如果某项工作不能提升 `P1-M1` 到 `P1-M4` 的验收通过率，它就不应属于 `Phase 1`。
2. Phase 1 必须优先证明“后端骨架存在”，而不是“业务能力已经丰富”。
3. 任何把前端重新变成运行时 owner 的设计，都视为违反本阶段目标。
4. 任何提前引入 memory、scheduler、tool orchestration 的设计，都必须被重新归类到后续阶段。

## 当前建议

当前应将 `Phase 1` 的推进理解为：

- `P1-M1`：先稳定 workspace 和 crate 边界
- `P1-M2`：再稳定 service 与 proto
- `P1-M3`：然后让前端成为真正的客户端
- `P1-M4`：最后做架构收口，为 Phase 2 让路
