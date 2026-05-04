# Zen Agent 模块映射：从 Hermes Agent 到目标 Rust 架构

**目的：** 建立 `hermes-agent` 现有模块与 `zen-agent` 目标架构之间的映射关系，为后续阶段实施、能力迁移、兼容层设计和风险评估提供统一索引。

**范围：** 本文档讨论“模块如何映射”，不讨论每个模块的具体实施步骤。它是路线图、里程碑和后续实施计划之间的桥接文档。

## 为什么需要这份文档

`hermes-agent` 当前是一个长期演化形成的 Python 大单体，很多能力虽然已经存在，但分布在：

- 超大入口文件
- 多个运行模式
- 多种工具与外围系统
- 历史兼容逻辑

而 `zen-agent` 目标是 Rust workspace + `service/tui/cli` + `domain/core/ports/adapters/app/proto` 的分层结构。

因此，必须回答两个问题：

1. 当前 Hermes 的每块能力，在未来 Zen 中应落到哪里？
2. 哪些模块应该被“拆散重组”，而不是一比一迁移？

## 映射原则

这份模块映射应遵守以下原则：

- 不按文件名机械翻译，而按职责重组
- 不把 Python 大单体结构原封不动复制到 Rust
- 优先围绕 `service` 运行时重新组织 ownership
- 前端相关逻辑必须从核心运行时中剥离
- 企业版 `multi-agent` 的治理抽象不能成为映射目标

## Zen Agent 目标结构回顾

目标结构如下：

```text
zen-agent/
  bins/
    zen-agent-service/
    zen-agent-tui/
    zen-agent-cli/
  crates/
    zen-agent-domain/
    zen-agent-core/
    zen-agent-ports/
    zen-agent-adapters/
    zen-agent-app/
    zen-agent-proto/
```

## 一级模块映射总览

| Hermes 模块 | 当前职责 | Zen 目标落点 | 映射方式 |
|------|------|------|------|
| `run_agent.py` | 核心对话 loop、工具循环、预算、fallback、压缩等 | `zen-agent-core` + `zen-agent-app` + `zen-agent-domain` | 拆散重组 |
| `model_tools.py` | 工具发现、schema、dispatch | `zen-agent-ports` + `zen-agent-adapters` + `zen-agent-app` | 拆散重组 |
| `toolsets.py` | 工具集组合与启用策略 | `zen-agent-domain` + `zen-agent-app` | 语义重建 |
| `cli.py` | 交互式 CLI/TUI 逻辑 | `zen-agent-cli` + `zen-agent-tui` | 拆分迁移 |
| `ui-tui/` | Ink TUI | `zen-agent-tui` | 重写替代 |
| `tui_gateway/` | Python TUI 后端桥 | `zen-agent-service` + gRPC | 被吸收替代 |
| `hermes_state.py` | SQLite session 持久化 | `zen-agent-adapters/sqlite` + `zen-agent-ports` | 保留语义、重写实现 |
| `gateway/` | 多平台消息入口 | `Phase 5` 外围适配层 | 后置迁移 |
| `hermes_cli/` | 配置、命令、setup、plugins 等 | `zen-agent-cli` + `zen-agent-adapters` + 后续产品层 | 拆散后置 |
| `agent/` | prompt、memory、display、model metadata 等 | `zen-agent-core` + `zen-agent-domain` + `zen-agent-adapters` | 拆散重组 |
| `tools/` | 工具体系与运行时 | `zen-agent-ports` + `zen-agent-adapters/tools` | 分阶段迁移 |
| `plugins/` | 插件体系 | `Phase 5` | 后置 |
| `cron/` | 调度任务 | `zen-agent-app` + `zen-agent-domain` + `Phase 3/5` | 后置并重建 |
| `acp_adapter/` | IDE 集成 | 单独外围适配层 | 明确后置 |
| `batch_runner.py` | 批处理运行 | 后续工具面 | 后置 |
| `environments/` / RL | 环境与训练 | 不属于先期范围 | 明确后置 |

## 核心运行时模块映射

### 1. `run_agent.py`

当前职责过于集中，至少包含：

- 对话回合驱动
- provider 选择
- prompt 组装
- tool-call loop
- callback / streaming
- memory flush
- compression
- fallback / retry
- interrupt / budget

在 `zen-agent` 中不应再保留单文件 owner，而应拆成：

