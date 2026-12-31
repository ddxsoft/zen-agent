# Zen Agent 上下文注入管理与压缩审评报告

**实施跟踪**　[三阶段路线图与任务索引](2027-01-01-zen-agent-context-roadmap.md) · v0.34.1 正确性与隔离 → v0.35.0 预算与工具快照 → v0.36.0 长任务保真与只读观测。

> **审评后补证**　v0.34.1 T01 在同一 SQLite 数据库上复现了 P1-04。团队用户 A 经普通审批续跑时，本地用户的记忆进入了第二次模型请求。下面保留审评时的证据等级和基线行号，复现与整改进展见[验收记录](../operations/v0.34.1-context-acceptance.md)。

| 项目 | 内容 |
|---|---|
| 审评日期 | 2027-01-01（北京时间） |
| 代码基线 | `9dadc3c8cbcecdf8d2eaf8c3680c5075ca271570` |
| 范围 | 主会话、知识与记忆召回、技能注入、历史回放、工具循环、审批续跑、预算检查、超限重试 |
| 方法 | Rust 调用链审查、已有专项测试、独立函数探针、SQLite 隔离会话与模拟模型对照实验 |
| 边界 | 未调用真实模型，未做跨用户端到端试验或大规模性能基准。本文记录审评时的行为与整改建议，未修改运行时代码。 |

## 一、结论与处理顺序

**优先修复会改变用户约束、会话归属或实际请求内容的问题。** 当前重试流程可能在请求变长后仍报告节省了 40% 的输入。仅查询就绪状态也可能改变下一轮模型可见的历史。对多用户部署，建议先核实并修复普通审批续跑的记忆归属，再开放相关路径。

共列出 **5 项 P1、5 项 P2**。其中 3 项通过应用层对照实验复现，2 项通过函数级探针复现，另外 5 项来自静态分析。P1 表示可能影响会话可用性、用户隔离、必需知识源或超限恢复，P2 表示影响指令完整性、预算精度、执行一致性或性能。优先级是本次审评建议。

| 编号 | 发现 | 证据 | 首要动作 |
|---|---|---|---|
| P1-01 | 超限重试保留原文，却按固定比例报告节省量 | 函数实测 | 重测完整请求，未缩减时停止重试 |
| P1-02 | 普通约束被误判为敏感内容，下一轮失败 | 应用实测 | 延后判定，隔离折叠失败 |
| P1-03 | 查询就绪状态改变后续模型输入 | 应用实测 | 改用只读估算路径 |
| P1-04 | 普通审批续跑丢失所有者和注入策略 | 静态风险 | 统一带身份的准备流程，增加多用户测试 |
| P1-05 | 多行或超长输入可绕过必需知识源的失败处理 | 应用实测 | 独立构造检索查询，统一失败决策 |
| P2-01 | 技能正文可被拆散，附加事件可能失真 | 裁剪实测，事件静态审查 | 按技能 ID 整块选择和记录 |
| P2-02 | 字符估算和输出预留与模型请求可能不匹配 | 静态风险 | 按模型计量，核对输出上限 |
| P2-03 | 工具裁剪后，运行时仍使用规划前的工具集合 | 静态风险 | 从最终请求派生可见工具 |
| P2-04 | 多行裁剪一次性构造全部前缀或后缀 | 复杂度分析 | 按边界查找，只构造最终结果 |
| P2-05 | 最终超限缺少再次缩减机会，失败指标丢失 | 静态分析 | 有界重新规划并保留实际测量值 |

## 二、当前处理链路

主请求先组装各来源，再执行分区裁剪、压缩和全局规划。工具循环、审批和诊断还有各自的入口。下图省略取消处理和模型路由等无关分支。

