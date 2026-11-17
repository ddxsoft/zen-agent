# `zen-agent` 整体框架设计与功能模块架构审评报告

**审评及修订日期**：2026-11-17

**代码基线**：`f8e51cc4`，源码行号均相对于该基线；后续代码调整可能使行号变化。

**审评范围**：全工作区20个 Cargo 成员包（13个 `crates/*`、7个 `bins/*`）。

**审评重点**：分层与装配成本、功能接线、跨模块重复、兼容与安全边界，以及可验证的收敛顺序。

**方法与限制**：静态阅读源码、追踪生产调用及对照部署/发布契约；本次未运行构建、测试、性能基准或真实 Docker 场景。下文区分已核实事实、待运行验证的风险和候选重构方案，不把代码规模直接等同于过度设计。

---

## 执行摘要

**核心结论：项目存在可确认的多层透传、装配重复、源码布局测试耦合，以及部分功能未接通或能力不足；但现有证据不足以把所有多轨机制、安全设施和兼容代码统一判为过度设计。** 优先解决用户可感知的正确性问题，再逐项收敛没有独立职责的抽象。

运行形态同时覆盖个人本地服务与10–20人团队的单机节点。团队部署采用 **SQLite WAL + Loopback + Nginx HTTPS反代**，见 `packaging/team/README.md:3,15`；单进程、环回监听不意味着只有一个用户，也不能据此否定RBAC、配额及审计的需求。

源码目录约35.8万非空行，其中包含注释和内嵌测试，不能直接称为纯生产逻辑。服务端与CLI确实设置了16MiB线程栈，但服务端注释仅明确Windows debug下的 `serve` future超出默认主栈；CLI还存在独立的Clap解析线程。拍平app能否降低栈需求、减少多少编译时间，均需分别测量，不能预先承诺。

`runtime_architecture_smoke.rs` 对源码字符串、文件归属和固定依赖数量的断言，确实增加了重构成本。但当前快照无法证明作者动机或整个历史演进的唯一根因。对仍服务于文档交付的 `filesystem_broker`、承担安装/升级/授权退役的 `approval_migration`，以及不同故障域的保护状态，应保留其职责，不能按文件大小或旧版本命名整块删除。

---

## 一、整体框架画像与审评口径

### 1.1 工作区规模分布

采用统一的目录统计口径：通过 `rg --files --hidden --no-ignore crates bins -g '*.rs' -g '*.proto'` 枚举文件；包根目录下 `src/`、`proto/` 归为源码，`tests/` 归为外部测试。行数统计非空行，包含注释。`src/` 中的 `#[cfg(test)]`、测试子模块仍计入源码；包根的 `build.rs` 不在本表内。文件数和行数反映维护规模，不是业务复杂度、测试覆盖率或运行时开销的直接指标。

| 包名 | 源码文件 | 源码非空行 | 外部测试文件 | 外部测试非空行 | 主要观察 |
|---|---:|---:|---:|---:|---|
| `crates/zen-agent-app` | 377 | 141,811 | 243 | 111,424 | 业务与装配集中，多处透传和大型服务值得审计 |
| `crates/zen-agent-adapters` | 217 | 80,791 | 162 | 64,006 | SQLite、文件系统、容器等适配集中 |
| `crates/zen-agent-domain` | 83 | 36,445 | 73 | 20,864 | 模型较多，需区分领域差异与真正重复 |
| `bins/zen-agent-service` | 40 | 22,126 | 62 | 33,003 | 服务装配、鉴权和协议映射集中 |
| `bins/zen-agent-cli` | 107 | 17,697 | 60 | 14,034 | 命令表面较大，存在占位文件 |
| `crates/zen-agent-client` | 36 | 16,946 | 18 | 4,733 | SDK映射较多，并存在后端依赖链 |
| `crates/zen-agent-tui-app` | 59 | 13,980 | 52 | 16,530 | 终端状态与渲染实现 |
| `crates/zen-agent-ports` | 86 | 7,427 | 50 | 10,500 | 接口多，主要成本需结合消费者与装配分析 |
| `bins/zen-agent-acp` | 22 | 5,422 | 48 | 10,307 | Agent Client Protocol适配进程 |
| `crates/zen-agent-proto` | 2 | 4,493 | 1 | 3,977 | 控制面协议包含209个RPC、612个顶层Message |
| `crates/zen-agent-presentation` | 14 | 3,601 | 7 | 1,740 | 终端视图投影与格式化 |
| `crates/zen-agent-core` | 7 | 1,681 | 10 | 1,401 | 主要承载配置，与名称表达的职责有偏差 |
| `crates/zen-agent-llm-bridge` | 9 | 1,411 | 20 | 2,658 | 模型适配桥接 |
| `bins/zen-agent-channeld` | 9 | 1,027 | 7 | 1,051 | serve入口未接通监听/轮询 |
| `crates/zen-agent-http` | 11 | 1,010 | 13 | 2,457 | Mobile HTTP，与Team模式存在互斥表面 |
| `bins/zen-agent-sandbox-init` | 2 | 894 | 1 | 774 | 容器初始化及共享库代码 |
| `crates/zen-agent-sandbox-protocol` | 1 | 720 | 1 | 255 | 容器帧协议 |
| `bins/zen-agent-document-worker` | 5 | 584 | 3 | 232 | 文档渲染与产物校验进程 |
| `crates/zen-agent-channel-composition` | 2 | 188 | 1 | 213 | 小型装配边界，是否合并需看依赖方向 |
| `bins/zen-agent-tui` | 4 | 46 | 4 | 227 | 小型转发库，`autobins = false` |
| **合计** | **1,093** | **358,300** | **836** | **300,386** | 两类合计658,686非空行，不等于纯生产/纯测试逻辑量 |

