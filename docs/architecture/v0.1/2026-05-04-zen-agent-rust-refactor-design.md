# Zen Agent Rust 重构设计方案

> 项目名：`zen-agent`
> 日期：2026-05-04
> 目标：借鉴 `E:\taiyi-soft\tyagent-os\multi-agent` 的框架设计与技术栈，以 Rust 重构 `D:\hermes-agent`，并保持产品定位为个人 Agent 助手。

## 1. 背景与目标

当前 `hermes-agent` 已具备完整的个人 Agent 能力，但核心运行时存在明显的大单体特征：

- `run_agent.py` 承担核心对话循环、工具调度、预算控制、压缩、fallback 等过多职责
- `cli.py`、`tui_gateway`、`gateway`、`hermes_state.py` 与核心运行时耦合较深
- TUI 当前采用 `Node/Ink + Python gateway + stdio JSON-RPC`，部署和调试链路较长
- 核心循环仍以同步会话驱动为主，不利于统一承载后台任务、审批、中断恢复和事件订阅

相比之下，`multi-agent` 已形成更清晰的 Rust 架构特征：

- Workspace 内拆分 `multi-agent-service` 与 `multi-agent-tui` 独立二进制
- 通过 gRPC 定义稳定的 control-plane 边界
- 采用 `ports/adapters` 分层，将 orchestration 与 runtime substrate 解耦
- 将运行时事实、事件、投影和 operator-facing API 显式建模

`zen-agent` 的目标不是把 `hermes-agent` 改造成企业级多智能体编排平台，而是：

- 继承 `hermes-agent` 的个人助手定位
- 借鉴 `multi-agent` 的 Rust 技术栈、边界拆分和可演进架构
- 将核心能力封装为“个人版 AgentOS 底座”
- 把 Service 和 TUI 拆成独立二进制，通过 gRPC 通信
- 将运行时升级为任务/事件驱动模型

## 2. 产品定位

### 2.1 Zen Agent 的定位

`zen-agent` 定位为个人 Agent 助手，服务对象是单个用户或单个操作者，强调：

- 本地优先或单用户自托管
- 强会话连续性
- 强工作区上下文
- 强工具执行能力
- 强可恢复、可审计、可中断能力

### 2.2 与 Multi-Agent 的边界区别

`multi-agent` 面向企业组织编排，强调：

- 角色治理
- 多工作流拓扑
- operator cockpit
- approval/policy 组织边界
- runtime inventory / namespace / execution team

`zen-agent` 不直接继承这些企业治理语义，而只借鉴其底层设计方法：

- 借鉴：workspace 划分、ports/adapters、gRPC control-plane、事件与投影建模
- 不照搬：RoleContract、ExecutionTeam、企业 namespace、多角色组织治理

结论：`zen-agent` 是个人版 AgentOS，不是企业版 multi-agent 的裁剪版。

### 2.3 项目定位总结

综合本方案讨论，`zen-agent` 的项目定位可以归纳为：

- 一个面向单用户、单操作者的个人 Agent 后端平台
- 一个以长期常驻、后台运行、多任务处理为目标的个人运行时
- 一个以前后端解耦、后端自治为目标的 Agent 系统，而不是仅限交互式命令行工具
- 一个借鉴 `multi-agent` 工程方法、但不继承其企业治理语义的个人版 AgentOS
- 一个优先服务“个人持续工作流”的系统，而不是企业组织编排系统

换句话说，`zen-agent` 既不是当前 `hermes-agent` 的语法级 Rust 重写，也不是 `multi-agent` 的个人缩减版，而是一个面向个人场景、强调长期运行和任务执行的下一代 Agent 基座。

### 2.4 对照 `multi-agent` 的企业版与个人版边界

为了避免设计过程中把企业版抽象误带入个人版，本节明确对照 `multi-agent` 与 `zen-agent` 的定位差异。

#### 企业版 `multi-agent` 的典型关注点

