# Zen Agent 先期能力范围与 Hermes Agent 对照

**目的：** 明确 `zen-agent` 在先期阶段相对当前 `hermes-agent` 能实现哪些能力、只能实现到什么程度、哪些能力明确后置，从而为路线图和里程碑提供现实边界。

**范围：** 本文档只讨论 `zen-agent` 的先期能力范围。这里的“先期”主要对应项目路线图中的 `Phase 1`、`Phase 2`，以及 `Phase 3` 早期的最小任务运行时能力。它不是完整能力追平清单。

## 为什么需要这份文档

`hermes-agent` 当前已经是一个能力面很宽的成熟系统，包含：

- 核心对话循环
- CLI / TUI / gateway
- session 持久化
- 工具体系
- memory / compression
- plugins / skills
- cron / background process
- ACP / batch / RL 等外围能力

而 `zen-agent` 的先期目标不是立即全量追平，而是先把最关键的后端平台能力做成立。因此，需要一份文档明确：

- 哪些 Hermes 能力会在先期被继承
- 哪些只会做最小版
- 哪些必须明确后置

## 先期范围定义

本文档中的“先期能力”按以下范围理解：

- `Phase 1`：Workspace、Control Plane 与运行时骨架
- `Phase 2`：最小聊天运行时与会话闭环
- `Phase 3` 早期：任务/事件基线、后台任务最小能力、审批与等待态最小能力

不包括：

- `Phase 4` 的 memory / compression / 高频工具加固
- `Phase 5` 的产品化、gateway、生态接口和发布姿态

## 总体判断

`zen-agent` 先期能优先实现的，不是 `hermes-agent` “最丰富”的那部分能力，而是最适合沉淀为长期后端平台底座的那部分能力：

- 会话运行时
- 后端独立运行
- 前后端解耦
- 状态持久化
- 任务 / 事件模型
- 基础可观测性
- 中断 / 恢复

而 Hermes 当前那些“生态型、历史兼容型、功能面很宽”的能力，在先期不会追平。

## 能力对照矩阵

| Hermes 模块 / 能力 | `zen-agent` 先期可实现程度 | 判断 |
|------|----------------------------|------|
| `run_agent.py` 核心对话 loop | 可实现最小版 | 单会话、基本多轮、基本流式输出、resume、interrupt 可做 |
| `hermes_state.py` 会话持久化 | 可实现 | SQLite session / event store 很适合作为先期基础 |
| `cli.py` 基础命令入口 | 可实现最小版 | 可先支持 `chat`、`resume`、`sessions`、`service status` |
| `ui-tui + tui_gateway` | 可实现替代版 | 先做 gRPC thin TUI，不追平现有全部交互细节 |
| TUI / CLI 与运行时解耦 | 可实现，且比 Hermes 更早成立 | 这是重构的核心收益之一 |
| transcript / streaming | 可实现 | 属于 Phase 2 核心能力 |
| session resume / reconnect | 可实现 | 属于先期重点能力 |
| 后端独立运行 | 可实现 | `zen-agent-service` 先期就应能常驻运行 |
| 多任务基线 | 可实现最小版 | Phase 3 早期建立显式 task lifecycle |
| 任务状态观察 | 可实现最小版 | `list/get/watch task` 适合作为先期 control-plane |
| 审批等待态 | 可实现最小版 | 先做 `waiting_approval` 及最小响应路径 |
| 后台任务持续运行 | 可实现最小版 | 属于 Zen 的重点方向之一 |

## 先期可实现的核心能力

### 1. 会话运行时

先期 `zen-agent` 可以承接 `hermes-agent` 中最核心的会话能力，包括：

- 启动新会话
- 提交用户输入
- 驱动最小模型调用回合
- 返回 assistant 响应
- 持久化 transcript
- 恢复既有会话
- 处理中断与重连

这是对 `run_agent.py + hermes_state.py` 最核心部分的抽取，但只做最小可用路径，不追平 Hermes 内部所有复杂分支。

### 2. 独立后端 service

这是 `zen-agent` 先期最重要的新增能力之一。

先期应成立：

- `zen-agent-service` 作为独立进程运行
- TUI 与 CLI 都通过 gRPC 访问它
- 前端断开后后端继续活着
- service 成为唯一运行时真相源

这一点不是单纯复刻 Hermes，而是对 Hermes 当前运行模式的结构性升级。

### 3. Thin TUI / CLI

先期 `zen-agent` 可以做出 Hermes 的基础替代能力：

- TUI 连接 service 并展示最小状态
- CLI 调用 service 的最小 RPC
- transcript 和状态来自后端
- resume / reconnect 不依赖本地运行时状态

但先期不会追平 Hermes 当前 TUI 的完整体验，例如：

- 丰富的交互快捷键
- 复杂 overlay / picker / queue editing
- 历史 UI 细节和渲染打磨

### 4. 任务 / 事件基线

这是 `zen-agent` 相对 Hermes 最关键的升级方向。

先期可以成立：

- 显式任务对象
- 显式任务状态机
- task 与 session 的关联
- runtime event store
- 基础事件订阅
- 最小后台 job 或 deferred work 路径

这会让系统从“单轮会话型 Agent”向“长期后台运行时”迈出第一步。

### 5. 最小工具 / 审批能力

先期 `zen-agent` 可以建立最小工具与审批状态语义：

