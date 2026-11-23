# zen-agent 框架设计与功能结构审评报告（含下一步优化路线）

**审评日期**：2026-11-23；**增量复审**：2026-11-23 17:13（HEAD `43108123`，见第九节）
**代码基线**：HEAD `84f0c4e6`（"refactor(app): split runtime queries, scheduling, and context from composition"）；上一轮审评基线 `f8e51cc4`（见 [2026-11-17 审评报告](2026-11-17-zen-agent-architecture-overdesign-and-overlap-review.md)），两者之间 101 个提交（v0.24 M1/M2/M3，3147 文件，+244,152/−26,942 行）。
**审评范围**：全工作区 23 个 Cargo 成员（16 crates + 7 bins）；框架分层、功能闭环、工程质量、旧审评问题修复核验四个独立域。
**方法与限制**：四路并行静态审评（read/grep/glob + 只读 git/统计命令），父审评对关键结论逐项抽查核实。**未运行构建、测试、性能基准或真实容器/Linux 场景**；所有"已修复"指代码层面落地，运行级效果以 v0.24 台账与新增行为测试为准。文中区分【已核实】与【推测】。行数为非空行口径（含注释与内嵌测试）。

---

## 一、执行摘要

**总体判断：六边形骨架成立、治理与安全深度是差异化资产、v0.24 收敛方向正确且执行诚实；但存在三类核心问题——①装配与测试层的"为架构而架构"成本未消（app 14 万行、72/134 单实现 trait、万行源码字符串断言）；②能力深度倒挂（治理平台级，而"个人本地日常驱动"的最基本能力被 fail-closed 锁死）；③工程治理风险（无 CI 守护下 6 天 +24 万行重构、生产 debug 镜像、版本双轨制）。**

1. **旧审评 12 项问题：6 项已修复、6 项部分修复、无一项恶化**。按需记忆正文读取、maintenance 生产接线、client 依赖链、FTS v2 单索引、审批五维语义与统一 fencing 均已落地；channeld 飞书 webhook 真实接通（邮件通道诚实降级为 unavailable）。
2. **框架**：依赖方向干净（domain 零 zen 依赖、client 仅依赖 proto、新拆 context/runtime-query/scheduler 是真正的消费者驱动拆分）；但 app 仍 139.7k 行，runtime_builder 存在"分组→拍平→再分组"三重表示，`dependency_count()` 列 8 字段返回常量 7 的失真指标仍被测试锁死，`runtime_architecture_smoke.rs` 仍 10,439 行源码布局断言。
3. **功能**：核心 turn loop 闭环完整、审批/沙箱/恢复治理闭环是真实强项；但**无 Docker 的 Windows/Linux 本地部署不能执行任何 shell 类工具**（WindowsNative/LinuxNative 只有枚举与序列化，无执行器）、**委托子任务 Queued 后无执行消费者**（任务图是治理结构不是执行引擎）、工具串行执行、无计划模式、hook 仅观察不可拦截、Team 模式仅 16/209 RPC 放行（≈7.7%）、邮件通道无生产后端、provider 仅 OpenAI 兼容 + Anthropic。
4. **工程质量**：生产 panic 密度低（≈每 3000 行 1 个 unwrap，todo!/unimplemented! 为 0）、鉴权核心（OIDC/keyring/ed25519 注册表/路径防护/RBAC 审计）实现质量高于一般水平；但**无 CI**、**生产 Docker 镜像装的是 debug 二进制**、飞书签名强制是有条件的、1633 份文档索引滞后、约 90 个版本专用一次性脚本、迁移无统一版本账本、Cargo 版本 0.20.0-alpha.1 与功能基线 v0.24 脱钩。

**一句话结论：项目最大的风险已经不是"过度设计"本身，而是"治理复杂度掩盖了核心体验缺口 + 无自动化守护的高速重构"。下一步应先补单用户本地完整体验与发布门禁，再继续结构收敛。**

---

## 二、项目画像（已核实）

| 维度 | 现状 |
|---|---|
| 形态 | 个人本地服务 + 10–20 人团队单机节点（SQLite WAL + Loopback + Nginx HTTPS 反代）；7 个二进制：service（gRPC 控制面）、cli、tui、acp、channeld、sandbox-init、document-worker |
| 规模 | src ≈36.8 万行 / 外部 tests ≈30.9 万行（845 文件、2864 个 #[test]）+ src 内嵌 480 个测试函数；Cargo.lock 616 包 |
| 最大 crate | app 139,726 行 src（+110,742 行 tests）；adapters 82,215；domain 38,126；service 22,328；cli 17,759；client 16,807；tui-app 13,980 |
| 最小 crate | tui(bin) 46 行、channel-composition 188 行、runtime-query 470 行 |
| 协议 | control_plane.proto：20 service / 209 RPC / 612 顶层 message（155KB，与旧基线一致未收敛） |
| 版本状态 | v0.24.0 全版 20/21 任务出口通过；M1-T4.4（channeld Linux/Team 现场验证）延期；`implementation_complete=false`、`release_ready=false`；项目未发布、无历史兼容义务 |
| 文档 | docs 1633 份 md（plans 797 / operations 382 / architecture 324 / superpowers 125） |

---

## 三、上一轮审评（2026-11-17）问题修复核验

逐项静态核验 @ HEAD，行号为当前实际行号。