从当前 `multi-agent` 项目的结构与文档来看，它重点解决的是企业级组织编排问题，典型关注点包括：

- 多角色治理与职责边界
- workflow / topology / execution team 等协作拓扑
- namespace、runtime inventory、operator-facing control-plane
- 审批链、策略链、组织级可见性
- 多执行单元协作、handoff、review、rework、projection

这类系统的核心问题是：

- 多个角色如何协作
- 多个流程如何治理
- 操作员如何观察和干预组织级执行
- 执行层与治理层如何解耦

#### 个人版 `zen-agent` 的核心问题

`zen-agent` 要解决的不是组织协作，而是个人持续工作流问题。它的核心问题是：

- 一个用户如何长期使用同一个 Agent 运行时
- 一个后端如何长时间执行多个不同任务
- 前端断开后任务如何继续推进
- 用户稍后回来如何看到完整状态、事件、审批和产出
- 系统如何在个人场景下做到可恢复、可中断、可观测

也就是说，`zen-agent` 的主问题域不是“组织”，而是“个人运行时”。

#### 企业版与个人版能力边界矩阵

| 维度 | 企业版 `multi-agent` | 个人版 `zen-agent` |
|------|----------------------|--------------------|
| 服务对象 | 团队、组织、多个操作员 | 单用户、单操作者 |
| 核心问题 | 组织编排与治理 | 个人持续工作流与长期运行 |
| 运行时视角 | 多角色、多执行单元、多命名空间 | 单主体、多任务、单用户上下文 |
| 协作模型 | handoff / review / rework / execution team | 个人任务、后台任务、工具任务、等待态任务 |
| 控制面 | operator cockpit / orchestration control-plane | personal control-plane / runtime console |
| 状态模型 | project run / workflow node / team projection | session / task / tool activity / approval / artifact |
| 策略模型 | 组织级 policy、approval、namespace 边界 | 个人级 policy、tool allowlist、budget、approval |
| 可见性对象 | 团队状态、运行时清单、角色协作态 | 个人任务列表、事件流、审批队列、会话与产物 |
| 目标产物 | 企业多智能体编排服务 | 个人 Agent 后端平台 |

#### `zen-agent` 明确包含的范围

以下内容属于 `zen-agent` 个人版的项目范围：

- 单用户长期常驻运行时
- 多任务后台执行
- 前后端解耦的 `service + tui + cli`
- 会话、任务、工具活动、审批、事件、产物的一等建模
- 个人工作区上下文、个人记忆、个人技能系统
- 本地优先或单用户自托管部署
- 个人级策略控制：预算、工具权限、审批、恢复

#### `zen-agent` 明确不包含的范围

以下内容不属于当前 `zen-agent` 的目标范围，原则上不应进入核心领域模型：

- 企业组织治理
- 多角色组织契约体系
- 多 namespace 编排模型
- execution team / team projection / role binding
- operator cockpit 式组织控制台
- 复杂组织审批链和跨团队治理语义
- 面向企业资源平面的 runtime inventory authority

如果后续确有需要，这些能力也应作为未来独立上层产品考虑，而不是提前压进个人版底座。

#### `zen-agent` 对 `multi-agent` 的借鉴边界

`zen-agent` 对 `multi-agent` 的借鉴应当严格限定在工程方法和运行时边界设计上，具体包括：

- 借鉴 Rust workspace 拆分
- 借鉴 `service` / `tui` 二进制分离
- 借鉴 gRPC control-plane
- 借鉴 `ports/adapters` 分层
- 借鉴事件、投影、运行时事实显式建模
- 借鉴 substrate 与 control-plane 解耦

但不直接继承以下企业语义对象：

- `RoleContract`
- `ExecutionTeamSession`
- `TopologyPolicy`
- 企业 namespace 传播模型
- operator-facing team / workflow projection

#### 个人版项目界限结论

因此，`zen-agent` 的项目界限可以明确表述为：