#### 映射落点

- `zen-agent-domain`
  - `Session`
  - `ConversationTurn`
  - `AgentTask`
  - `TaskState`
  - `RuntimeEvent`
- `zen-agent-core`
  - `prompt/`
  - `execution/`
  - `planning/`
  - `budget/`
  - `fallback/`
  - `compression/`
- `zen-agent-app`
  - `ChatAppService`
  - `TaskAppService`
  - `SessionAppService`

#### 映射结论

`run_agent.py` 不是迁移成一个 Rust 文件，而是被拆成：

- 领域状态
- 核心算法
- 应用服务

这是最关键的结构性重组。

### 2. `model_tools.py`

当前职责包括：

- 工具发现
- schema 汇总
- sync/async bridging
- dispatch
- toolset filtering
- 插件工具接入

在 `zen-agent` 中应拆为：

#### 映射落点

- `zen-agent-ports`
  - `ToolRegistryPort`
  - `ToolExecutorPort`
- `zen-agent-adapters/tools`
  - 各类工具适配器
  - compatibility adapter
- `zen-agent-app`
  - tool invocation orchestration
  - task/tool event emission

#### 映射结论

`model_tools.py` 的核心语义会保留，但形式从“工具总控模块”变成“端口 + 适配器 + 应用编排”。

### 3. `toolsets.py`

当前职责是：

- 工具集合定义
- 启用/禁用策略
- 平台预设

在 `zen-agent` 中不应保持原样，而应变成：

- `zen-agent-domain`
  - `ToolCapabilitySet`
  - `AssistantPolicy`
- `zen-agent-app`
  - tool enablement policy
  - profile-based tool exposure

其本质从“静态工具包列表”转向“个人运行时策略模型”。

## 前端与交互面模块映射

### 4. `cli.py`

`cli.py` 当前混合了：

- 命令入口
- REPL
- UI rendering
- slash commands
- session 操作
- 运行时控制

在 `zen-agent` 中必须拆开：

#### 映射落点

- `zen-agent-cli`
  - 非交互命令
  - 会话管理命令
  - service 管理命令
- `zen-agent-tui`
  - 交互式终端 UI
- `zen-agent-service`
  - 真正业务逻辑 owner

#### 映射结论

`cli.py` 的大部分“控制逻辑”都不应继续存在于前端，必须下沉进 service。

### 5. `ui-tui/`

当前是：

- Node + Ink 前端
- 依赖 Python gateway 作为后端

在 `zen-agent` 中：

- `ui-tui/` 不会被迁移
- 用 Rust `ratatui + crossterm + tonic` 重新实现

#### 映射落点

- `zen-agent-tui`

#### 映射结论

这是“重写替代”，不是“迁移”。

### 6. `tui_gateway/`

当前职责是：

- Python 进程承接 TUI 请求
- 把运行时与 TUI 粘合起来

在 `zen-agent` 中该层不再需要独立存在，其职责会被拆解吸收：

#### 映射落点

- gRPC 协议：`zen-agent-proto`
- 后端控制面：`zen-agent-service`
- 前端订阅客户端：`zen-agent-tui`

#### 映射结论

`tui_gateway/` 不是迁移，而是被 gRPC 架构替代。

## 状态与持久化模块映射

### 7. `hermes_state.py`

当前职责是：

- session store
- message store
- SQLite schema
- FTS search

它是最适合语义保留、实现重写的模块之一。

#### 映射落点

- `zen-agent-ports`
  - `SessionRepoPort`
  - `EventStorePort`
  - `ProjectionStorePort`
- `zen-agent-adapters/sqlite`
  - SQLite repos
  - read models

#### 映射结论

`hermes_state.py` 的核心价值在于“本地状态语义”，不是 Python 实现方式本身。Zen 应保留其本地优先思路，但把 schema 组织成：

- session
- task
- runtime event
- tool activity
- approval
- projections

## Agent 内部能力模块映射

### 8. `agent/` 子模块

`agent/` 当前是 Hermes 内部能力的集合，后续应按职责重新打散。

#### `agent/prompt_builder.py`

映射到：

- `zen-agent-core/prompt/`

#### `agent/context_compressor.py`

映射到：

- `zen-agent-core/compression/`

#### `agent/prompt_caching.py`

映射到：

