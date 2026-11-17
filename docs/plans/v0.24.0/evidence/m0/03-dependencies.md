# M0-T1.3 依赖、调用链和 Port 基线

基线 `dd1229c5`，环境/配方沿用 01。状态：Windows 依赖树及静态职责核查已建立，Linux 树有环境缺口；本包不调整包或接口。源码无变更。

## 依赖树实际采集

逐包对 client、CLI、TUI、TUI-app、ACP 运行 `cargo tree --locked --offline -p <包> --edges normal/all --target <平台>`。最终记录为 `logs/t13final-*`：27 条命令中 17 条退出 0（10 条 Windows 树、4 条 CLI/TUI test-helpers、protected-secrets、feature 反向树、源码边界检索），10 条 Linux 树退出 101，缺平台相关缓存包；不计作编译或 Linux 验收通过。每个命令均有 JSON、实际耗时、commit 和完整日志。

早期 `t13-*`（沙箱索引缺失）、`t13r-*`（部分包未缓存）、`t13-online-probe` 和 `t13-bounded-online` 是诊断及重试记录，不覆盖最终结果。原联网进程长时间无进展后仅终止经 PID/命令行核实的本任务进程；限时重试成功。Windows fetch 的日志单独保留，下载成功条目不等于整条 fetch 已成功退出。

| 包 | normal / all（Windows） | 必须处理的路径 |
|---|---|---|
| zen-agent-client | 均退出 0 | client→adapters/protected-secrets→domain/ports；非 optional sandbox-protocol 和 cfg(windows) windows-sys；client→core→domain |
| zen-agent-cli | 均退出 0，test-helpers 也单独采集 | 直接 core（doctor/Profile）及 TUI；dev-dependencies→service→adapters/full，不能只改 client |
| zen-agent-tui | 均退出 0，test-helpers 单独采集 | TUI 包装入口→tui-app；包合并先迁移边界契约 |
| zen-agent-tui-app | 均退出 0 | dev-dependencies→service（no-default-features 仍通过服务普通依赖带 full adapters） |
| zen-agent-acp | 均退出 0 | client 普通路径和 dev-dependencies→service；rust-version 1.88 下限不等于本次用该版本构建 |

`t13final-feature-inverse.log` 解释 CLI feature 激活来源；`t13final-secrets.log` 独立验证 adapters-secrets 配方。`--edges all` 含 feature/build/dev，不是部署产物清单；每命令独立 -p，但 Cargo 仍按 workspace lock 解析，不能当作发布 tarball 的完全独立构建。

## 调用链及职责（静态证据，不声称动态覆盖）

| 代表请求 | 链路与职责 | 后续边界 |
|---|---|---|
| 会话提交 | session/service.rs:245 的 facade 组装输入→app/boundaries/session.rs:69 转发 RuntimeArchitecture→PromptSubmitExecutor / prompt_execution.rs 编排→SessionService 的 sessions/tasks/runtime_events→SessionStorePort/RuntimeEventStorePort | facade/边界存在纯转发候选；执行编排、授权根、会话状态/事件事务、取消与 shutdown 不是纯转发，M2-T3 先做行为等价 |
| 工具调用 | composition/extensions_memory_task_tool.rs:1419→ToolService 的 ToolRuntime 实现→admission_gate→container_dispatcher→ToolExecutorPort / sandbox bridge | policy、budget、审批和执行 fencing 保留；registry/catalog、输出缩减和 side-effects 回调不能按跳数删除 |
| 按需记忆 | memory/service.rs:112→MemoryService::recall_memory_on_demand（app/services/memory.rs:218）→on_demand_recall workflow / prompt_context→MemoryStorePort；模型经 special_tools 调 MemoryRecallToolRuntime | 授权主体、scope/预算和 operator 投影有实际职责，M1-T2 先修复，M2 再拍平 |
| 技能推荐 | extensions/service.rs:460→boundaries/extensions.rs:189→composition/extensions_memory_task_tool.rs:133→ExtensionService::recommend_skills:859→validate_recommend_skills_request / catalog / evaluate_skill_recommendations | 前层纯转发候选，服务校验/检索/排序属于领域行为；不预设整个 boundaries 目录退役 |

可复核来源：`t13final-boundaries.log`、上述符号及源文件。链路未运行 trace，动态回调/取消等价性留给 M2-T3，不能以静态链证明删除安全。

## Port 消费者、事务和替换矩阵

| Port / 实现 | 消费者及生命周期 | 事务/替换边界与处置 |
|---|---|---|
| SessionStorePort / SqliteRuntimeStateStore | SessionServiceDeps.sessions、ToolServiceDeps.sessions、TaskServiceDeps.sessions；运行时共享句柄 | session 与事件必须按既有事务操作保留；有独立测试替身价值，不能仅因同为 SQLite 合并 |
| TaskStorePort / SqliteRuntimeStateStore | SessionServiceDeps.tasks、TaskServiceDeps.tasks；任务生命周期 | runtime_builder 对 TaskGraphStorePort / TaskDelegationPlanStorePort 同类型组合；可评估命名依赖组，跨方法原子性仍需 M2-T4 审计 |
| ToolCallStorePort / SqliteRuntimeStateStore | ToolService、TaskService；执行记录生命周期 | 与审批权威/副作用不可任意合成一事务；结果未知恢复由 M2-T6/M3-T3 保护 |
| MemoryStorePort / SqliteRuntimeStateStore | MemoryServiceDeps.memories、TaskServiceDeps.memories、SemanticMemoryIndex.memory | 与 MemoryEvidenceStorePort/MemoryDepositionStorePort 在 builder 同 N 类型；同实现不证明同事务/生命周期，待 M2-T4 方法级审计 |
| MemoryVectorIndexPort / SemanticMemoryIndex（另有 SQLite 实现） | builder 独立 Option<Arc<dyn MemoryVectorIndexPort>>；语义生命周期 | SemanticMemoryIndex::new 独立接受 MemoryStorePort、SemanticMemoryStorePort、EmbeddingPort、SemanticRecallPolicy；embedding 无需实现总存储接口，必须可替换/故障降级 |
| ApprovalAuthorityStorePort / SqliteApprovalAuthorityStore | scoped approval handoff、admission；独立权威和 epoch | fenced authority 库，原子准入/审计有独立事务边界；不能与普通 store 聚合后削弱 fencing |
| BackgroundJobStorePort / SqliteRuntimeStateStore | SessionService、MemoryService、TaskService 后台运行 | claim/续租/执行结果未知各自状态语义；与 maintenance 后端接线不同，M1-T5/M3-T3 分别验证 |

builder 的准确泛型约束见 `runtime_builder.rs:1914` 起；独立语义实现见 `memory/semantic/index.rs:21–46`；各服务依赖见 services/{session,task,memory,tool}.rs 的 Deps。此矩阵不批准任何 Port 聚合：同事务的完整方法级证明和每个替身清单仍是 M2-T4 的前置审计，不把未知写成等价。

## 凭据与后续约束

ProtectedSecretBackend / KeyringProtectedSecretBackend 在 adapters/mcp_oauth_token_store.rs 定义，client/workspace.rs 等引用；服务端 OAuth token store 也依赖它。M2-T2 选择中立轻量契约或客户端本地适配，保留命名、格式、错误和迁移，不引入 service/adapters→client 反向依赖。Linux 实际构建、隔离发包和 M2 依赖收益仍未验证。