> `zen-agent` 是一个面向单用户、长期后台运行、多任务处理、前后端解耦、可观测可恢复的个人 Agent 后端平台。

它借鉴 `multi-agent` 的是工程形态，不是企业治理语义；它要建设的是个人版 AgentOS，而不是企业版 orchestration service 的精简副本。

## 3. 设计原则

### 3.1 产品定位优先于技术迁移

所有重构决策以“个人助手体验”优先，而不是为了追求企业级编排复杂度。

### 3.2 底座与表现层分离

TUI、CLI、Gateway、未来桌面端都不直接持有 Agent 运行时真相源，只通过 Service 访问。

### 3.3 运行时真相源唯一

任务状态、会话状态、事件日志、审批状态、工具执行状态必须由 `zen-agent-service` 统一持有。

### 3.4 事件驱动替代隐式同步循环

用户输入、工具调用、模型响应、审批、中断、恢复、后台任务都应显式建模为命令与事件。

### 3.5 可渐进迁移

允许先覆盖高价值路径，再逐步替换 Python 实现，避免一次性重写带来的交付风险。

### 3.6 设计目标总结

`zen-agent` 的设计目标总结如下：

- 将 `hermes-agent` 的核心能力沉淀为可持续演进的 Rust 底座
- 把 `service` 与 `tui` 拆分为独立二进制，并通过 gRPC 建立稳定控制面
- 让后端可以在无前端依赖的情况下长期运行、执行、等待、恢复和继续推进任务
- 让任务、事件、审批、工具活动、会话状态成为显式一等对象
- 让 TUI、CLI、未来桌面端、Gateway 等入口共享同一运行时真相源
- 在保持个人助手定位的前提下，提高可观测性、恢复性、扩展性和长期维护性
- 以阶段性迁移的方式降低重构风险，而不是追求一次性全量替换

### 3.7 设计哲学总结

`zen-agent` 的设计哲学总结如下：

- 运行时优先于界面：前端只是控制台，后端才是系统本体
- 显式优先于隐式：重要状态变化必须通过命令、事件、投影表达，而不是埋在大循环和隐式副作用里
- 长期可演进优先于短期堆功能：宁可前期慢一些，也要避免继续放大单体耦合
- 个人场景优先于企业抽象：只有个人助手真的需要的概念才进入领域模型
- 稳定边界优先于局部便利：通过 gRPC、ports/adapters、状态机保持模块关系清晰
- 渐进替换优先于一次性推翻：先建立新骨架，再逐步迁移旧能力
- 可观察、可恢复、可中断是基础能力，不是附属特性

这些哲学决定了 `zen-agent` 的取舍方向：它追求的不是“最快复刻当前功能”，而是“构建一个适合未来多年持续演进的个人 Agent 运行时平台”。

## 4. 总体架构

推荐采用 Rust workspace：

```text
zen-agent/
  Cargo.toml
  crates/
    zen-agent-domain/
    zen-agent-core/
    zen-agent-ports/
    zen-agent-adapters/
    zen-agent-app/
    zen-agent-proto/
  bins/
    zen-agent-service/
    zen-agent-tui/
    zen-agent-cli/
  docs/
    plans/
```

总体运行关系：

```text
User
  -> zen-agent-tui / zen-agent-cli
      -> gRPC
          -> zen-agent-service
               -> app services
               -> domain state machine
               -> ports
               -> adapters
                    -> sqlite
                    -> fs workspace
                    -> llm providers
                    -> tool runtime
                    -> plugin/skill registry
```

## 5. 分层设计

## 5.1 `zen-agent-domain`

职责：定义纯领域模型、状态机、事件和不变量，不依赖具体基础设施。

核心对象建议包括：

- `Session`
- `ConversationTurn`
- `AgentTask`
- `TaskStep`
- `ToolCall`
- `ApprovalRequest`
- `MemoryNote`
- `Artifact`
- `RuntimeEvent`
- `UserProfile`
- `WorkspaceContext`
- `AssistantPolicy`

关键状态机：