可在仓库根目录使用以下PowerShell片段复算表内数量；Markdown数量另以 `rg --files --hidden --no-ignore docs -g '*.md'` 为准：

```powershell
$files = @(rg --files --hidden --no-ignore crates bins -g '*.rs' -g '*.proto')
function Count-Nonblank($paths) {
    $count = 0
    foreach ($p in $paths) {
        foreach ($line in [IO.File]::ReadAllLines((Join-Path (Get-Location) $p))) {
            if ($line.Trim().Length -gt 0) { $count++ }
        }
    }
    $count
}
$files | Group-Object { ($_ -split '[\\/]')[0..1] -join '/' } | ForEach-Object {
    $source = @($_.Group | Where-Object { ($_ -split '[\\/]')[2] -in @('src', 'proto') })
    $tests = @($_.Group | Where-Object { ($_ -split '[\\/]')[2] -eq 'tests' })
    [pscustomobject]@{
        Package = $_.Name; SourceFiles = $source.Count; SourceNonblank = (Count-Nonblank $source)
        TestFiles = $tests.Count; TestNonblank = (Count-Nonblank $tests)
    }
}
```

### 1.2 文档规模

按上述Markdown枚举口径，当前 `docs/` 共 **1,548** 份Markdown：`plans/` 714份、`operations/` 382份、`architecture/` 324份、`superpowers/` 123份、其他5份。统计包含被忽略的文件，不递归跟随目录符号链接；本地新增、删除会改变结果。

历史证据文档多并不直接增加运行时复杂度。治理重点应是明确当前生效的设计、运维入口和归档索引，避免旧计划被误当成当前契约。

### 1.3 五维定性评价

本次没有统一量化评分尺度，也没有运行性能和覆盖率测量，因此采用定性评价，撤下原有精确到小数的分数。

| 维度 | 已核实的观察 | 尚需验证 |
|---|---|---|
| 架构设计 | 层间透传与Builder装配重复；部分大型服务跨越多个能力 | 每层的独立职责、公共API兼容要求、变更耦合程度 |
| 性能 | 存在FTS双写、计数、分页向量扫描及重复校验路径 | 实际SQL次数、数据规模、延迟分位数、CPU/内存和栈使用 |
| 可观测性 | 事件、快照和诊断投影丰富，映射维护成本较高 | 运维使用情况、事件体积、序列化开销；文件字节数不等于每次响应大小 |
| 可测试性 | 大量行为测试，也有绑定源码布局和固定数量的断言 | 关键场景覆盖、脆弱断言占比及移除后的行为保护 |
| 代码质量 | 可见占位文件、重复装配和部分未接通入口 | 真正不可达代码范围；安全、兼容和隔离职责不能按重复外观删除 |

---

## 二、已核实的结构与实现问题

### 2.1 存储接口与运行时装配复杂

`crates/zen-agent-ports/src/` 有134处以 `pub trait` 开头的声明，可用 `rg -n '^pub trait ' crates/zen-agent-ports/src` 复核。接口涉及会话技能、记忆、上下文、MCP、通道等多个领域，数量本身不能决定是否应合并。