| # | 问题 | 状态 | 关键证据 |
|---|---|---|---|
| 1 | channeld 入口空转/邮件单次 poll/固定时间戳 | **部分修复** | webhook 真实 TcpListener+axum::serve（bins/zen-agent-channeld/src/runtime.rs:231-268）；email_poll 真 interval 循环+原子 checkpoint（email_poll.rs:207-263）；时间戳已修（feishu_webhook.rs:132-137）。**但邮件轮询未接入 serve**：runtime.rs:199-210 显式 `backend_unavailable`（诚实降级，非假接通） |
| 2 | 按需记忆召回无正文读取 | **已修复** | 模型侧投影返回脱敏 excerpt+预算截断（app/src/memory/workflow/on_demand_recall.rs:61-162）；operator metadata-only 契约分离保留（:253-264）；工具 `memory.recall_on_demand` 接线+前后双授权（app/services/memory/recall.rs:136-166） |
| 3 | Frontier 折叠损失历史语义 | **部分修复（显著缓解）** | 用户约束/决定引文进 facts 永不截断、含密约束 fail-closed（zen-agent-context/src/workflow/frontier/semantic_facts.rs:103-133）；语义摘要必须保留全部 [fact:key] 否则回退（semantic_fold/assemble.rs:345-369）；新增行为测试 v024_frontier_fact_retention_smoke / v024_frontier_live_qa（未运行）。残余：>256 字符普通正文仍按设计排除；长对话运行级验证未核实 |
| 4 | maintenance 无生产调用/后台空标记 | **已修复** | SchedulerSupervisor→Maintenance worker→claim/lease/fencing 执行 FTS backfill（grpc.rs:1246、scheduler/supervisor.rs:400-407、maintenance/service.rs:32-89）；evidence.summary 真推导（evidence_derivation.rs:74-131）；rescore 入队即 Failed+unsupported（诚实降级） |
| 5 | 万行源码布局断言/失真依赖计数 | **部分修复** | 文件仍 10,439 行、74 处读源码断言；少量替换为行为契约（6b41ee59、966949d6）；**session.rs:129-141 dependency_count 列 8 字段仍返回常量 7**（deps 实际 10 字段），测试 :5763-5784 锁死 13 个固定数字 |
| 6 | 多层纯透传（StartSession 7 层） | **部分修复** | coordinator.rs 已删除；链缩短为约 5 层，仍剩 2 跳纯透传（session/service.rs:184-188 → boundaries/session.rs:28-33） |
| 7 | client→adapters / client→core→domain | **已修复** | client/Cargo.toml 仅依赖 proto；keyring 直连；cli/acp/tui-app src 中 zen_agent_service 引用为 0（service 仅 dev-dep）；有守卫测试 |
| 8 | FTS 双写与旧索引 | **已修复** | 仅写/查 memory_fts_v2（memory_store.rs:199-201 等）；安装 v2 后 DROP 旧表（schema.rs:2153-2157，pre-release 派生数据可重建） |
| 9 | CLI 占位/hook AuditOnly/双执行器拒绝/依赖准备禁用 | **部分修复** | CLI 31 个 $d 占位已删（735f0e61）；app 仍 14 处 "will move here"；hook 仍仅 AuditOnly；两个本地执行器仍恒拒且 212 行同构重复；依赖准备仍 RunDisabled；均为已声明缺口 |
| 10 | tool_rule N+1 / vector_gate 全表扫描 | **部分修复** | N+1 已批量化（prompt_context.rs:1393，16→1 次 SQL）；FTS 就绪判定改 (conn_stamp, data_version) 缓存（memory_fts_v2.rs:62-112）；**vector_gate 仍 LIMIT 10,000 事件 Rust 侧逐条解析过滤**（memory_store.rs:558-597） |
| 11 | 审批语义混叠/调度恢复规则不一 | **已修复** | 五维正交 ApprovalSemantics+Deny 优先 join（domain/policy.rs:54-174）；结构化 continuation 持久化+效果未知 fail-closed+一次性退役（scoped_approval_handoff.rs:629-773）；统一 fencing/恢复算法三 store 共用（domain/scheduler.rs:205-257） |
| 12 | 16MiB 线程栈 | **部分修复（有据保留）** | stack-probe feature+真实进程启动矩阵（v024_stack_launch.rs）；Box::pin 帧切分后 Windows debug serve 2MiB 可就绪（1MiB 仍溢出）；5 处保留 16MiB 有裁定理由（无逐帧高水位采样、Linux 未测） |

**结论**：v0.24 重构与旧报告 P0/P1 优先级高度一致（正确性与接线优先、诚实降级、行为测试先行），执行质量高。剩余重点：#5 脆弱断言与失真计数、#1 邮件生产后端、#3 长对话运行级验证。

---

## 四、框架设计评估

### 4.1 优点（已核实）

1. **依赖方向干净**：domain 零 zen 依赖；ports 仅依赖 domain；adapters 对 zen 包全部 optional/feature 化；未发现越层/反向生产依赖。
2. **新拆三个 crate 是真拆分**：context/runtime-query/scheduler 只依赖 domain/ports(+core)；scheduler 用 `SchedulerWorkerRuntime` 回调 trait 反转对 app 的依赖（app 侧仅 52 行 trait 实现）；runtime-query 用消费者定义的 `SessionQueryPorts`/`TaskQueryPorts` 聚合读取端口——这是全仓接口设计的正确范本。
3. **client 彻底轻装**：仅依赖 proto，keyring 直连，生产客户端不携带任何后端实现。
4. **装配有实质改进**：from_sqlite_store 只 Arc::new 一次再 clone 强转 ~30 个 dyn 句柄（克隆 Arc 不新建连接池）；纯复制 DTO 已宏化（lossless_struct_mapper!，client 64 处 + service 21 处）。
5. **治理机制统一**：审批五维正交语义、统一 lease/fencing/结果未知恢复算法、四故障域独立 breaker——这些是主流框架普遍没有的资产。