- `Phase 4`
- `zen-agent-core/prompt/` 或 `fallback/` 邻近区域

先期不追平。

#### `agent/memory_manager.py`

映射到：

- `zen-agent-core/memory/`
- `zen-agent-domain` 的 memory objects
- `zen-agent-adapters` 的 memory storage

主要在 `Phase 4` 成立。

#### `agent/display.py`

映射到：

- `zen-agent-tui`

其“显示”职责不应继续留在核心运行时。

#### `agent/model_metadata.py`

映射到：

- `zen-agent-core`
  - provider / model support helpers

#### `agent/codex_responses_adapter.py`

映射到：

- `zen-agent-adapters/llm`

#### 映射结论

`agent/` 不是一个 crate，而是会被拆进：

- core
- adapters
- tui
- domain

## 工具与外围系统映射

### 9. `tools/`

当前包含：

- terminal
- browser
- file tools
- code execution
- mcp
- tool registry
- approval helpers

在 `zen-agent` 中：

#### 映射落点

- `zen-agent-ports`
  - tool execution abstractions
- `zen-agent-adapters/tools`
  - terminal adapters
  - file adapters
  - browser adapters
  - compatibility adapters
- `zen-agent-app`
  - task/tool orchestration

#### 映射结论

不会先全量迁移，而是：

- 先建立接口
- 再迁高频路径
- 其他通过兼容层过渡

### 10. `gateway/`

当前职责是多平台消息接入。

在 `zen-agent` 中：

- 不属于先期核心
- 更适合作为 `Phase 5` 外围接入面

#### 映射落点

- 未来 `gateway adapter layer`
- 通过 gRPC / service 访问核心运行时

#### 映射结论

`gateway/` 后置，且不应成为核心运行时 owner。

### 11. `plugins/`

当前包括：

- 通用 plugins
- memory provider plugins
- context engine plugins

在 `zen-agent` 中：

- 插件系统整体后置
- 先做稳定内核和少量扩展接口

#### 映射落点

- `Phase 5`
- `zen-agent-ports`
- `zen-agent-adapters/plugins`

#### 映射结论

插件不是先期骨架的一部分。

### 12. `cron/`

当前职责是调度任务。

在 `zen-agent` 中：

- 最小 scheduler / deferred work 语义应在 `Phase 3`
- 完整 cron / product surface 更适合后续阶段

#### 映射落点

- `zen-agent-domain`
  - `BackgroundJob`
  - `SchedulePolicy`
- `zen-agent-app`
  - `BackgroundJobAppService`
- `zen-agent-adapters`
  - scheduler storage

## 明确后置或不纳入先期范围的模块

### 13. `acp_adapter/`

结论：

- 明确后置
- 不进入先期平台建设主线

### 14. `batch_runner.py`

结论：

- 后置
- 更接近后续工具或批处理产品面

### 15. `environments/` 与 RL 相关能力

结论：

- 不属于当前 `zen-agent` 先期范围
- 不应污染个人版项目边界

## 模块映射的实际含义

这份映射文档意味着：

### 不是所有 Hermes 模块都要“一比一迁移”

很多模块会出现三种处理方式：

- `语义保留 + 实现重写`
- `拆散重组`
- `明确后置或废弃`

### Zen 的核心是“重组 ownership”

最本质的变化不是语言从 Python 变成 Rust，而是 ownership 改变：

- 前端不再拥有运行时事实
- service 成为唯一 owner
- 核心运行逻辑不再集中在一个超大入口文件
- 工具、会话、任务、审批被拆成正式对象与服务

### 这份文档是后续实施计划的索引

后续如果要写实施计划，应优先引用这份映射文档，先说明：

- 当前要迁的是 Hermes 的哪一块能力
- 在 Zen 中会落到哪个 crate / binary / control-plane
- 这次工作是“保留语义”、“拆散重组”还是“后置不做”

## 当前建议

当前应保持以下理解：

- `run_agent.py`、`model_tools.py`、`cli.py` 是最需要重组的三块
- `hermes_state.py` 是最适合优先保留语义的模块
- `ui-tui/` 和 `tui_gateway/` 是最明确的替代重写对象
- `gateway/`、`plugins/`、`cron/`、`acp_adapter/` 是应明确后置的外围系统
- 任何实施计划如果默认按 Hermes 文件一比一翻译到 Rust，基本上就是方向错了