`SqliteRuntimeStateStore` 是大量接口的共同实现，持有同一 `SqlitePool`。`app/runtime_builder.rs:1581-1794,1853-2030` 展示了同一store反复作为参数传递、构造独立 `Arc<dyn ...>` 句柄的装配方式；泛型参数与函数参数较多，维护成本明确。克隆池句柄不等于创建同等数量的数据库连接池，动态分发和分配是否构成瓶颈需测量。

**不能据此认定所有接口只有一个生产实现。** `memory/semantic/index.rs:251` 的 `SemanticMemoryIndex` 同样实现 `MemoryVectorIndexPort`；`bins/zen-agent-service/src/memory_retrieval.rs:102` 构造它，`app/runtime_builder.rs:1972-1976` 优先注入该索引。

建议先减少重复装配，再按消费者所需能力、事务边界与替换需求评估接口聚合。保留向量索引等可独立替换能力，不预设“全部合并成8–10个Repository”的数量目标。

### 2.2 app内存在多层透传，但不能按目录整删

主要结构包括公开领域门面、`app/boundaries/`、`app/composition/`固有委托、`RuntimeCoordinator`、内部契约和领域Service。这些结构不是每次调用都会完整经过的六层运行时链，内部契约也不天然对应一次额外调用。

以StartSession为例，确实存在以下访问/调用路径：

```mermaid
flowchart TD
    A["ControlPlaneGrpc::start_session"] --> B["ZenAgentApp::session"]
    B --> C["SessionAppService::start_session_with_input"]
    C --> D["SessionAppRuntimeBoundary实现"]
    D --> E["RuntimeArchitecture固有方法"]
    E --> F["RuntimeCoordinator"]
    F --> G["SessionService::start_session_with_input"]
    G --> H["SessionStorePort::create_session"]
```

对应路径为 `bins/zen-agent-service/src/grpc/session_skill_control.rs:775`、`app/runtime.rs:66`、`session/service.rs:205`、`app/boundaries/session.rs:29`、`app/composition/accessors_and_sessions.rs:254`、`app/coordinator.rs:40`、`app/services/session.rs:131`。多处转发没有明显业务逻辑，是可收敛候选。

应逐条区分纯透传、公共门面、隔离依赖和跨服务契约，保留后几类仍有作用的边界。编译器是否内联、async future大小和线程栈压力，不能由箭头数量直接推断。

### 2.3 架构测试与实现布局耦合，依赖数量统计已失真

`crates/zen-agent-app/tests/runtime_architecture_smoke.rs` 有10,421物理行，包含读取源码并对文件归属、方法签名、具体字符串做断言的测试。例如 `:427-456` 固定门面与boundary实现的组织方式，`:5842-5864` 固定各Service的依赖数量。

`app/services/session.rs:43-54` 的依赖结构有10个字段；`:112-124` 列举8个字段却返回常量7，测试又要求结果为7。可确认的是指标无法反映当前依赖，不能从快照推断作者“故意凑数”。`PromptExecutionEngine` 的零持有依赖也不等于没有运行依赖，其executor通过方法参数传入。

建议先建立等价行为保护，再替换脆弱的布局断言和失真的数量指标；保留或改进禁止越层依赖等有效约束。不要先删除整份测试，也不要批量删除 `*_for_test` 导出而未迁移其调用者。

### 2.4 功能接线、能力缺口与占位实现