### 4.2 缺陷（按严重度）

| # | 缺陷 | 证据 | 严重度 |
|---|---|---|---|
| F1 | **app 体量失衡未解**：139.7k 行 src，本轮仅移出 ~12k；src/app/ 子目录 63k 行（"app 中的 app"）；services/ 57 文件 38.5k 行 | app crate 统计 | Important |
| F2 | **装配三重表示**：StorageRepos(4 分组) → 逐字段拍平回 RuntimeDependencyHandles(48 个 Arc<dyn> 扁平字段) → services_build 再逐字段 clone 进 *ServiceDeps；同一批字段三处手工同步；同一 store 仍 ≥6 个独立 Arc 分配 | runtime_builder.rs:1747-1876,1919-1967；composition.rs:414-462；services_build.rs:12-98 | Important |
| F3 | **ports 按表划分而非消费者能力**：134 个 pub trait，72 个（54%）由 SqliteRuntimeStateStore 唯一生产实现且同池；存在 10-15 行微 trait；ports 统一 anyhow::Result，错误语义不在接口层 | ports/src 统计；adapters impl grep | Important |
| F4 | **"为测试而架构"**：runtime_architecture_smoke.rs 10,439 行（63 处读源码、行数上限断言、字符串出现次数配额如 "PromptExecutionWorkflow::"≤24）；app/tests 207 文件中 46 个读源码文本；失真 dependency_count（8 字段返回 7）被 13 个固定数字断言锁死；新引入的 business_crate_boundaries.rs 约束有效但同样是字符串断言 | runtime_architecture_smoke.rs:815-849,5763-5799；session.rs:129-141 | **Important（结构收敛的最大阻力）** |
| F5 | **测试渗入生产结构**：RuntimeOptions ~88 字段 god-struct 含 legacy_approval_store_for_test；app src 中 _for_test 出现 357 处 | composition.rs:169-257；runtime_builder.rs:57 | Important |
| F6 | **协议表面积未收敛**：209 RPC/612 message，每个 DTO 平均在 domain/app snapshot/proto/client snapshot/grpc mapper/client mapper 六处表示；宏只消除抄写成本未消除表示数量；ControlPlaneGrpc 单结构体实现全部 20 service（grpc 映射层 ~13k 行） | proto 统计；grpc.rs:352 | Important |
| F7 | **crate 依赖 bin 包**：app 与 adapters 依赖 bins/zen-agent-sandbox-init（lib+main 混居），发布/裁剪边界混乱 | app/Cargo.toml:47；adapters/Cargo.toml:81 | Important |
| F8 | **app 身份混杂**：同时是应用层+装配根+部分适配层（SemanticMemoryIndex impl MemoryVectorIndexPort 在 app 内）；未文档化该约定 | app/src/memory/semantic/index.rs:264 | Important |
| F9 | **错误类型设计弱**：全 workspace 零 thiserror；domain 11 个 *Error 枚举仅 8 个 impl std::error::Error；ContextPlanningError 无 Display/Error，靠手工映射 reason 字符串；domain src 内 anyhow:: 161 次——领域层并不框架无关 | domain/src/context.rs:295-312；context/trace.rs:159-170 | Important |
| F10 | **枚举持续膨胀**：domain 387 个 pub enum，~150 个 Reason/State/Risk/Readiness 类；serde rename+as_str+from_str 三件套大量手写（语义不同不可强行合并，但生成方式应统一） | domain grep 统计 | Minor（治理）|
| F11 | 过细 crate：channel-composition 188 行（仅 re-export）、tui bin 46 行；剩余 2 跳纯透传；空 trait ExtensionDiagnosticsReader；null-object 适配器定义在装配文件内；team 路径 start_session 手工拼 Reply 硬编码 runtime_event_count:1 | channel-composition/Cargo.toml；contracts.rs:884；session_skill_control.rs:803-811 | Minor |

---

## 五、功能结构评估

### 5.1 优点（已核实）

1. **核心 agent 循环闭环完整**：有界 turn 循环+每轮取消检查点+轮间 reduction+reactive retry+未完成答案 nudge+审批续接回灌（model_turn_loop.rs:86-220）；流式投影覆盖 text/thinking/tool-call/usage/error，不支持时诚实回退；中断按 TurnPhase 建模、resume 快照、审批 continuation 持久化。
2. **工具/审批/沙箱治理闭环是真实强项**：~25 个内置工具+MCP；R0–R4 风险 × Once/Session/ExactRule 授权 × TTL × 后端校验；Docker one-shot 快照隔离（宿主绝对路径不可见、无宿主回退）；MCP mutation 仅 stdio、HTTP 写拒绝；持久化审批权威+崩溃恢复比主流框架更严谨。
3. **记忆/上下文机制协作在代码层清晰**：六套记忆源各有独立投影/预算/诊断四元组（state/count/rendered_chars/note）贯穿全链；FTS v2+本地 ONNX 语义向量混合召回；四故障域独立降级。
4. **文档诚实度高**：生产源码零 todo!/unimplemented!；所有 stub 几乎都是有意的 fail-closed 决策且被 v0.24 台账如实记录（release_ready=false），不伪报成功。