- Session lifecycle：`Idle -> Running -> WaitingApproval -> Interrupted -> Completed`
- Task lifecycle：`Queued -> Planned -> Executing -> WaitingTool -> WaitingApproval -> Completed/Failed/Canceled`
- Tool lifecycle：`Requested -> Running -> Succeeded/Failed/Denied`

领域层只定义规则，不负责 I/O。

## 5.2 `zen-agent-core`

职责：将 `hermes-agent` 当前核心能力抽象为“个人 Agent 底座”。

建议承载：

- Prompt assembly
- Context management
- Memory injection
- Tool selection policy
- Iteration / token budget policy
- LLM turn planner
- Tool-result folding
- Compression policy
- Fallback policy

这层是 `run_agent.py` 的 Rust 化替代，但不再表现为一个超大单文件，而是拆成可组合组件：

- `prompt/`
- `memory/`
- `planning/`
- `execution/`
- `compression/`
- `budget/`
- `fallback/`

`zen-agent-core` 不直接暴露 UI 概念，也不直接依赖 gRPC。

## 5.3 `zen-agent-ports`

职责：定义对外依赖抽象接口，借鉴 `multi-agent-service/src/ports.rs` 的做法。

建议端口包括：

- `LlmPort`
- `SessionRepoPort`
- `EventStorePort`
- `ProjectionStorePort`
- `ToolRegistryPort`
- `ToolExecutorPort`
- `WorkspacePort`
- `MemoryPort`
- `ArtifactPort`
- `ApprovalPort`
- `SkillCatalogPort`
- `ConfigPort`
- `PluginPort`

设计原则：

- 先允许同步 trait + adapter 内部异步桥接，降低初期复杂度
- 长期再视情况演进到 async trait surface

## 5.4 `zen-agent-adapters`

职责：提供端口的基础设施实现。

建议子模块：

- `sqlite/`
  - session repo
  - event store
  - projection store
- `fs/`
  - workspace files
  - config files
  - local memory files
- `llm/`
  - OpenAI Responses
  - OpenAI-compatible chat completions
  - Anthropic Messages
- `tools/`
  - local terminal
  - browser/runtime sandbox
  - file tools
  - code execution
- `grpc/`
  - service handlers
  - tonic client
- `skills/`
  - local skill registry
- `plugins/`
  - 第一阶段先做静态或轻量动态加载

## 5.5 `zen-agent-app`

职责：承载应用服务与用例编排，是 UI/API 与领域层之间的应用层。

建议服务：

- `ChatAppService`
- `TaskAppService`
- `ApprovalAppService`
- `SessionAppService`
- `ProjectionAppService`
- `BackgroundJobAppService`
- `ConfigAppService`

应用层负责：

- 接收命令
- 装配领域对象
- 调用底座能力
- 写入事件与投影
- 触发后续任务推进

## 6. 二进制拆分

## 6.1 `zen-agent-service`

职责：唯一运行时真相源。

负责：

- 持有任务、会话、事件、审批状态
- 执行 Agent 主流程
- 管理工具调用和后台任务
- 提供 gRPC API
- 推送事件订阅流

不负责：

- 渲染终端界面
- 直接处理 TUI 输入细节

## 6.2 `zen-agent-tui`

职责：独立终端客户端。

技术栈建议：

- `ratatui`
- `crossterm`
- `tokio`
- `tonic`

负责：

- 显示 transcript、tool activity、approval prompts、queue、status
- 将用户输入转换为 gRPC 命令
- 订阅 service 事件流并渲染投影

不负责：

- 不内嵌 Python runtime
- 不直接操作数据库
- 不直接执行工具

这将替代当前 `ui-tui + tui_gateway` 双进程耦合模式。

## 6.3 `zen-agent-cli`

职责：非交互命令入口。

建议覆盖：

- `chat`
- `resume`
- `sessions`
- `logs`
- `config`
- `doctor`
- `service start/stop/status`