- 最小工具调用事件
- 最小工具活动可视化
- 最小审批等待态
- 批准 / 拒绝的基本路径

但先期不会追平 Hermes 当前的大工具面和复杂表现层。

## 先期只能做窄切片的能力

| Hermes 模块 / 能力 | `zen-agent` 先期状态 | 说明 |
|------|----------------------|------|
| `model_tools.py` 工具调用体系 | 只做最小子集 | 不会先整体搬迁 Hermes 的大工具体系 |
| `toolsets.py` 全量工具集 | 不会先追平 | 先做高频核心路径，其余后置 |
| tool progress / activity | 可做基础版 | 先把 tool activity 事件化，不追求完整 UI 体验 |
| background process 管理 | 可做最小版 | 先满足“后端继续跑”，不先做所有通知和细节 |
| config / profile | 可做基础版 | 先建立最小配置与 profile contract |
| skills / context injection | 可做最小版 | 先支持最基础上下文注入 |
| provider runtime | 可做最小兼容版 | 先支持少量核心 provider |
| approval flow | 可做最小版 | 先有状态机和响应路径，不先做复杂治理逻辑 |

### 这些能力为什么只能做窄切片

这些能力共同特点是：

- Hermes 历史积累深
- 细节多
- 与旧运行时强耦合
- 不适合在平台骨架未稳定前全量迁移

因此，先期策略应是：

- 只证明最小 contract 成立
- 把复杂细节推迟到后续阶段
- 用 compatibility adapter 承接暂未原生化的路径

## 先期明确不会实现的能力

| Hermes 模块 / 能力 | `zen-agent` 先期结论 | 说明 |
|------|----------------------|------|
| `gateway/` 多平台消息接入 | 不会先做 | 更适合放到 Phase 5 |
| `cron/` 完整调度体系 | 不会先全做 | Phase 3 只做最小后台任务语义 |
| `plugins/` 全量插件系统 | 不会先做 | 先稳定核心 runtime |
| `plugins/memory` 多 memory provider | 不会先做 | 先做个人版 memory substrate |
| `plugins/context_engine` | 不会先做 | 太早抽象收益不高 |
| `acp_adapter/` IDE 集成 | 不会先做 | 明显后置 |
| `batch_runner.py` | 不会先做 | 不属于先期平台核心 |
| `environments/` / RL / Atropos | 不会先做 | 不属于个人后端平台先期目标 |
| website/docs/tooling 全套生态 | 不会先做 | 先把 runtime 做成立 |
| 复杂 fallback / compression / prompt caching 全细节 | 不会先追平 | 更适合放到 Phase 4 |

## 如果按 Hermes 模块来理解，Zen 先期优先做什么

如果按 Hermes 现有模块来映射，`zen-agent` 先期重点应放在以下五类：

### 1. 会话运行时

主要对应：

- `run_agent.py`
- `hermes_state.py`

这里只实现最核心的会话与状态闭环，不追求所有高级分支。

### 2. 独立 service

这是 Hermes 当前没有完全一等化、但 `zen-agent` 必须最早成立的核心。

主要体现为：

- 独立 service 进程
- 独立 runtime state
- gRPC control-plane

### 3. Thin TUI / CLI

主要对应：

- `cli.py`
- `ui-tui`
- `tui_gateway`

但 `zen-agent` 的先期目标不是复刻现有交互，而是先让前端真正成为客户端。

### 4. 任务与事件基线

这是对 Hermes 当前“会话型 loop”的重要升级。

先期重点是：

- 显式任务对象
- 显式事件流
- 最小后台任务能力

### 5. 最小工具 / 审批能力

先期只覆盖支撑后台运行时和基本控制面的核心路径，不以工具数量为目标。

## 先期能力边界结论

先期 `zen-agent` 能优先实现的是：

- 会话
- 状态持久化
- 后端独立运行
- 前后端解耦
- 任务 / 事件
- 基础观察与恢复

先期 `zen-agent` 不会追平的是：

- 全量工具
- 全量 gateway
- 全量 plugin / skills / provider / config 体系
- ACP / RL / batch / 复杂外围系统
- Hermes 的全部历史兼容细节

因此，应把 `zen-agent` 先期能力理解为：

> 它优先实现的是 `hermes-agent` 中最适合沉淀为长期平台底座的能力，而不是最适合短期展示功能广度的能力。

## 对路线图的约束含义

这份文档对后续路线图和里程碑的约束含义是：

1. `Phase 1` 和 `Phase 2` 不应被全量工具、gateway、plugin 迁移工作淹没。
2. `Phase 3` 的重点必须是任务 / 事件 / 后台运行时，而不是外围生态。
3. 如果某项工作不能明显提升先期平台能力，它大概率不该进入当前开发窗口。
4. 所有“能力对比 Hermes 还不够强”的判断，都必须结合阶段目标理解，而不是直接按功能数量比较。

## 当前建议

当前应保持以下理解：

- 先期 `zen-agent` 会在平台骨架、运行时边界和长期后台能力上优于 Hermes
- 先期 `zen-agent` 会在生态宽度、工具数量、外围集成和成熟细节上弱于 Hermes
- 这不是失败，而是路线图刻意设计出来的取舍

只有在这个边界稳定之后，后续阶段才适合逐步追平 Hermes 的更宽能力面。