### 5.2 能力缺口清单（生产路径，按优先级）

| # | 缺口 | 证据 | 严重度 |
|---|---|---|---|
| C1 | **无 Docker 则本地 shell/进程类工具全拒**：BackendKind::{WindowsNative,LinuxNative} 只有枚举与 SQLite 序列化，adapters 无执行器；native.shell.run 恒拒；opaque shell 强制 Docker。与"个人本地"定位直接冲突 | domain/security.rs:73-80；approval_authority_store.rs:2260-2261（adapters 内仅此 4 处引用）；native_tool_executor.rs:619；opaque_shell_admission.rs:71-74 | 🔴 |
| C2 | **委托子任务"有治理无执行"**：CreateDelegatedTaskPlan/Review 是生产 RPC，approve 创建 Queued 子任务并连边，但全 app src 中 Queued 仅 4 处引用（创建/取消/进度映射），**无任何执行器消费**；后台作业只处理 memory_evidence/deposition 三类。任务图是记录/诊断结构，不是执行引擎 | task/graph_service.rs:235-259；task.rs:232,598；background_jobs.rs:567-580 | 🔴 |
| C3 | **Team 模式控制面覆盖 16/209 RPC（≈7.7%）**：12 scoped+2 execution+WhoAmI/RevokeCurrentToken，其余一律 team.migration_required；记忆/技能/知识库/调度团队不可用；/api/v1/me 同名不同义靠模式互斥隔离 | team_auth.rs:386-409,550,565 | 🔴 |
| C4 | **channeld 邮件通道无生产后端**（飞书入站已通；M1-T4.4 Linux/Team 现场验证延期） | channeld/runtime.rs:199-210 | 🔴 |
| C5 | **工具串行执行**：`for tool_call in tool_calls` 逐个 await，无并行；无模型可用的 task.spawn 类子代理工具；domain 测试明确拒绝 free_subagent 关系 | model_tool_call.rs:157；tests/task_domain_smoke.rs:28 | 🟠 |
| C6 | **无计划模式**：全仓无 plan_mode/模型可写 plan/todo 工具 | grep 核实 | 🟠 |
| C7 | **hook 仅 InspectOnly 且吞错**：不能拦截/改写工具调用（对比 Claude Code PreToolUse 可 block）；外部执行自 v0.6.4 延期 | composition.rs:497-537；domain/hook.rs:111-113 | 🟠 |
| C8 | **provider 广度窄**：仅 OpenAiCompatible/Anthropic/Static(fixture)，Ollama 显式 unsupported；底层 taiyi-llm 为外部 git 依赖，演进受上游约束；web 检索单供应商 Tavily 且 endpoint 钉死 | llm-bridge/factory.rs:85-133；web/tavily.rs:23 | 🟠 |
| C9 | **权限模型强但 UX 重**：五维审批+Role×Risk×Scope 矩阵严谨，但缺"命令前缀 allowlist/简单 settings"轻量层；autonomy/delegation 配置要走 ~223 个 CLI 子命令 | args/mod.rs 统计；autonomy/service.rs:24-78 | 🟠 |
| C10 | 依赖准备 run 永久禁用（proposal/review 管线真实）；archivist llm_assisted 配置即拒；LLM compaction 默认禁用；maintenance 仅支持 memory_fts.backfill；learning 6 类意图中 2 类恒 DEFERRED | dependency_preparation.rs:113；config.rs:1402-1406；maintenance/service.rs:160-164；learning.rs:276-303 | 🟡 |
| C11 | ACP 最小集（initialize/new/prompt/cancel，拒绝 mcp_servers/additional_directories，无 session/load）；Mobile 读为主；无 OTel/Prometheus 导出；无标准任务基准 harness（内部 canary/检索 eval 存在） | acp/connection.rs:488-492；zen-agent-http/lib.rs:20-69 | 🟡 |

### 5.3 产品定位判断

六条产品线（个人本地/团队单机/移动/IM 通道/知识库/文档交付）都有真实实现，但**深度倒挂**：治理/记忆/审批/恢复做到平台级深度，而每条新线都停在"安全子集"阶段，最基本的"个人本地日常驱动"（无 Docker 执行 shell/测试/构建、本地模型、可执行技能）反而被锁死。记忆/上下文的用户心智负担重：六套记忆概念+三套压缩概念，配置面约 315+ pub 字段、91 个 Config 结构、336 个 CLI arg——是"平台级"而非"个人工具级"的配置面。

**【推测】功能面过宽导致核心体验缺口被治理复杂度掩盖；v0.24 收敛仍在结构层，未触及"能力优先级"重排。**

---

## 六、工程质量评估

### 6.1 优点（已核实）

- 生产路径 panic 密度低：unwrap≈112、expect≈250、panic! 仅 2、todo!/unimplemented! 0（≈每 3000 行 1 个 unwrap；docker/control.rs 表面 41 个 unwrap 已核实全在测试模块，为统计假阳性）。
- 鉴权核心质量高：OIDC RS256 钉死+typ 白名单+kid 必需+JWKS 限额/禁重定向/fail-closed；HTTP Host/Origin 钉扎+拒 query token+no-store；客户端 keyring+endpoint 作用域隔离；MCP 远程注册表 root allowlist+publisher key 钉扎+ed25519+sha256；路径遍历防护（canonicalize 根+逐组件校验+Windows 设备名/ADS/敏感路径拒绝）；RBAC 配额与审计同事务。
- 单点迁移工程严谨（approval_migration 备份哈希/阶段 marker/epoch 围栏/integrity_check）；依赖统一良好（syn/tokio 各一份）；Dockerfile digest 钉扎+非 root；git 工作区干净。