```mermaid
flowchart TD
    A[用户消息与历史回放] --> D[组装提示段]
    B[记忆、知识与用户资料] --> D
    C[工具规则、技能与索引] --> D
    D --> E[分区预算与压力裁剪]
    E --> F[分阶段压缩]
    F --> G[Frontier 历史折叠]
    G --> H[工具名映射与全局规划]
    H --> I[完整请求计量与最终检查]
    I -->|通过| J[模型调用]
    I -->|超限| K[本地准备失败]
    J -->|服务商报告上下文过长| L[生成重试消息]
    L --> H
    J -->|工具结果| M[工具循环重新检查]
    M --> F
```

建议保留现有的候选项模型、原始事件与投影分离、活跃工具链保护、最终预算检查和影子模式。改进重点是让每个入口都遵守同一组约束，尤其是**谁的记忆可以进入请求、哪些指令必须保留、模型最终看到了什么、压缩到底节省了多少**。

主路径可从[请求组装与压缩](../../crates/zen-agent-app/src/app/composition/prompt_execution_helpers.rs#L343)、[候选项来源及保护策略](../../crates/zen-agent-context/src/context_planning/candidate.rs#L437)、[模型请求准备](../../crates/zen-agent-app/src/session/context_planning/preparation.rs#L272)和[最终检查](../../crates/zen-agent-context/src/final_guard.rs#L23)进入。

## 三、高优先级发现

### P1-01　超限重试没有按记录缩减消息

[重试准备函数](../../crates/zen-agent-context/src/workflow/compression.rs#L450)直接将压缩后用量记为原估算的 60%，随后复制原消息并向第一条消息追加说明。[模型重试分支](../../crates/zen-agent-app/src/app/services/model_completion_retry.rs#L576)使用这组消息再次准备请求。即使启用重试摘要，[生产适配器](../../crates/zen-agent-app/src/app/boundaries/model.rs#L581)仍实例化 `StubLlmCompactionSummarizer`。此结论限定于超限重试路径。

**复现。** 传入 400 个 `S` 的系统消息和 3,600 个 `U` 的用户消息，触发错误文本为 `context_length_exceeded`，没有前置检查点。对返回的 `retry_messages` 逐条按 `ceil(字符数 / 4)` 重新求和。

| 观测对象 | 重试前 | 重试后 | 变化 |
|---|---:|---:|---:|
| 重试事件记录 | 1,000 | 600 | −40% |
| 同一算法重新计量的消息正文 | 1,000 | 1,048 | +4.8% |

全部原文仍在。上述数字是函数返回的消息估算单位，未包含工具 Schema 和协议开销。后续规划器仍可能调整请求，不能据此推断供应商实收 token 的增幅。

**整改与验收。** 以上一次实际发出的请求为基线，优先移除重复历史、压缩工具输出，再次渲染并计量消息、工具和协议开销。只有新请求严格变小且满足目标预算才允许重试。无法缩减时返回明确原因。对照捕获两次模型请求，断言事件记录与重测值一致，受保护约束、当前用户消息和活跃工具链完整。

### P1-02　普通约束会阻断下一轮会话

默认 [Bounded 模式](../../crates/zen-agent-domain/src/context_frontier_runtime.rs#L9)下，[历史事实提取](../../crates/zen-agent-context/src/workflow/frontier/semantic_facts.rs#L109)会先识别约束，再对整段文本执行[敏感子串匹配](../../crates/zen-agent-context/src/workflow/frontier/fold.rs#L388)。[调用方](../../crates/zen-agent-app/src/app/frontier_rollout.rs#L238)在决定是否需要折叠之前就传播了 `UnsafeConstraint`。

**复现。** 每行使用独立 SQLite 会话和模拟模型，首轮完成后均提交 `follow-up`。

| 第一轮原文 | 第一轮 | 第二轮 |
|---|---|---|
| `不要在日志中输出用户名` | 完成 | 完成 |
| `不要在日志中输出 password` | 完成 | 失败 |
| `only change task-runner.rs` | 完成 | 失败 |

两例失败均返回 `frontier constraint requires safe manual reduction`。其中 `task-runner.rs` 包含 `sk-`，足以触发子串规则。

**整改与验收。** 先判断是否需要折叠，再检查候选内容的敏感性。无法安全摘要时保留受保护历史，继续执行原有权限和预算检查，禁止向辅助模型发送敏感原文。两条误报样例应能继续对话。另以合成凭据验证敏感值不会进入摘要、诊断或辅助请求。

### P1-03　就绪检查会写入压缩投影并改变后续请求

[就绪检查](../../crates/zen-agent-app/src/app/services/readiness.rs#L182)通过[估算入口](../../crates/zen-agent-app/src/app/services/turn.rs#L208)调用允许写入的旧版加载器。此前没有投影时，[旧版压缩策略](../../crates/zen-agent-core/src/compression.rs#L11)在超过 4 个对话项后保留最后 4 项，更早的每项截取前 160 个字符。[投影写入](../../crates/zen-agent-context/src/workflow/replay.rs#L550)后，[后续回放](../../crates/zen-agent-context/src/workflow/bounded_frontier.rs#L476)从投影游标之后加载事件。

**复现。** 两个独立会话依次提交 175 个 `x` 加 ` KEEP_THIS_MARKER`、`two`、`three`。仅实验组调用一次带会话 ID 的 `get_readiness`，随后两组都提交 `four`，捕获发给模拟模型的消息。

| 第四轮观察项 | 未查询 | 已查询 |
|---|---:|---:|
| 消息数 | 8 | 6 |
| 包含首轮末尾标记 | 是 | 否 |
| 包含 `COMPRESSED CONTEXT` | 否 | 是 |

原始事件仍在数据库，变化发生在模型可见的上下文中。

**整改与验收。** 短期可切换到[现有只读入口](../../crates/zen-agent-context/src/workflow/replay.rs#L410)，随后使估算遵循会话实际启用的策略。连续运行就绪检查、诊断和预览，断言投影、检查点、守卫状态及下一轮请求的有效内容不变。

### P1-04　普通审批续跑丢失记忆所有者与部分来源

[等待审批](../../crates/zen-agent-app/src/app/services/model_tool_call.rs#L440)时，只有存在 `interaction_claim` 才保存交互回放。没有已保存回放时，[审批续跑服务](../../crates/zen-agent-app/src/app/services/approved_tool_continuation.rs#L324)重新构建消息。[记忆读取入口](../../crates/zen-agent-app/src/app/boundaries/task.rs#L326)未传会话所有者，[SQLite 实现](../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L569)固定筛选全零本地用户，且 `USER` 级记录不限工作区。

同库同时存在本地与团队用户记录时，团队会话可能缺失自身记忆，或带入本地用户记忆。审评时只确认了查询与身份传递差异。后续普通审批的实测结果见[审评后补证](../operations/v0.34.1-context-acceptance.md)。

[重建调用](../../crates/zen-agent-app/src/app/services/approved_tool_continuation.rs#L410)及[回放组装](../../crates/zen-agent-app/src/session/workflow/submit_prompt.rs#L714)还为技能、技能索引、记忆证据、工具规则、工作记忆和知识传入空值。[续跑入口](../../crates/zen-agent-app/src/app/boundaries/task.rs#L245)使用[关闭全局规划的 Legacy 配置](../../crates/zen-agent-context/src/context_planning/candidate.rs#L142)。

**整改与验收。** 按 `session.owner_id`、工作区和会话重新校验来源权限，使用与正常请求一致的准备流程。在同一数据库中为本地用户和两名团队用户写入不同标记，分别覆盖普通审批、交互审批及重启后恢复。捕获模型请求，断言仅出现授权标记，必要工具规则、任务约束和预算策略得到保留。

### P1-05　多行和超长输入导致必需知识源失效

[自动检索](../../crates/zen-agent-app/src/app/services/knowledge.rs#L492)原样传递用户提示。[查询类型](../../crates/zen-agent-domain/src/knowledge.rs#L129)设置 4,096 字节上限，[文本校验](../../crates/zen-agent-domain/src/knowledge.rs#L933)拒绝换行和制表符等控制字符。构造失败返回 `InvalidArgument`，进入[通用错误分支](../../crates/zen-agent-app/src/app/services/knowledge.rs#L528)，只记录失败原因。[请求阻断逻辑](../../crates/zen-agent-app/src/app/boundaries/model.rs#L1812)检查的 `required_blocker` 仍为空。

**复现。** 使用[知识检索测试夹具](../../crates/zen-agent-app/tests/knowledge_prompt_context_smoke.rs#L200)，分别配置正常自动检索源与必需但固定失败的检索源。表中的 `\n` 表示真实换行。两条短提示均为 14 字节。

| 用户输入 | 正常源调用次数 | 正常源证据注入 | 必需失败源下的任务状态 | 必需失败源下的模型请求数 |
|---|---:|---|---|---:|
| `setup evidence` | 1 | 是 | FAILED | 0 |
| `setup\nevidence` | 0 | 否 | COMPLETED | 1 |
| 4,097 个 `a` | 未测 | 未测 | COMPLETED | 1 |

**整改与验收。** 从原提示独立构造有界检索文本，规范化空白，按 UTF-8 字符边界控制字节长度。保留原始用户消息。已选必需源发生查询构造错误、调用失败或超时时，统一判定是否阻断。回归覆盖多行代码、制表符、中文长文、4,096 与 4,097 字节边界，并断言必需源无法满足时模型请求数为零。

## 四、中优先级发现

### P2-01　技能正文被错误拆分，附加记录可能失真

[技能渲染器](../../crates/zen-agent-domain/src/skill_render.rs#L41)保留正文换行。[技能分块函数](../../crates/zen-agent-context/src/prompt_sections.rs#L152)将每行开头的 `- ` 都视作新技能。[分区裁剪](../../crates/zen-agent-app/src/session/workflow/context_pressure.rs#L278)依赖该边界。

**函数实测。** 在 `LOADED_SKILL_BLOCKS_HEADER` 后追加以下单个技能，保留末尾换行，将预算设为完整长度减 1 字节。

```text
- deploy: Steps
- build
- never publish
```

解析结果为三个块。裁剪保留前两行，最后的禁止发布指令消失。[技能段判定](../../crates/zen-agent-app/src/session/context_service.rs#L78)将非空截断段视为选中，[事件写入](../../crates/zen-agent-app/src/app/composition/prompt_execution_helpers.rs#L35)复用该布尔值遍历全部附件，因而可能给已移除的技能记录 `SkillContextAttached`。

**整改与验收。** 将技能 ID、版本、完整内容和必要性保留到最终渲染阶段。按结构化技能块分配预算，必要技能无法容纳时明确报错。测试正文列表、嵌套列表、多技能和仅差 1 字节的预算，逐项比对最终请求与附加事件。

### P2-02　基础估算和输出预留难以适配不同模型

[字符估算器](../../crates/zen-agent-context/src/context_planning/estimator.rs#L91)按字符数除以 4 向上取整。[预算计算入口](../../crates/zen-agent-context/src/context_planning/envelope.rs#L15)固定使用 1,024 个请求输出单位与 128 个协议开销单位。[模型桥接层](../../crates/zen-agent-llm-bridge/src/model.rs#L354)从模型配置取得实际输出上限。两套参数可能不同。系统已有校准机制，但本次未用真实 tokenizer 度量偏差。

**整改与验收。** 从同一模型路由读取窗口和输出上限。优先使用匹配的 tokenizer，无法使用时以历史真实用量校准并设置保守余量。分中文、英文、代码、JSON 和工具密集型请求统计低估率、P95 误差及服务商超限率，区分冷启动和校准后样本。

### P2-03　裁剪工具后仍沿用完整工具集合

[渲染器](../../crates/zen-agent-context/src/context_planning/renderer.rs#L88)只提交被选中的工具 Schema。[准备结果](../../crates/zen-agent-app/src/session/context_planning/preparation.rs#L411)仍返回规划前的 `canonical_tools` 和名称映射。[工具循环](../../crates/zen-agent-app/src/app/services/model_turn_loop.rs#L485)据此生成可见名称并传给[工具可见性检查](../../crates/zen-agent-app/src/app/services/tool/container_dispatcher/mod.rs#L482)。可见性与实际提供给模型的集合可能不一致。未发现足以证明绕过独立权限审批的证据。

**整改与验收。** 基于本次最终选中的工具过滤已有名称映射，保持已发出的工具名稳定。历史回放所需名称单独保存。构造只能容纳工具 A 的预算，模拟返回工具 B，验证 B 被可见性检查拒绝，历史 B 的调用与结果仍能配对。

### P2-04　多行裁剪存在平方级临时内存开销

[裁剪候选生成函数](../../crates/zen-agent-context/src/context_planning/planner.rs#L392)先生成所有逐级缩短的前缀或后缀字符串，再查找首个合适的结果。等长行场景中，`n` 行、每行 `b` 字节仅字符串正文就需要约 `b × n × (n − 1) / 2` 字节。10,000 行、每行 100 字节时约为 500 MB。这是理论推算，未测量进程峰值。

**整改与验收。** 保留行或技能边界索引，累计字节数和估算单位。约束单调时用二分查找，否则按需遍历切片。只分配最终选中的内容。使用 1,000、5,000、10,000 行日志对比峰值内存、耗时与裁剪边界，确认语义不变。

### P2-05　最终超限无法利用剩余压缩机会，失败事件缺少数值

[提交前压缩](../../crates/zen-agent-app/src/app/composition/prompt_execution_helpers.rs#L364)已经执行。后续[请求级适配器](../../crates/zen-agent-app/src/session/reduction/mod.rs#L41)原样返回请求，将剩余阶段和降级阶段计数置零。[最终检查](../../crates/zen-agent-app/src/session/context_planning/preparation.rs#L390)遇到非安全状态就返回错误。[失败处理](../../crates/zen-agent-app/src/app/services/model_completion_retry.rs#L345)把估算输入量与硬限制也记录为零，随后终止本次准备。

**整改与验收。** 保留检查决策中的真实数值和阶段结果。当可选候选仍可移除时，按最终请求的超额量做有限次重新规划。若只剩必需项，立即报告超限及原因。分别测试可恢复超限和必需项超限，验证不发生无效重试，诊断能还原判断依据。

## 五、优化路线与验收建议

### 第一阶段　先恢复请求正确性

1. 优先处理 P1-04 和 P1-05，验证所有者隔离及必需知识源的阻断条件。
2. 处理 P1-02、P1-03，让普通约束可持续回放，让只读操作不改变会话。
3. 处理 P1-01、P2-01，比较实际请求和审计记录，保证压缩有收益、技能指令完整。
4. 将上述对照实验固化为回归测试。用捕获模型请求的测试替身验证最终消息、工具与调用次数，避免只验证中间事件或摘要字段。

### 第二阶段　统一请求预算与快照

在现有 `ContextCandidate` 和 `PromptAssemblyPlan` 上补充所有者、来源版本、有效期、依赖关系及不可拆分边界。普通提交、工具循环、审批续跑、模型切换和超限重试共用最终渲染与校验逻辑。诊断只读执行相同计算。

| 保护顺序 | 内容 | 预算不足时的处理 |
|---|---|---|
| 最高 | 系统规则、当前用户明确约束、当前请求 | 保留完整，无法容纳时解释原因 |
| 高 | 任务目标、关键决策、审批状态、活跃工具链 | 保留依赖，确保调用与结果成对 |
| 中 | 最近对话、当前代码、必要技能 | 按完整任务轮次或技能块选择 |
| 可调整 | 历史摘要、非必需知识、相关记忆 | 按相关性、新鲜度和重复程度筛选 |
| 优先移除 | 重复日志、无关历史、已失效工具输出 | 去重、提取关键行，保存原始引用 |

以模型窗口扣除输出预留和安全余量得到可用输入预算。工具 Schema、消息与协议开销只计一次。先去重，再裁剪低价值工具结果，随后按完整轮次折叠历史，必要时生成受保护的结构化摘要。最终重新计量，若无法继续缩减则停止。具体比例需依据模型与实际工作负载验证。

### 第三阶段　提高长任务保真度和可观测性

- **任务状态**　独立保存目标、持续生效的约束、已完成事项、关键决定、失败尝试、待办、活跃工具链及证据引用。用户明确修改约束后更新版本。
- **摘要验证**　写入新投影前核对约束、未决事项、工具配对和历史范围。校验失败时保留上一份有效投影，并继续遵守原有访问限制。
- **指标**　按来源记录预算与保留量、裁剪原因、压缩前后重测量、真实输入用量、重试成功率、规划延迟和投影复用率。区分估算值、服务商实测值和缺失值。
- **Workbench**　提供只读请求检查视图，显示各来源用量、移除原因、保留范围与可访问的证据引用。默认避免记录提示正文、密钥和用户私有内容。

## 六、验证记录与复跑方法

### 已有专项测试

| 测试目标 | 通过数 |
|---|---:|
| `zen-agent-context --lib` | 68 |
| `compression_recovery_smoke` | 43 |
| `context_candidate_adapter_smoke` | 1 |
| `context_planning_promotion_smoke` | 3 |
| `final_context_guard_smoke` | 2 |
| `global_context_planner_smoke` | 13 |
| `knowledge_prompt_context_smoke` | 5 |
| `memory_context_smoke` | 44 |
| **合计** | **179** |

Windows 首次运行应用层用例时，临时文件访问被拒或 SQLite 无法打开数据库。改用仓库 `target` 下独立临时目录后，`latest_projection_reuse_replays_tail_tool_failure_after_reopen` 又触发默认线程栈溢出。将测试进程的 `RUST_MIN_STACK` 设为 32 MiB 后，七组应用测试全部通过。默认线程栈下的溢出原因仍需单独定位。

**后续复验**　`35ad7182` 将工具分派的异步调用固定在堆上。去除临时测量代码并清空测试进程的 `RUST_MIN_STACK` 后，原用例及所在的 43 项压缩恢复测试均通过。原表保留审评时口径，详情见[整改验收记录](../operations/v0.34.1-context-acceptance.md)。

在仓库根目录的新 PowerShell 会话中执行以下命令。需要本机已有锁定依赖缓存。

```powershell
cargo test --offline --locked -p zen-agent-context --lib -q
if ($LASTEXITCODE -ne 0) { throw 'zen-agent-context tests failed' }

$reviewTemp = Join-Path $PWD ("target/context-review-" + [guid]::NewGuid().ToString('N'))
New-Item -ItemType Directory -Path $reviewTemp | Out-Null
$env:TEMP = $reviewTemp
$env:TMP = $reviewTemp
$env:RUST_MIN_STACK = '33554432'
$targets = @(
    'compression_recovery_smoke'
    'context_candidate_adapter_smoke'
    'context_planning_promotion_smoke'
    'final_context_guard_smoke'
    'global_context_planner_smoke'
    'knowledge_prompt_context_smoke'
    'memory_context_smoke'
)
$testArgs = foreach ($target in $targets) { '--test'; $target }
cargo test --offline --locked --no-fail-fast -p zen-agent-app @testArgs -j 3 -q
if ($LASTEXITCODE -ne 0) { throw 'zen-agent-app context tests failed' }
```

### 独立复现实验的边界

以上命令只运行仓库已有专项测试。独立实验使用临时探针，未计入 179 项，也未作为测试代码提交。复现时可参考[会话测试构建器](../../crates/zen-agent-app/src/app/test_support/runtime_test_builder.rs#L336)的 `build_memory_aware`、`submit_prompt_and_capture_messages` 和[必需知识源失败用例](../../crates/zen-agent-app/tests/knowledge_prompt_context_smoke.rs#L353)，按第三、四节的输入与对照条件捕获结果。

已有测试通过与新问题复现可以同时成立。建议将**模型最终收到的请求、实际持久化状态及不同用户的可见范围**作为下一轮整改验收的直接依据。