1. **channeld运行入口未接通。** `bins/zen-agent-channeld/src/lib.rs:23-59` 只校验配置、设置状态并等待传入的shutdown；`:61-67` 的包装入口以 `ctrl_c()` 作为shutdown。没有启动webhook监听、邮件轮询或服务端连接。`email_poll.rs:134-179` 名称虽含loop，实际只调用一次poll；`feishu_webhook.rs:150` 还使用固定时间戳。应以实际接收、转发、重试和退出场景验收，而非仅验证状态快照。
2. **按需记忆召回缺少受控正文读取能力。** `memory/workflow/on_demand_recall.rs:123-126` 清空citation标题，返回metadata和统计摘要；本次未找到配套 `memory.read` 工具。这使模型无法按新查询取得本轮未自动注入的记忆正文。但metadata-only是明确的旧发布契约，见 `docs/operations/2026-06-21-zen-agent-v0.8.3-m3-operatorized-recall-and-deposition-surfaces-notes.md:13-16,44`；自动注入仍通过 `session/workflow/prompt_sections.rs:335-336` 渲染正文。应设计受权限与预算约束的模型读取能力，保留operator诊断投影的无正文边界，不能只删除 `title.clear()` 就宣称修复。
3. **Hook与依赖准备存在延期能力。** `domain/src/hook.rs:111-113` 只允许 `AuditOnly`；`adapters/src/managed_runtime.rs:24` 使用 `test-platform`；`app/services/extensions.rs:2870` 明确返回依赖准备功能禁用。应说明支持范围并审计是否值得继续维护，不把失败关闭或明确延期本身写成假实现。
4. **两个本地可执行工具实现重复且拒绝执行。** `adapters/src/tools/local_skill_executable_tool_executor.rs:210` 与 `local_plugin_executable_tool_executor.rs:210` 返回 `sandbox.backend_unavailable`。应核对生产注册和实际执行通道，保留拒绝宿主机非沙箱执行的边界，再评估公共代码提取。
5. **测试fixture与占位文件增加维护噪声。** `ConstrainedProcessDescriptor` 在生产准入与分发中有分支；应评估迁入显式测试适配器，并保留相关验收覆盖。CLI中31个含 `$d` 注释的占位文件和app中若干 `workflow will move here` 文件可在核对模块声明与调用后清理；清理这些文件不代表修复了对应业务功能。

### 2.5 客户端依赖与小型Crate边界

`zen-agent-client` 通过 `protected-secrets` 依赖adapters以使用keyring后端，这条耦合值得拆解；但还有 **client → core → domain**：`crates/zen-agent-client/Cargo.toml:14`、`crates/zen-agent-core/Cargo.toml:12`，且client确实使用core配置接口。因此抽出keyring并不能使client彻底脱离domain。

core主要承载配置解析，宜先区分客户端配置与服务端配置的使用边界，再决定命名、归属与拆分。直接把core并入domain可能把客户端领域依赖变为直接依赖。

`tui`与 `channel-composition` 的小型包装可作为合并候选，但包大小、测试中的名称断言都不能证明其唯一存在原因。需核对公共调用、发布与依赖方向。仅合并三个包会使20变为17；若另抽新包，数量还会增加，不能承诺精简到14包或编译提速50%。

---

## 三、八个相关能力域的重叠与保留边界

### 相关域1：上下文规划、Reduction与Frontier

| 机制 | 关系与职责 | 收敛时应保留的内容 |
|---|---|---|
| Legacy启发式截断、Prompt Section裁剪 | 旧路径与Prompt组装阶段，存在版本演进重叠 | 当前生效配置与兼容退出条件 |
| Global Context Planner | Legacy / Shadow / Planned互斥模式 | Shadow不改变实际请求的语义 |
| 四阶段Reduction | Planned且pipeline启用时进入的处理阶段 | 各阶段预算、触发条件与回退 |
| Bounded Frontier | 历史投影、折叠及持久提交 | 保护后缀、来源范围、CAS与故障回退 |
| Semantic Fold | 确定性Frontier候选的可选语义增强 | 禁用/失败回退和Provider隔离 |

关系见 `session/context_planning/preparation.rs:310-361` 与 `app/frontier_rollout.rs:249-283`；不能将其描述为六条始终同时执行的独立流水线。

**需优先运行验证的正确性风险：默认Bounded折叠可能损失历史正文语义。** 默认模式见 `domain/src/context_frontier_runtime.rs:8-13`；Semantic Fold配置默认关闭，关闭时回退确定性draft，见 `domain/src/semantic_fold.rs:362-367`、`session/workflow/semantic_fold/coordinator.rs:94-109`。`app/frontier_rollout.rs:193-219` 把system消息和保护后缀之间的历史合成Foldable帧，facts主要为事件状态等元数据，缺少完整对话正文语义。

该风险有触发条件：`session/workflow/frontier/selection.rs:68-83` 在未达阈值或replay已足够小时跳过；只有产生Candidate并被选中才替换Prompt消息；Shadow不应用替换。这里没有删除数据库中的原始事件。应通过长对话中的早期约束、用户决定和工具结果保留场景验证，不能写成无条件清空所有历史。

保护状态也应分开分析：

| 状态 | 故障范围 | 证据 |
|---|---|---|
| `ContextGuardState` | 会话上下文压缩/容量保护 | `domain/src/context.rs:1441-1504` |
| `LlmCompactionBreakerRecord` | 会话LLM压缩失败 | `domain/src/context_projection.rs:275-299` |
| `FrontierStoreBreakerRecord` | 投影读取、存储事务与提交 | `domain/src/context_frontier_store.rs:130-149` |
| `SemanticFoldBreakerRecord` | workspace / route / provider / model /处理策略 | `domain/src/semantic_fold.rs:207-219` |