### 6.2 缺陷（按严重度）

| # | 缺陷 | 证据 | 严重度 |
|---|---|---|---|
| E1 | **无 CI**：无 .github/workflows 及任何 CI 配置；68 万行、3300+ 测试全靠本地脚本门禁；6 天 +24 万行重构期风险放大 | glob 核实；.cargo/config.toml（jobs=1、RUST_TEST_THREADS=1） | **Important** |
| E2 | **生产镜像为 debug 构建**：`cargo build --locked -p zen-agent-service` 无 --release，复制 target/debug/ 产物；CARGO_BUILD_JOBS=1 | packaging/service/Dockerfile:19-20 | **Important** |
| E3 | **飞书签名强制是有条件的**：仅"签名头存在且无效"才拒；无签名头时强制签名+±300s 时钟以 app_id+tenant_key 均配置为前提，否则 CBC 解密成功即接受（CBC 可延展、无完整性）。注：AES-256-CBC 是飞书协议强制，非选型失误；应在 encrypt_key 启用而 app_id/tenant_key 缺失时 fail-closed。另：签名比较用 eq_ignore_ascii_case 非常量时间 | feishu_callback.rs:124-136,199-229,554 | Important（条件性）|
| E4 | **脆弱架构测试占主导**：845 个外部测试文件中 129 个读文件内容、123 个引用 src 路径；内嵌测试同样读源码串；internalize 趋势只是把耦合搬进 src（内化比例仍仅 ≈14%）；grpc_smoke.rs 9,773 行等同类巨文件 | 见 F4；snapshot.rs:779、runtime_builder.rs:2418 等 | Important |
| E5 | **配置面巨大且无统一 schema 层**：91 个 Config 结构、service/config.rs 2,397 行含 M4 前兼容别名、52 个 env 变量、336 个 CLI arg；三层优先级靠逐字段 or_else 链 | service/config.rs:47-56,765-930 | Important |
| E6 | **版本双轨制**：Cargo workspace.version=0.20.0-alpha.1 vs 功能基线 v0.24（plans/v0.24.0 85 份文档）；发布追溯只能靠文档；operations/README 索引停留在 10-31/"v0.22 系列" | Cargo.toml:32；docs/operations/README.md | Important |
| E7 | **版本专用脚本/迁移堆积**：scripts/ 118 文件中约 90 个 v0.18.3…v0.22.3 一次性 probe/rehearse/freeze/run 脚本，无通用 runner；迁移无统一 user_version 账本，靠 ensure_column+各 store 手工 PRAGMA/ALTER；approval_migration 硬编码 runtime_epoch='v0.20.0-m6' CHECK | scripts/ 统计；schema.rs:4270；approval_migration.rs:540 | Important |
| E8 | 服务端 secrets 走明文 env（飞书 outbound 仅 env: 引用；keyring 只覆盖客户端凭据/MCP OAuth）；OIDC member 文件每请求读盘无缓存 | feishu_callback.rs:596-607；oidc.rs:229 | Minor→Important 视部署 |
| E9 | 超大文件 top：cli/output/mod.rs 4,586、sqlite/schema.rs 4,055、prompt_context.rs 3,692、reducer.rs 3,544、client/snapshots.rs 3,537；sqlite 目录 84 个 store 文件；allow(dead_code) 84 处（重构残留信号） | 统计核实 | Minor |
| E10 | tokio test-util 泄漏进生产 features；rust-toolchain channel="stable" 未钉扎（镜像 rust:1.98.0 漂移风险）；探针 env/feature 进生产二进制；sdd-probe/write-probe.txt 被跟踪；陈旧 worktree 未 prune；.superpowers/sdd 48 份过程文档先于 ignore 入库 | Cargo.toml:74；rust-toolchain.toml；git 核实 | Minor |

---

## 七、下一步优化方向（优先级矩阵）

原则：延续 v0.24 已验证的方法论——**先行为保护后结构删除、诚实降级不伪报、收益必须实测、不预设删行数/包数/提速比例**。本轮新增的核心主张：**把"能力优先级重排"提到与"结构收敛"同级，先补单用户本地完整体验与发布门禁。**

### P0：发布门禁与正确性收口（v0.24 收尾 / v0.25 入口）

| 工作项 | 内容 | 验收依据 |
|---|---|---|
| 最小 CI（E1） | fmt/clippy/check + 核心 crate 测试分层（app/domain/adapters 行为测试优先）；docker-live/Linux 类保持手动门并建档 | 每次提交自动守护；重构期回归可被机器捕获 |
| release 镜像（E2） | Dockerfile 改 --release（或独立 release profile），保留 digest 钉扎/非 root；构建时间实测 | 生产镜像为 release 产物，启动/延迟有前后对照 |
| 飞书签名 fail-closed（E3） | encrypt_key 启用而 app_id/tenant_key 缺失时拒绝启动或拒绝回调；常量时间比较 | 缺配置注入测试拒绝；合法回调不受影响 |
| Frontier 运行级验证（#3） | 真实长对话 QA：早期约束/用户决定/工具结果折叠后仍可用、原始历史可回读；覆盖阈值附近/Semantic 开关/失败/Shadow | v024_frontier_live_qa 真实模型运行证据，而非仅快照测试 |
| Linux/真实容器现场验证（M1-T4.4） | channeld 飞书闭环 + 沙箱 + 栈测量在 Linux 实机/容器补证 | 关闭 v0.24 台账两个保留缺口，才谈 release_ready |