CLI 与 TUI 都通过 gRPC 访问 Service，避免再复制运行时逻辑。

## 7. 任务/事件驱动模型

## 7.1 为什么必须事件驱动

当前 `hermes-agent` 的核心逻辑更像“同步对话回合执行器”，这对单次问答有效，但对以下能力支持不够自然：

- 后台长任务
- 运行中审批
- 断线恢复
- 事件订阅
- 并发工具活动可视化
- 任务回放与审计

因此 `zen-agent` 应将所有运行时活动显式建模为命令、事件、投影三层。

## 7.2 命令模型

建议命令包括：

- `StartSession`
- `SubmitPrompt`
- `InterruptSession`
- `ResumeSession`
- `ApproveRequest`
- `DenyRequest`
- `RetryTask`
- `CancelTask`
- `RunBackgroundJob`
- `AttachSkill`
- `SwitchProfile`

## 7.3 事件模型

建议事件包括：

- `SessionStarted`
- `PromptSubmitted`
- `TaskCreated`
- `TaskPlanned`
- `LlmCallStarted`
- `LlmCallCompleted`
- `ToolCallRequested`
- `ToolCallStarted`
- `ToolCallCompleted`
- `ApprovalRequired`
- `ApprovalResolved`
- `TaskCompleted`
- `TaskFailed`
- `SessionInterrupted`
- `SessionResumed`
- `MemoryUpdated`
- `ArtifactCreated`

## 7.4 投影模型

建议维护以下读模型：

- `SessionView`
- `ConversationTimelineView`
- `TaskListView`
- `TaskDetailView`
- `ToolActivityView`
- `ApprovalQueueView`
- `BackgroundProcessView`

TUI 不直接拼装原始事件，而是优先消费这些稳定投影。

## 8. gRPC 接口设计

建议 proto 按 control-plane 划分：

### 8.1 SessionControl

- `StartSession`
- `SubmitPrompt`
- `ResumeSession`
- `InterruptSession`
- `GetSession`
- `ListSessions`

### 8.2 TaskControl

- `GetTask`
- `ListTasks`
- `RetryTask`
- `CancelTask`
- `GetTaskTimeline`

### 8.3 ApprovalControl

- `ListPendingApprovals`
- `RespondApproval`

### 8.4 EventStream

- `WatchSessionEvents`
- `WatchTaskEvents`
- `WatchToolActivity`

### 8.5 ConfigControl

- `GetConfig`
- `SetProfile`
- `ListModels`
- `ListTools`
- `ListSkills`

设计原则：

- gRPC 是唯一控制面
- TUI/CLI/Gateway 均复用同一组 API
- 允许 streaming 接口承载实时输出、增量消息和活动流

## 9. 个人版 AgentOS 底座抽象

借鉴 `multi-agent` 中“AgentOS 是 execution substrate，service 是 orchestration/control-plane”的思想，`zen-agent` 需要把原 `hermes-agent` 的核心抽成个人版底座。

推荐把底座定义为以下几个能力面：

### 9.1 Session Substrate

负责：

- 会话上下文装配
- turns 持久化
- 会话压缩与恢复

### 9.2 Task Substrate

负责：

- 任务生成
- 任务推进
- 中断恢复
- 后台任务执行

### 9.3 Tool Substrate

负责：

- 工具注册
- 能力发现
- 工具调用权限校验
- 工具运行与结果采集

### 9.4 Memory Substrate

负责：

- 用户记忆
- 会话记忆
- 工作区记忆
- 压缩前刷写

### 9.5 Prompt Substrate

负责：

- system prompt 组装
- skills/context files 注入
- provider-specific execution guidance

### 9.6 Policy Substrate

负责：

- tool allowlist
- approval policy
- budget policy
- sandbox policy

这里的 policy 是“个人执行策略”，不是企业治理策略。

## 10. 数据存储设计

## 10.1 SQLite 作为主状态库

沿用 `hermes_state.py` 的经验，但升级为显式表设计：