可以统一编排入口、指标和可复用保护算法，但应保留各自隔离键、状态与回退，不能简单合成一个共享熔断状态。

### 相关域2：记忆、证据、检索与引用缓存

1. **多种记忆表示并非每轮六路同时注入。** `app/services/prompt_context.rs:755-942` 涉及普通记忆、working memory、tool rule、evidence与profile等。working memory受策略开关控制；deposition/importance参与筛选排序，不是独立正文源；`:853-856` 还去除tool rule与普通记忆的重复。evidence按active goal及剩余额度执行1–3次查询，见 `:1438-1495`。仍应优化 `tool_rule_memories` 逐条 `get_memory` 的N+1读取及可批处理查询。
2. **两种向量接口实现需明确适用范围。** `sqlite/memory_store.rs:742-942` 的旧实现以词项重合打分，不是真正embedding相似度；`memory/semantic/index.rs:251-376` 使用语义向量。生产可选择后者，不能称为两个索引必定同时执行。移除旧实现前应核对无embedding环境、降级、索引重建和迁移策略。
3. **FTS兼容成本有明确线索，性能影响待测。** `sqlite/memory_store.rs:991-1026` 双写 `memory_fts` 与 `memory_fts_v2` 并计数；`memory_fts_v2.rs:58-83` 校验词法revision。应在明确升级/回滚窗口后评估退役旧索引，而非跳过兼容期直接删除。
4. **vector_gate门槛与事件扫描成本需评估，尚不能称为自锁。** 门禁要求记忆数量、调用样本和词法降级率等条件，见 `domain/src/memory.rs:634-657`。`sqlite/memory_store.rs:543-615` 先筛选最多10,000条ToolCallCompleted事件，再筛recall工具。词法召回事件也可满足调用样本，不存在已证明的“必须先向量成功才能启用向量”循环。应按召回质量、成本和用户规模校准阈值，不能把放宽门禁直接列为正确性修复。
5. **历史证据的重复校验有成本，也有权限职责。** `sqlite/history_search.rs`、`history_read.rs` 和 `history/service.rs` 存在权限范围解析、事件回查、哈希与锚点校验，长消息还有反复序列化的预算探测。应测量并批量化可复用读取，同时保留投影完整性、读取时权限和响应预算校验，不能仅以“重复”删除。
6. **五类内存状态存在公共机制，生命周期不完全相同。** `HistoryReferenceStore`、`KnowledgeReferenceStore`、`WebSnapshotStore` 具有作用域、配额与提交可见性；`ZenKbBindingStore` 使用LRU及批次发布；`KnowledgeUseTracker` 还维护fetched/deliveries/consumed与持久审计。见 `history/references.rs`、`retrieval/knowledge_references.rs`、`retrieval/snapshots.rs`、`adapters/src/knowledge/zenkb/bindings.rs:160-183`、`knowledge/feedback/tracking.rs:289-328`。可提取TTL、配额等共同算法，不能把五者当成完全相同的prepare/commit缓存整体替换。

### 相关域3：审批、安全决策与数据库迁移

审批实现分散在 `scoped_approval_handoff.rs`、`policy_tool_approval_handoff.rs`、`services/tool/admission_gate.rs`、`services/task.rs` 与多个SQLite store。跨流程的绑定、过期、恢复和重放校验值得梳理，但类型应按语义而非版本分类：

| 类型 | 语义 |
|---|---|
| `PolicyDecisionOutcome` | Allow / RequireApproval / Deny，策略决策结果 |
| `RiskClass` | 网络、安装、凭据访问、宿主提权等能力风险标签 |
| `McpToolRiskClass` | MCP工具侧风险类别，含Unknown等适配语义 |
| `ToolRiskClass` | 团队工具R0–R4策略等级，明确区别于沙箱风险标签 |
| `ApprovalMode` / `ToolApprovalMode` / `ApprovalScope` | 审批方式与授权范围，仍需逐项核对映射关系 |

证据为 `domain/src/policy.rs:8-30`、`security.rs:31-53`、`tool_registry.rs:511-519`。它们不是四代可直接替换的同一种枚举；例如 `ToolApprovalMode` 不含Deny，不能取代决策结果。