### P1：能力优先级重排——先补"单用户本地 coding agent 完整体验"

| 工作项 | 内容 | 验收依据 |
|---|---|---|
| 本地执行故事（C1） | 二选一并立项：①Windows/Linux 受限原生执行器（复用现有审批/风险/路径防护，进程级约束+审计，明确支持边界）；②Docker 一键引导+降级体验（无 Docker 时只读工具可用并明示）。**这是个人定位的最大缺口，建议作为 v0.25 硬出口** | 无 Docker 的 Windows 本地可完成"读代码→改文件→跑测试"基本回路，或引导路径一键可用；越权/危险命令仍被审批拦截 |
| 受控子代理执行引擎（C2/C5） | 给 Queued 子任务接受审批约束的执行器（复用 SubmitPrompt 路径），把任务图从治理结构升级为执行结构；只读工具调用并行化（join_all 受限并发） | 委托计划 approve 后子任务真实执行并产出可验证结果；崩溃/取消/审批拒绝路径有测试；并行不破坏审批与事件顺序 |
| 轻量权限 UX（C9） | CLI/TUI 增加"命令前缀/路径 allowlist"轻量层，映射到现有 ExactRule/Session grant，保留底层五维严谨性 | 常见"允许本会话跑 cargo/npm"一次授权完成；底层授权语义不扩大 |
| hook 可拦截（C7） | InspectOnly 升级为 pre_tool_use 可返回 deny，复用现有 policy 决策管线 | hook deny 真实阻断工具执行并有审计；失败不扩散 |
| provider 广度（C8） | 评估经 OpenAI 兼容 endpoint 接 Ollama/vLLM（上游 taiyi-llm 约束需先核实）；web 检索抽象多供应商 | 本地模型离线回路可用或明确不支持声明 |
| 宽面冻结/降级决策（C3/C4） | 邮件通道：接真实 IMAP 后端或明确退役；Team：按"会话+审批+记忆只读"渐进扩 RPC 清单而非长期 migration_required；ACP 维持最小集并文档化 | 每条线有明确支持承诺与退出条件，不再"半深"悬置 |

### P1：结构收敛（延续 v0.24 方向，先拆测试阻力）

| 工作项 | 内容 | 验收依据 |
|---|---|---|
| 失真指标与配额断言（F4） | 删 dependency_count 及 13 个固定数字断言、字符串出现次数配额、行数上限断言；先补等价行为保护；依赖方向约束改用 cargo metadata 解析依赖图（business_crate_boundaries 一并迁移） | 行为覆盖不减少；结构改动不再撞字符串断言 |
| 装配三重表示（F2/F5） | RuntimeServices::build 直接消费 StorageRepos+RuntimeAdapters，删除/别名化 RuntimeDependencyHandles；for_test 覆盖项移入独立 TestOverrides（cfg(test)/feature），生产 struct 不含 for_test 字段 | 字段单点定义；装配行为/事务不变；_for_test 生产引用清零 |
| ports 消费者聚合试点（F3） | 复制 SessionQueryPorts 模式，先 session/skill 域；72 个单实现 store trait 按聚合根逐步合并（保留向量索引/审批权威等独立替换能力）；微 trait 并入所属聚合 | 装配字段/dyn 句柄/测试 fake 数量下降；事务与替换行为不变 |
| 剩余透传（#6） | facade+boundary 2 跳合并为 1 跳（保留断循环引用职责） | 调用链前后对照；公共 API 不变 |

### P2：体量、协议与类型治理

| 工作项 | 内容 |
|---|---|
| app 继续拆分（F1） | 复制 context 成功模式：team_* → zen-agent-team；extensions+learning+skill → zen-agent-skills；sandbox_execution 并入 adapters 或独立；SemanticMemoryIndex 迁往 adapters（F8）；编译收益实测 |
| crate 边界（F7/F11） | sandbox-init 共享库抽为 crate（bin 只留 main）；channel-composition/tui bin 合并；null-object 归位；空 trait 删除 |
| 协议使用面审计（F6） | 统计 209 RPC 实际消费者（哪些只被诊断/测试调用），按消费者合并快照类型；语义一致 DTO 评估共享 schema 生成；修 team start_session 硬编码 Reply 分叉 |
| 错误类型（F9/F10） | domain/ports 引入 thiserror，补全 11 个 Error 枚举 Display+Error；anyhow 限于装配/IO 上下文；wire reason code 统一注册表+宏生成（不强行合并语义） |
| 配置分层（E5） | 315+ 字段分为 user-facing（3 档预设：off/个人/团队 + 少量旋钮）与 operator-only；收敛兼容别名；统一 schema 校验与优先级文档；推广 ExplainProfileFact 式"记忆在哪里/何时生效/如何删"解释入口 |
| 版本与文档契约（E6） | Cargo 版本跟随功能基线，或把双编号制写入发布契约并在产物嵌入基线标识；更新 operations/architecture 索引；旧版本脚本/计划归档移出主干 |
| 迁移账本（E7） | 统一 user_version 迁移 ledger + 启动自愈保留；首次发布前定义最低支持版本与回滚边界 |
| 性能残留（#10） | vector_gate 10k 事件过滤下推 SQL；OIDC member 文件缓存；unwrap 热点（semantic/builder、cancellation、embedding/runtime）逐个审计 |
| 可观测与评测（C11） | 已有 reduction/memory/skill 诊断指标接 OTel exporter（不另造一套）；内部 canary/检索 eval 扩展为可复跑任务级基准（哪怕 20 个真实场景），**以客观基准替代文档台账作为"能力完成"出口** |
| 卫生（E10） | test-util 移 dev-deps；工具链钉扎；探针 feature 隔离；sdd-probe/过程文档移出索引；worktree prune |