- `sessions`
- `conversation_turns`
- `tasks`
- `task_steps`
- `runtime_events`
- `tool_calls`
- `approval_requests`
- `artifacts`
- `projections`

优势：

- 本地部署简单
- 便于单用户使用
- 适合事件日志 + 投影共存

## 10.2 文件系统继续承担工作区与用户资产

继续使用文件系统承载：

- 用户配置
- skill 文件
- 插件目录
- workspace 文件
- 导出 artifact
- 长文本 memory 文档

## 10.3 Event Log + Projection Store

建议把事件日志与投影存储分开：

- `runtime_events` 作为 append-only event log
- `projections` 或独立 projection tables 作为读优化层

这样可以支持：

- TUI 增量订阅
- 会话回放
- 任务审计
- 故障恢复后的投影重建

## 11. 模型与工具运行时

## 11.1 模型接入

建议第一阶段兼容 `hermes-agent` 的三种核心模式：

- OpenAI-compatible chat completions
- OpenAI Responses / Codex style
- Anthropic Messages

抽象统一内部消息格式，避免 provider 逻辑渗透到业务层。

## 11.2 工具系统

Rust 重构后不建议一开始就重写所有工具本体。推荐两阶段：

### 第一阶段

- 先重构控制面与运行时骨架
- 允许通过 compatibility adapter 调用既有 Python 工具或外部命令

### 第二阶段

- 逐步将高频核心工具原生 Rust 化：
  - session/search
  - file tools
  - terminal orchestration
  - background process tracking
  - config/runtime inspection

这样可以显著降低一次性重写 40+ 工具的风险。

## 12. 技术栈建议

推荐技术栈：

- async runtime：`tokio`
- gRPC：`tonic` + `prost`
- serialization：`serde` + `serde_json` + `serde_yaml`
- database：`sqlx` + `sqlite`
- errors：`thiserror` / `anyhow`
- observability：`tracing` + `tracing-subscriber`
- TUI：`ratatui` + `crossterm`
- config：`config` 或 `figment`
- ids：`uuid`

技术栈选择原则：

- 优先采用 `multi-agent` 已验证的 Rust 生态组合
- 保证单用户本地部署复杂度可控
- 避免过早引入 Kafka、Temporal、Postgres 等企业级基础设施

## 13. 与原 Hermes 能力的映射关系

### 13.1 首批必须保留的能力

- 会话恢复
- prompt assembly
- 工具调用循环
- memory flush / context compression
- approval flow
- background task visibility
- profile-aware config path
- skills/context file injection

### 13.2 第一阶段可以降级或暂缓的能力

- 多平台 gateway 全量迁移
- ACP adapter 全量迁移
- 复杂插件生态兼容
- RL / Atropos 训练路径
- 部分低频工具

### 13.3 不应直接照搬的能力

- 企业 role governance
- multi-namespace orchestration
- execution team projection
- operator cockpit 的组织控制语义

## 14. 迁移路线

项目正式开发按五个阶段推进；在这五个阶段之前，存在一个已经完成的前置阶段 `Phase 0`，用于架构冻结。

### Phase 0: 架构冻结（前置阶段，已完成）

输出并冻结：

- workspace 结构
- proto 边界
- domain objects
- 事件模型
- 首批端口定义

本阶段不再作为后续执行路线的一部分重复编号，而是作为 `Phase 1` 到 `Phase 5` 的前置输入存在。

### Phase 1: 搭建 Rust 骨架

实现：

- Cargo workspace
- `zen-agent-service`
- `zen-agent-tui`
- `zen-agent-proto`
- 基础配置与日志

此阶段目标是把 service/tui 二进制和 gRPC 通道打通。

### Phase 2: 最小可用聊天链路

实现：

- `StartSession`
- `SubmitPrompt`
- LLM adapter
- 基础 turn persistence
- event stream
- TUI transcript

此阶段目标是替代最小单轮聊天能力。

### Phase 3: 任务/事件运行时与后台多任务能力