Legacy审批禁写、`brokered.output.apply` 入口退役属实；`ScopedApprovalHandoff` 内存pending及策略工具附加绑定也带来复杂度。但 `approval_migration` **仍属于生产安装/升级路径**：`adapters/src/sqlite/mod.rs:116` 主动调用；`sqlite/approval_migration.rs:151-189` 处理恢复、已升级库校验、新安装和旧库备份；`:316-330` 处理历史授权退役与epoch初始化。不能从“旧表禁写”推出“迁移器可删除”。

候选方案是统一公共审批标识与显式绑定接口，保留决策、风险、作用域、批准后重校验及未知结果恢复语义。迁移器的退役必须先明确最低可升级版本，保留新库初始化、升级后的验证及必要的离线迁移工具，并覆盖中断与回滚边界。

### 相关域4：两种容器生命周期与文件系统能力

一次性快照沙箱 `DockerSandboxRuntime` 与长驻 `DockerSessionContainers` 确实并存，但并非完全割裂。后者在 `adapters/src/sandbox/session_container.rs:2-5,36-43` 复用docker控制组件及CLI、endpoint、镜像、service root校验；`:78-87` 复用镜像身份解析，`:121-155` 仍校验容器标签、UID、禁网、只读根和资源上限。

收敛前应比较快照隔离、bind mount、会话状态、产物取出与崩溃恢复的能力差异，再提取公共控制面，不能用两个入口文件的大小证明全部复杂度可被绕过。

文件系统方面，`filesystem_access/` 用于受限文件访问，`filesystem_broker/` 还承担原子写回和密封产物读取。**broker仍被生产文档交付使用**：`app/src/document_delivery/backend.rs:143-152` 构建并注入；`adapters/src/document_delivery/bundle.rs:7-28` 实现 `DocumentBundleReadPort`；`app/src/app/runtime_builder.rs:1111-1142` 参与启动恢复装配。退役旧审批入口与删除共享broker是两件事，只能清理经证明不可达且没有其他消费者的分支。

### 相关域5：Skills、扩展、MCP与学习

`ExtensionService` 横跨技能目录、状态、生命周期、编写、MCP和依赖准备，存在职责集中问题。文件系统技能包、学习候选、会话挂载和效果反馈分别覆盖发现、演进、授权使用和评估，不能仅因最终都会影响Prompt就判为四份相同模型。

多组readiness/reason枚举、MCP配置输入和多种stdio会话实现可审计公共字段与连接生命周期，但应保留校验、公开契约及宿主/沙箱执行差异。

学习能力的覆盖范围偏窄有直接证据：`learning/workflow/profile_projection.rs:14-49`、`skill_candidate.rs:14-140` 和 `memory/workflow/archivist.rs:61-83` 使用少量英文模式；`learning/workflow/experience.rs:142-219` 解析显式学习意图，部分意图在 `app/services/learning.rs:291-299` 延期。应明确标注为启发式/有限支持，并以实际任务评估是否保留、简化或扩展，不把引入LLM后台提炼默认视为更优方案。

### 相关域6：任务、后台作业与调度

后台作业、maintenance与scheduled automation具有相似的due/state/attempt等字段，共享执行机制值得提取；但**单机仍需处理并发worker、进程崩溃、过期claim和重复副作用**，lease/fencing并非分布式部署才需要。

已核实的接线与功能问题：

- `adapters/src/sqlite/mod.rs:129` 安排FTS backfill，但 `run_due_maintenance_jobs_once` 本次仅找到定义与测试调用，未找到生产调用。
- `app/src/task/workflow/background_jobs.rs:40-47` 的 `memory_evidence.rescore` 与 `memory_evidence.summary` 只返回处理标记，没有实际重算和摘要。
- 某些后台任务为满足task外键而建立空 `turn_id` 的记录，应核对这是否符合领域语义，而非只看存储字段合法性。
- `task/graph_service.rs` 存在命名为 `*_for_test` 的写操作及批准后Queued子任务，本次未找到其完整生产执行消费链；但检查/诊断方法本身并非全部转发给测试方法。需区分可用查询表面与尚未接通的执行能力。

任务表合并前应对齐状态机、授权快照和副作用语义。`sqlite/stewardship_store.rs:1240-1293` 区分可重试CLAIMED与执行结果未知的RECOVERY_REQUIRED；公共引擎不得把结果未知的非幂等操作直接自动重试。优先抽取执行状态与恢复算法，再评估是否合表。

### 相关域7：协议映射、SDK与多端交互