### 阶段退出条件（建议）

- **阶段一（P0）**：CI 上线、release 镜像、飞书 fail-closed、Frontier 真实 QA 与 Linux/容器补证完成 → v0.24 两个保留缺口关闭，才评估 release_ready。
- **阶段二（P1 能力）**：无 Docker 本地执行回路（或一键引导）+ 受控子代理执行 + 轻量权限 UX 有端到端证据 → "个人本地 coding agent"定位成立。
- **阶段三（P1 结构 + P2）**：每域独立可审查变更；行为保护先行；编译/栈/延迟收益只报告实测值；宽面产品线各有明确支持承诺。

---

## 八、执行前审查清单

- [ ] 每项变更有当前调用者、触发配置与用户场景，不只凭文件大小/类型名。
- [ ] 区分结构重复、业务差异、安全校验与迁移兼容职责（filesystem_broker、approval_migration、fail-closed 执行器保留边界不变）。
- [ ] 先建立等价行为保护，再移除布局断言；依赖方向约束保留并结构化。
- [ ] 本地执行器/子代理执行器设计不扩大授权：复用五维审批语义、fencing、结果未知不重放。
- [ ] 涉及审批/任务/存储改动覆盖越权、重启、并发、迁移中断场景。
- [ ] 编译、栈、延迟、内存与代码削减收益均有前后对照；未测量项明确标记。
- [ ] 能力"完成"判定以可复跑基准/真实入口证据为准，不以状态快照或文档台账为准。

---

## 附：审评方法说明

本报告由四路独立并行静态审评汇总：①旧审评 12 项逐项修复核验；②框架分层/依赖图/装配/协议/类型设计；③功能闭环/能力缺口/多端成熟度/主流框架对比；④测试策略/代码健康/安全/配置运维/文档/构建/git 卫生。父审评对以下关键结论做了独立抽查核实：生产 debug 镜像（Dockerfile:19-20）、无 CI、dependency_count 失真（session.rs:129-141）、app→bin 依赖（app/Cargo.toml:47）、邮件通道诚实降级（channeld/runtime.rs:199-210）、工具串行（model_tool_call.rs:157）、Queued 无执行消费者（app src 仅 4 处引用）、Team 白名单（team_auth.rs:386-409，**核实为 16/209 而非子审评报告的 17/209**）、WindowsNative/LinuxNative 无执行器（adapters 内仅序列化 4 处引用）。

未运行构建/测试/基准；Linux 与真实容器行为、Frontier 长对话运行效果、编译/性能收益均为待验证项。推测性判断已在正文标注。

---

## 九、增量复审（2026-11-23 17:13，HEAD `43108123`）

**复审范围**：`84f0c4e6..43108123` 的实质变更——`45334ca1`（Linux 补验证据）、`b1c9ff1b`（租约刷新/启动恢复分页/Team 部署预检）及 merge，45 个源码/契约文件 +994/−108。单审评员通读全部 diff（变更规模可控且相互关联，未拆分子代理）；结构性结论在新 HEAD 抽查复核。

### 9.1 变更质量评价：三项修复均为正确性/可运维性实质改进，无新增架构债

**① 租约时间语义修复（已核实，正面）**
`BackgroundJobClaimRequest`/`ScheduledAutomationClaimRequest` 新增 `due_before`（逻辑调度截止）与 `now`（真实认领时刻，用于租约与执行期限）分离（ports/background_job_store.rs:13-16、stewardship_store.rs:42-45）；调用侧 `claim_at = max(request.now, now_utc())`、`heartbeat_now.max(claim_at)`、`started_at/finished_at` 单调钳制（task/background_jobs.rs:128-186、stewardship/workflow/schedules.rs:243-510）。修复了"调用方传入逻辑/过期时间导致租约按墙钟提前过期、心跳回退"的真实风险；SQL 占位符与绑定顺序核对无误（?2→?7/?8，due_before 取 min(due_before, now) 防止认领未来到期作业）。新增行为测试（sqlite_scheduled_automation_claim_smoke +54、background_job_recovery_smoke +44）。

**② 启动恢复分页 + claims_only 安全不变量（已核实，正面）**
原"清单超过 256 条即硬失败"改为分页循环：120s 总期限、每页 `MAX_STARTUP_RECONCILE_ENTRIES`、停滞检测（recovered==0 即 bail）、breaker 检查（sandbox_process_bootstrap.rs:24-59）。关键安全设计：**部分清单页只允许 reconcile 已声明 claim（`sweep_unclaimed=false`），未认领资源的清扫推迟到完整清单可见**，且该不变量在三层强制——domain 报告契约（sandbox_runtime.rs:1892 `!sweep_unclaimed && total_disposed != Some(0)` 即违约）、coordinator 校验（recovery.rs:129-131,174）、adapters 执行路径（docker/lifecycle.rs:373-416 跳过未认领处置与终态空 discovery 检查、filesystem_broker/mod.rs:450、docker.rs:1704）。这消除了"分页误删页外活 claim 资源"的竞态，方向与 v0.24"结果未知不重放"规约一致。runtime_builder 恢复失败日志改 `{error:#}` 全链输出，可诊断性改善。