实现：

- 显式 task lifecycle
- tool registry
- tool execution events
- approval interrupt flow
- background task / scheduler 最小语义
- 多任务观察与控制面

此阶段目标是替代 `run_agent.py + model_tools.py` 的核心主路径。

### Phase 4: 记忆、工具迁移与运行时加固

实现：

- memory substrate
- compression policy
- session resume
- projection rebuild
- compatibility adapter
- 高频核心工具路径
- policy / budget / sandbox contract

此阶段目标是补齐个人助手长期使用体验。

### Phase 5: 产品化、生态接口与发布姿态

实现：

- gateway / plugins / skills 接入路径
- CLI 管理命令
- profile/config migration
- 高频技能与上下文文件
- 兼容层收口
- Python 旧路径下线计划
- observability / diagnostics 产品面
- packaging / deployment / release contract
- 性能与稳定性优化
- 文档与运维工具完善

原先单列的 `Phase 6: 兼容与清理` 已并入 `Phase 5`。原因是兼容收口、旧路径退休、发布稳定性和运维契约本质上共同构成 v0.1 产品化出口，不再单独拆成一个执行阶段。

## 15. 风险与对策

### 15.1 风险：一次性重写过大

对策：

- 先重构控制面和运行时骨架
- 通过 compatibility adapter 暂时复用旧工具能力

### 15.2 风险：事件驱动引入过度复杂度

对策：

- 第一阶段只做单进程 service + SQLite event log
- 不引入外部消息中间件

### 15.3 风险：TUI 重写影响体验

对策：

- 优先保证 transcript、approval、tool activity、resume 四个主交互面
- 其余体验细节分阶段追平

### 15.4 风险：个人版与企业版边界失焦

对策：

- 明确禁止把 `multi-agent` 的企业治理对象直接带入 `zen-agent` 领域模型
- 所有新增抽象都要回答“个人助手是否真的需要它”

## 16. 面向长期后台多任务运行的能力矩阵

本节专门从“后端长期运行多个不同任务，前端仅作为控制台或观察端”的目标出发，对当前 `hermes-agent` 与目标架构 `zen-agent` 做更具体比较。

### 16.1 场景定义

这里讨论的不是单次对话式 Agent，而是如下运行模式：

- 后端常驻运行
- 可同时处理多个不同任务
- 前端可以断开或切换去做别的事情
- 任务仍可继续推进
- 用户可以稍后回来查看状态、日志、审批和产出
- 系统具备较强可观测性、恢复性和可维护性

### 16.2 能力矩阵