领域模型、应用Snapshot、Proto、SDK类型和终端展示构成多种表示，手工映射成本明确。`control_plane.proto` 的209个RPC和612个顶层Message可按 `^\s*rpc ` 与 `^message ` 复算，但数量不等于有同等数量的冗余功能。

映射并非全部逐字段复制：`client/src/mapping.rs:1959-1978` 包含必填ID校验和未知枚举值保留。应区分纯复制、裁剪投影、权限过滤、兼容与用户展示；只对语义一致的部分使用共享DTO或生成转换，保留前后向兼容测试，避免让客户端直接依赖后端领域实现。

CLI REPL与TUI都处理交互状态，可提取真正一致的命令语义；是否合并界面还需看流式输出、终端能力和用户流程，不能从两者都能聊天直接推出合并。

### 相关域8：Mobile与Team HTTP以及部署边界

Mobile使用独立 `SqliteAccessStore` 和OIDC，Team使用主库及飞书/设备登录；两者存在同名但不兼容的HTTP资源。`bins/zen-agent-service/src/mobile.rs:78,125,158` 在Team模式下禁用Mobile入口，因此当前主要问题是模式互斥、接口兼容与产品能力覆盖，不能写成两套路由一定同时注册冲突。

团队部署明确支持10–20人通过HTTPS反代访问loopback节点。`service-owner.lock` 保护运行时单实例所有权，不限制用户数。RBAC、token预算、配额及审计是否投入过多，应对照实际需求和使用情况评估。

`team_auth.rs:379-403` 对未迁移RPC返回 `team.migration_required`，应列为团队模式覆盖限制并制定迁移清单，不能为恢复可调用性直接撤掉鉴权。仓库传输的Linux隔离worker、无网络容器和CONNECT代理也应先明确凭据、网络与宿主保护要求，再评估共享实现和支持平台。

---

## 四、修订后的优化优先级矩阵

P0表示优先核验并处理正确性或已承诺核心能力风险；并非每一项都已通过运行复现。难度为静态评估，发现额外兼容约束后需调整。**不再以预设删行数、包数量或未经测量的提速比例作为验收目标。**

| 优先级 | 工作项 | 前置条件与保留边界 | 验收依据 | 初步难度 |
|---|---|---|---|---|
| P0 | 验证并修复Frontier历史语义保留风险 | 覆盖阈值、默认配置、Semantic关闭/失败、Shadow及保护后缀 | 长对话早期约束、事实和工具结果在折叠后仍可用于回答；原始历史可回读 | 中–高 |
| P0 | 补齐按需记忆正文获取能力 | 明确模型读取权限/预算，保留operator metadata-only契约 | 新查询取得未自动注入的授权记忆正文；越权与超预算被拒绝 | 中 |
| P1；若发布承诺受影响则提升P0 | 补通channeld、maintenance和已声明后台能力 | 明确支持范围、重试、幂等、shutdown；延期能力应如实显示 | 真实入口接收/处理/退出，任务产生可验证结果而非只改变状态 | 中–高 |
| P1 | 替换脆弱架构断言并逐条消除纯透传 | 先补行为保护，保留依赖方向与公共API契约 | 行为不变、越层约束有效；调用链和装配复杂度下降 | 中 |
| P1 | 减少Builder重复并审计Store接口聚合 | 按消费者、事务和替换能力分析；保留语义索引等独立注入 | 装配更清晰，事务/替换行为不变；编译收益单独测量 | 中 |
| P1 | 拆解client依赖链并评估小型Crate合并 | 同时处理keyring和client→core→domain；核对发布边界 | 依赖图达到明确目标，冷/增量构建时间有前后对照 | 中 |
| P1–P2 | 统一上下文编排与审批公共机制 | 保留模式、故障隔离、拒绝决策、授权范围、重校验和恢复 | 故障不扩散、权限不扩大、回退及重启行为正确 | 高 |
| P2 | 优化检索查询、FTS兼容成本与缓存公共算法 | 先测SQL/延迟/规模，保留读取时授权、TTL及提交可见性 | 对照负载下减少开销，召回质量和权限行为不退化 | 中 |
| P2 | 简化纯复制DTO与交互公共语义 | 保留投影、校验、未知值与协议版本兼容 | 旧客户端/新字段/未知枚举及现有交互场景通过 | 中 |
| P2–P3 | 提取作业执行与恢复机制，规划HTTP模式兼容 | 保留fencing、结果未知处理；明确Mobile/Team的支持承诺 | 崩溃/重启/过期claim不造成重复副作用，模式迁移可验收 | 高 |
| P2 | 清理不可达分支、占位文件和测试fixture耦合 | 先确认消费者并迁移验收；不整删broker、迁移器或保护状态 | 引用与注册闭合、行为覆盖不减少，兼容职责有明确去向 | 低–中 |