**③ Team 部署预检（已核实，正面）**
新增 `check-team-deployment --profile-dir` 命令与 JSON 报告（team_deployment.rs，247 行）：profile/team 模式校验、Linux workspace 可写性、**GID 65532 chown 能力探测**（直接诊断 Linux 补验发现的 `chown EPERM` 阻塞并给出可操作修复指引）、Docker CLI 权威/敌意环境/socket 身份/runtime 策略/daemon/镜像逐项检查。聚合 fail-closed（Skipped/Failed 均 ready=false）；复用生产校验函数（verify_cli_authority 转 pub、probe 拆出 inspect_engine/inspect_pinned_image，session_container 同步去重），未造平行实现。测试为真实进程行为测试，含**秘密不外泄断言**与"不创建状态"断言（team_deployment_preflight.rs:22-36）——符合本报告倡导的行为测试方向。

### 9.2 发布缺口状态更新（对照第一节 P0）

| P0 项 | 新状态 |
|---|---|
| Linux/真实容器补证 | **大部分关闭**：Linux x86_64 实进程 channeld 闭环（重连/投递/SIGINT/SIGTERM/无重复投递）、Mobile 重启恢复 3 项、真实 ONNX 容量压测、CLI/service debug+release 栈矩阵（120 条握手采样，显式 1/2/4/8/16MiB 与实测相符）均通过（evidence/2026-11-22-linux-follow-up.md）。**剩余**：Team 试点现场验收（无试点 + Docker Workspace chown EPERM 待 sudo/GID 授权）、Linux aarch64 栈测量、栈高水位采样。台账如实保持 20/21、release_ready=false |
| Frontier 运行级验证 | 无新增证据，仍为待验证项 |
| 最小 CI / release 镜像 / 飞书 fail-closed | **均未变**（.github、packaging/service/Dockerfile、feishu_callback.rs 不在 diff 中，抽查核实），仍为 P0 |

### 9.3 新增发现

| # | 发现 | 证据 | 严重度 |
|---|---|---|---|
| N1 | **语义检索万条级延迟首次量化**：10,000 条记忆热查询 p50≈1,049ms / p95≈1,227ms，重建 728s；1,000 条 p95≈155ms（过 500ms 上限）。10k 档仅记录观测未设上限——个人长期使用时记忆检索将成为秒级瓶颈，提示向量检索为暴力扫描，需 ANN/索引下推或分层召回 | evidence/m1/reports/semantic-capacity-linux-x86_64.json；linux-follow-up.md:50-55 | **Important（新量化性能风险，并入 P2 性能项并建议提前）** |
| N2 | 预检/恢复新常量未走配置面：STARTUP_RECOVERY_TIMEOUT=120s 硬编码；tempfile="3" 为直接版本未入 workspace.dependencies（与全仓 pin 约定不一致） | sandbox_process_bootstrap.rs:14；service/Cargo.toml:25 | Minor |
| N3 | 恢复停滞判定 `recovered==0 && more_work` 即 bail：若剩余条目全部为合法 retained（如另一活实例持有），启动将 fail-closed 拒绝——与既有安全语义一致，但多实例误配场景的报错信息可更具指向性 | sandbox_process_bootstrap.rs:52-56 | Minor（信息） |
| N4 | 既有脆弱契约测试随行为变更同步修改（v0200_m2_docker_lifecycle_contract 42 行、v0200_m5_output_candidate +6）——印证 F4"布局/契约断言是每次变更的固定税"，本轮又缴了一次 | git show b1c9ff1b | 佐证 F4 |

### 9.4 结构性结论复核（新 HEAD 抽查）

- runtime_architecture_smoke.rs 仍 9,962 非空行（10,439 物理行），未收敛——F4 成立。
- session.rs dependency_count 仍列 8 字段返回常量 7——F4 失真指标成立。
- 无 CI、生产 debug 镜像、workspace 版本 0.20.0-alpha.1 均未变——E1/E2/E6 成立。
- app 体量、ports 粒度、209 RPC、能力缺口清单（C1–C11）不受本增量影响，全部维持原判。
- 本地 master 与 origin/master 已对齐（43108123），工作区干净。

### 9.5 复审结论

**本增量是高质量的收尾修复：租约时间语义、分页恢复安全不变量、部署预检三项都针对真实运行风险，实现复用生产校验、fail-closed、配行为测试，未引入新的架构债；Linux 平台缺口大部分关闭且台账诚实。** 但它不改变本报告的三个核心判断：①结构收敛仍卡在脆弱测试与 app 体量（本轮又为契约断言缴税，N4）；②能力深度倒挂未触及（C1 无 Docker 本地执行、C2 子任务执行引擎仍是最高优先）；③治理风险未除（无 CI、debug 镜像、版本双轨）。**新增 N1 把"记忆检索万条级秒级延迟"从推测变为量化事实，建议在 P2 性能项中提前处理。** P0 清单更新为：最小 CI、release 镜像、飞书 fail-closed、Frontier 真实 QA、Team 试点现场验收（含 GID 65532 授权，可用新预检命令驱动）+ aarch64 栈补测。