| 维度 | 当前 `hermes-agent` | 目标 `zen-agent` | 判断 |
|------|----------------------|------------------|------|
| 后端独立运行 | 可部分实现，已有 `gateway`、`cron`、background process 等能力，但核心仍围绕同步会话 loop 展开 | 原生支持，`zen-agent-service` 作为独立常驻运行时真相源 | `zen-agent` 更优 |
| 多任务并行处理 | 可以做，但任务不是一等运行时对象，更偏“多轮会话 + 若干后台动作” | 任务是一等对象，可显式管理 `Queued/Running/WaitingApproval/Completed` | `zen-agent` 明显更优 |
| 长时间稳定运行 | 具备一定能力，但随着任务种类和并发上升，维护复杂度会明显增加 | 以长期运行作为核心目标设计，service 生命周期与前端解耦 | `zen-agent` 更优 |
| 前端断开后继续执行 | 部分可行，但不同路径实现并不完全统一，前端与运行时仍有较深耦合 | 原生支持，前端只是 gRPC 客户端，断开不影响 service 持续执行 | `zen-agent` 更优 |
| 可观测性 | 有日志、session、工具输出，但缺少统一的任务时间线和事件投影 | 事件流、任务视图、审批队列、活动流都可作为标准投影暴露 | `zen-agent` 明显更优 |
| 中断与恢复 | 有一定基础，但恢复逻辑更多是会话导向，不是任务运行时导向 | 通过事件日志和状态机恢复任务、审批、工具活动、会话进度 | `zen-agent` 更优 |
| 审批与等待态 | 已有审批机制，但更像嵌入在单轮执行链路中的特殊分支 | 审批是显式任务状态与事件类型，可长期挂起并恢复 | `zen-agent` 更优 |
| 后台任务编排 | 可以依赖 cron、gateway、后台进程支持，但统一性较弱 | 后台任务作为标准命令/任务类型统一进入运行时 | `zen-agent` 更优 |
| 多入口复用同一运行时 | CLI、TUI、Gateway 都能接入，但共享的是 Python 大单体能力，不是统一 control-plane | TUI、CLI、未来桌面端/Gateway 都复用同一 gRPC control-plane | `zen-agent` 明显更优 |
| 新增任务类型的扩展成本 | 早期较低，但后期容易继续堆进 `run_agent.py` 等大模块 | 早期稍高，但长期可通过 domain/app/adapters 分层扩展 | 短期 `hermes-agent` 更快，长期 `zen-agent` 更优 |
| 调试复杂度 | 单机同步链路更直观，但大型问题常落到超大文件和隐式耦合上 | 分层更清晰，但会引入事件、投影、gRPC 的系统级调试复杂度 | 短期 `hermes-agent` 更简单 |
| 功能成熟度 | 已有大量现成功能与边角能力 | 初期需要逐步追平 | 当前 `hermes-agent` 更优 |
| 演进上限 | 继续可用，但越往后越容易受单体结构制约 | 更适合作为未来 2-3 年的个人 Agent 运行时平台 | `zen-agent` 更优 |

### 16.3 结论性判断

如果目标只是：

- 交互式使用为主
- 少量后台任务辅助
- 快速继续叠加功能

那么当前 `hermes-agent` 仍然更有现实优势，因为：

- 功能已经成熟
- 工程路径已存在
- 不需要承担 Rust 重构与能力追平成本

但如果目标明确是：

- 后端长期常驻运行
- 同时完成多个不同任务
- 前端可以独立做别的事情，甚至断开
- 用户回来后可以查看完整状态、事件、审批与产出
- 把系统逐步做成“个人 Agent 运行时平台”

那么 `zen-agent` 的目标架构更合适，而且是结构性更合适。

原因不在于它“更现代”，而在于它把下面这些能力做成了一等公民：

- 独立 service
- 任务状态机
- 事件日志
- 投影视图
- 前后端解耦
- 持久化恢复

而当前 `hermes-agent` 更擅长的是“强交互式 Agent”，不是“长期多任务后端运行时平台”。

### 16.4 推荐决策

从“长期后台多任务运行”这个单独维度看，建议结论如下：

- 当前 `hermes-agent`：能做，但会越来越别扭，越往后越依赖补丁式扩展
- 目标 `zen-agent`：更适合作为长期方案，但必须接受阶段性功能不追平和较高重构成本

因此，本重构立项的核心价值应当明确表述为：

> `zen-agent` 的主要目标，不是立即替代 `hermes-agent` 的全部现有能力，而是构建一个更适合长期后台多任务运行、前后端解耦、可观测、可恢复的个人 Agent 后端平台。

## 17. 最终建议

`zen-agent` 的正确重构方向是：

- 采用 Rust workspace 重建工程骨架
- 将 `service` 与 `tui` 拆为独立二进制，并通过 gRPC 通信
- 借鉴 `multi-agent` 的 `ports/adapters + control-plane + substrate` 思想
- 将 `hermes-agent` 核心封装成个人版 AgentOS 底座
- 以任务/事件驱动模型替换当前大单体同步循环
- 始终保持产品定位为个人 Agent 助手，而不是企业级组织编排平台

这条路线既能吸收 `multi-agent` 的工程优势，也能避免定位漂移，是对 `hermes-agent` 最稳妥、可持续的 Rust 重构方案。