---

## 五、分阶段收敛路线图与退出条件

原有“1–2周、2–4周、1–2月”缺少容量、基准和兼容性评估，不作为交付承诺。各阶段按退出条件推进，完成首阶段后再估算后续工期。

### 第一阶段：建立基线并处理正确性与接线

1. **固化行为与性能基线。** 记录代码/配置、数据规模与测试环境；覆盖Frontier、按需召回、channeld、后台任务和现有文档交付。性能分别记录Windows/Linux、debug/release、CLI解析与serve启动、冷/增量构建、关键请求SQL次数和延迟分位数；缺少环境的项明确标记未验证。
2. **补充并运行针对性回归。** 优先复现长对话折叠后的信息保留、按需查询取得未注入记忆、真实daemon入口及后台结果。依据复现选择修复或受配置控制的回退，不直接删除整个Frontier或放宽vector_gate。
3. **保留数据与安全边界。** 新正文读取能力与operator诊断分开；功能未完成时暴露明确的支持状态。验证原始历史回读、文档交付和授权拒绝路径。

**退出条件**：上述高优先级风险有运行结果、修复证据或明确受控降级；没有把仅靠状态快照通过的测试当作端到端验收。阻塞项明确保留，不能以本报告的静态结论代替测试。

### 第二阶段：以行为保护支持增量结构收敛

1. 先迁移源码字符串/固定数量断言对应的行为保护，再删除脆弱约束；保留有效的依赖方向检查。
2. 按领域逐条去除无职责转发，迁移调用者后再删除对应方法/文件；不预设整删 `boundaries/`、`composition/`、`contracts.rs` 或coordinator。
3. 减少Builder重复装配，按消费者评估接口组合；处理client的两条依赖链后再决定core、tui和channel-composition的归属。
4. 分别提取上下文编排和审批公共机制，保留独立故障状态、权限判断、授权绑定及重启恢复。

**退出条件**：公开行为和依赖隔离不退化；目标调用链与依赖图有前后对照；栈、编译速度或内存收益只报告实际测量值。每个领域作为可独立审查的变更，不把大范围删除集中到一次提交。

### 第三阶段：在兼容窗口内整合存储与多端表示

1. 明确最低可升级版本、旧索引/旧授权数据的支持窗口和回滚边界，再决定迁移器、旧FTS与旧向量实现的退役方式。保留初始化、升级后验证与必要离线迁移能力。
2. 先共用作业执行/恢复算法，再评估合表。保留授权快照、幂等、lease/fencing及结果未知处理，覆盖崩溃和并发worker场景。
3. 按语义提取缓存配额/TTL公共算法和纯复制DTO转换，保留作用域、提交可见性、审计状态及未知协议值。
4. 明确Mobile/Team共存、互斥或迁移策略，并列出团队RPC覆盖范围；对有限学习规则依据真实使用数据决定保留、简化或扩展。
5. 对退役审批入口、文件系统能力和文档交付做消费者矩阵，只清理经证明不可达的分支。`filesystem_broker` 的文档产物职责没有替代前继续保留。

**退出条件**：新安装、受支持旧版本升级、迁移中断恢复和可支持的回滚路径均有证据；回滚不得恢复已失效授权。旧客户端/未知枚举、文档产物校验与任务结果未知等边界通过验收后，才能移除兼容实现。

---

## 六、执行前审查清单

- [ ] 每项变更都有当前调用者、触发配置和用户场景，而不只是文件大小或类型名称。
- [ ] 已区分结构重复、业务差异、安全校验和迁移兼容职责。
- [ ] 先建立等价行为保护，再移除源码布局断言；有效架构约束继续保留。
- [ ] 删除项已证明不可达，共享broker、数据库初始化和授权退役职责有明确承接。
- [ ] 保留各故障域的隔离与回退，不把Provider失败扩大为整个上下文系统不可用。
- [ ] 涉及审批、任务、存储的改动覆盖越权、重启、并发、迁移中断和结果未知场景。
- [ ] 编译、栈、延迟、内存与代码削减收益均有前后对照；未测量项目明确标记待验证。

本报告是审评与候选收敛路线，未声称上述修复、迁移或基准已经完成。
