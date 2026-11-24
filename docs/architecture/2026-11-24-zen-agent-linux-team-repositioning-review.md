# zen-agent 重新定位审评报告与演进路线

> **新定位**：部署在 **Linux 服务器上的小团队（5–30 人）Agent 运行时**，彻底放弃个人用户在 Windows 本机使用的场景。  
> **审评日期**：2026-11-24  
> **审评基线**：HEAD `2c322954`（`v0.25.0-alpha.1`）  
> **审评方法**：四路并行静态源码审计（工作区拓扑与历史包袱、服务端运行时与多租户/存储、Linux 沙箱/MCP/记忆与安全边界、Linux 打包运维与 CI）+ 核心 P0 缺陷逐行独立核实。所有结论均附精确源码路径与行号。

---

## 一、执行摘要与战略重判

### 1.1 定位切换带来的根本翻转

在 `2026-11-23` 的旧评审（[framework-review](2026-11-23-zen-agent-framework-review-and-optimization-roadmap.md)）中，项目因为同时背负「Windows 个人本地 coding agent」与「Linux 小团队单机节点」双重定位，陷入了严重的**能力倒挂与架构分裂**。确立「**纯 Linux 服务器小团队运行时**」后，整个优先级矩阵发生根本性反转：

1. **大量历史包袱立刻归零或可整块剥离**：
   - 无需再投入精力开发 `WindowsNative` 无 Docker 本地执行器（旧评审 C1 彻底退出历史舞台）。
   - **9 个 Cargo 成员（约 12 万行代码、占全仓 ~17%）**、**194 处 `cfg(windows)` 条件编译**、**83 个 `.ps1` 脚本**、桌面 `keyring`、ConPTY / `portable-pty`、Windows 16 MiB 栈补丁、`LocalDevSingleUser` 双模式和个人 Mobile HTTP 通道全部成为**可剪枝的历史遗产**。
2. **原本被当作「扩展模式」的 Team 运行时，现在就是产品的全部——而它存在多个致命 P0 断层**：
   - **当前主干在无飞书纯内网模式下根本无法工作**：`serve` 仍把 Team HTTP 服务器绑定死在 `feishu.login.is_some()` 上（[grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L1359-L1361)），导致刚合入的 v0.25.0 一次性配对码登录在无飞书部署中压根不监听端口。
   - **Team Web UI 每次登录必崩**：[app.js](../../bins/zen-agent-service/assets/team/app.js#L5-L99) 切到 `HttpOnly` Cookie 后删除了 `token` 变量，但 `show()` 第 99 行仍写 `if (!me || !token) return;`（`'use strict'` 下直接抛 `ReferenceError: token is not defined`）。
   - **存在真实的跨用户数据泄漏**：`profile_facts` 表无 `owner_id`，任意成员的 `USER` 级画像事实会直接注入其他所有团队成员的 LLM 上下文（[profile_store.rs](../../crates/zen-agent-adapters/src/sqlite/profile_store.rs#L155-L189)）。
   - **核心多用户/Linux 服务端能力多处断裂**：无头 Linux 服务器硬编码依赖桌面 D-Bus `keyring`（导致 Git PAT 与 MCP OAuth 必败）、Team 模式仅放行 16/209 个 gRPC RPC（≈7.7%）、ZenKB 团队知识库因路径精确比对必报 `ScopeDenied`、HTTP/SSE MCP 为全局共享单例、SQLite 单连接池 + `synchronous=FULL` 叠加全局硬编码 10 容器上限会直接卡死 5–30 人并发。

### 1.2 核心优势资产（必须保留与放大）

本次审评同时确认，`zen-agent` 已沉淀了一批在同类 Agent 运行时中非常稀缺的**企业/团队级底层资产**：

- **强隔离的 v0.23 Session 容器沙箱**：`--network=none`、`--ipc=none`、`--read-only`、`--cap-drop=ALL`、`no-new-privileges=true`、`USER 65532:65532`、清零环境变量、镜像摘要钉扎（`--pull=never`）、单会话 `/workspace` 独立绑定，且仓库传输使用独立无网容器 + DNS 钉扎 Unix Socket 代理（[session_container.rs](../../crates/zen-agent-adapters/src/sandbox/session_container.rs#L256-L290)、[docker_worker.rs](../../crates/zen-agent-adapters/src/repository_transfer/docker_worker.rs#L19-L338)）。
- **严谨的审批、防重放与审计闭环**：五维正交审批语义、`ProjectMaintainer` 禁止自批 + 防 TOCTOU 产物/提交哈希封印（`SealedToolBinding`）、SQLite 触发器强制的只追加审计表 `team_audit_events`、禁用用户原子撤权与保留最后一名管理员触发器（[team_execution.rs](../../crates/zen-agent-adapters/src/sqlite/team_execution.rs#L123-L210)、[team_schema.rs](../../crates/zen-agent-adapters/src/sqlite/team_schema.rs#L154-L187)、[team_audit.sql](../../crates/zen-agent-adapters/src/sqlite/team_audit.sql#L13-L105)）。
- **清晰的上下文与核心领域分层**：`zen-agent-domain` 零内部依赖，`zen-agent-context` / `zen-agent-runtime-query` / `zen-agent-scheduler` 拆边界干净，核心 turn loop 与断点恢复扎实。

> [!IMPORTANT]
> **一句话总判断**：`zen-agent` 已经拥有一套「平台级」的容器隔离、审批与审计骨架，却被**双定位遗产（约 12 万行个人/Windows 代码）**拖慢了迭代，同时在**服务端多用户并发、无头 Linux 运维闭环、Team Web 主界面和团队级记忆/知识/MCP 能力**上存在明显短板。**减法（剥离 Windows 与个人端）与补血（修复 P0 断层、做厚团队服务端）必须并行推进。**

---

## 二、全面缺陷评估清单（按严重度分级）

### 2.1 P0 · 阻塞上线与安全红线（必须立即修复）

| 编号 | 领域 | 缺陷描述 | 精确代码证据 | 影响 |
|---|---|---|---|---|
| **D0-1** | 服务端启动 | **无飞书纯内网模式下 Team HTTP / Web 服务永不启动**：`serve` 只有在 `config.feishu.login.is_some()` 时才绑定 `auth.listen_address`（`:8089`），导致 v0.25.0 主打的无飞书一次性配对码登录在生产启动时无法提供 `/team/`、`/auth/pairing/redeem`、`/api/v1/*` 和 `/health/*`。 | [grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L1359-L1370) | v0.25.0 核心交付完全不可用 |
| **D0-2** | Team Web | **Team Web UI 每次登录与切页必崩（`ReferenceError: token is not defined`）**：切换 `HttpOnly` Cookie 后删除了顶层 `token` 变量，但 `show()` 仍检查 `if (!me || !token) return;`（严格模式直接抛错）。现有测试只做 Rust 字符串包含断言，未在 JS 运行时执行。 | [app.js](../../bins/zen-agent-service/assets/team/app.js#L3-L5)、[app.js](../../bins/zen-agent-service/assets/team/app.js#L98-L100)、[team_web_tests.rs](../../bins/zen-agent-service/src/team_web_tests.rs#L116-L159) | Web 工作台完全白屏/踢回登录页 |
| **D0-3** | 安全/数据隔离 | **跨用户数据泄漏：`profile_facts` 缺少 `owner_id`**：每轮对话都会查询 `WHERE state='ACTIVE' AND scope='USER'`，将成员 A 的个人画像事实静默注入成员 B 的 Prompt 上下文。 | [profile_store.rs](../../crates/zen-agent-adapters/src/sqlite/profile_store.rs#L155-L189)、[prompt_context.rs](../../crates/zen-agent-app/src/app/services/prompt_context.rs#L904-L915) | 多租户隐私泄漏（安全红线） |
| **D0-4** | Linux 无头运维 | **服务端凭据硬编码依赖桌面 D-Bus Keyring**：Git 仓库 PAT 与 MCP OAuth 凭据强制使用 `KeyringProtectedSecretBackend`（Linux 上解析为 `zbus-secret-service-keyring-store`），在无桌面会话的 systemd 服务账号（`nologin`）上必然失败。 | [team_auth.rs](../../bins/zen-agent-service/src/team_auth.rs#L167-L169)、[repository.rs](../../bins/zen-agent-service/src/repository.rs#L39-L41)、[mcp_oauth_token_store.rs](../../crates/zen-agent-adapters/src/mcp_oauth_token_store.rs#L233-L235) | 无头 Linux 上 Git 集成与 OAuth MCP 不可用 |
| **D0-5** | 并发与存储 | **SQLite 单连接池 + `synchronous=FULL` 叠加读写查询风暴**：主运行库强制 `max_connections(1)` + `SqliteSynchronous::Full`（每次写入全量 fsync），彻底废掉 WAL 并发读优势；叠加文件下载每 64KiB 查 2 次库（50MiB≈1600 次查询）+ 全量缓冲进内存、会话列表 101 次 N+1 查询、`GET /workspaces` 拿 `BEGIN IMMEDIATE` 写锁、gRPC 100ms 轮询，5–30 人并发下极易触发 30s 连接池超时雪崩。 | [approval_migration.rs](../../crates/zen-agent-adapters/src/sqlite/approval_migration.rs#L662-L673)、[workspace_files.rs](../../bins/zen-agent-service/src/workspace_files.rs#L135-L164)、[team_sessions.rs](../../bins/zen-agent-service/src/team_sessions.rs#L358-L385)、[team_management.rs](../../crates/zen-agent-adapters/src/sqlite/team_management.rs#L173) | 团队并发卡顿、OOM 与 `503` 雪崩 |
| **D0-6** | 容量硬编码 | **全局容器上限硬编码为 10 且无错误映射**：`ensure!(count < 10 && own < quota, "session.container_capacity")` 写死在 SQLite 事务中，无视服务器内存/CPU 与团队人数；容器资源限制也硬编码为 `--cpus=2 --memory=4g`，无视 `service.json` 配置。 | [session_workspace.rs](../../crates/zen-agent-adapters/src/sqlite/session_workspace.rs#L156-L166)、[session_container.rs](../../crates/zen-agent-adapters/src/sandbox/session_container.rs#L273-L278) | 10+ 人团队第 11 个并发会话直接失败并报模糊 `503` |
| **D0-7** | 打包与配置缺陷 | **`channeld` systemd 单元与配置格式/端口双重冲突**：unit 文件传入 `/etc/zen-agent/channeld.json`，但源码调用 `toml::from_str`；默认健康检查端口 `127.0.0.1:8089` 与 `zen-agent-service` 的 Team HTTP 端口冲突。同时 `packaging/team/README.md` 混用 `runtime.db` 与 `runtime-v0200.sqlite3`。 | [zen-agent-channeld.service](../../packaging/team/zen-agent-channeld.service#L14)、[config.rs](../../bins/zen-agent-channeld/src/config.rs#L119-L210)、[packaging/team/README.md](../../packaging/team/README.md#L10-L121) | 按文档部署 `channeld` 启动即失败 |

---

### 2.2 P1 · 严重体验、隔离与稳定性缺陷（小团队日常可用前必须解决）

#### A. 运行时生命周期、多用户隔离与安全边界

| 编号 | 缺陷描述 | 精确代码证据 |
|---|---|---|
| **D1-1** | **Team 模式优雅停机失效 + HTTP 1 秒强杀**：`ServiceComposition::from_grpc` 在 Team 模式下提前返回，导致 `SIGTERM` 时 `drain_mobile()` 直接跳过在途 Turn 取消与排空；随后 `http_task` 仅给 **1 秒** 超时即 `task.abort()`，正在运行的 LLM 轮次、文件上传与审计导出被拦腰斩断。 | [mobile.rs](../../bins/zen-agent-service/src/mobile.rs#L158-L160)、[mobile.rs](../../bins/zen-agent-service/src/mobile.rs#L317-L331)、[grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L1455-L1463) |
| **D1-2** | **远端 HTTP / SSE MCP 为全局共享单例（凭据/会话串扰 + 跨用户队头阻塞）**：`McpHttpClient` 和 `McpSseClient` 仅按 `server_id` 索引会话且共用全局凭据池；SSE 用全局 `Mutex` 串行化所有成员工具调用（最长阻塞 120s），且**任意一个用户取消或超时都会 `stop()` 整条共享 SSE 流**，连累全队失败。 | [mcp_http.rs](../../crates/zen-agent-adapters/src/mcp_http.rs#L43-L51)、[mcp_sse.rs](../../crates/zen-agent-adapters/src/mcp_sse.rs#L74-L97)、[mcp_sse.rs](../../crates/zen-agent-adapters/src/mcp_sse.rs#L515-L520) |
| **D1-3** | **Stdio MCP 池存在跨用户耗尽 DoS + `__disconnect` 协议不匹配**：全局上限 80 个连接从不后台驱逐已超时/停机条目，累计 80 个会话后全队永报 `mcp.stdio.capacity`；断开时客户端等待 `Frame::Exit`，而 `sandbox-init` 收到 `Frame::Terminate` 后直接退出不发该帧，导致每次断开误触发强制停止整个 Session 容器。 | [session_mcp.rs](../../crates/zen-agent-app/src/app/services/tool/container_dispatcher/session_mcp.rs#L315-L325)、[stdio.rs](../../crates/zen-agent-adapters/src/sandbox/session_container/stdio.rs#L162-L176)、[sandbox-init/src/lib.rs](../../bins/zen-agent-sandbox-init/src/lib.rs#L642-L648) |
| **D1-4** | **容器生命周期泄漏与后台残留进程**：`DockerSessionContainers` 只 `docker stop` 从不 `docker rm`，已停止的 `zen-session-*` 容器永久堆积；`session_worker` 仅在超时/超限时杀进程组，命令若以 `nohup ... &` 返回 0，后台孤儿进程会在常驻容器内持续吞噬 256 PID / 4 GiB 内存直至 30 分钟空闲停机。 | [session_container.rs](../../crates/zen-agent-adapters/src/sandbox/session_container.rs#L358-L370)、[session_worker.rs](../../crates/zen-agent-adapters/src/bin/session_worker.rs#L76-L98) |
| **D1-5** | **全员容器共享宿主 GID `65532` + 控制面直连 `/run/docker.sock`**：所有成员工作区均以 `0770/0660` 属组 `65532` 存放，一旦出现内核/容器逃逸即可读写全队工作区；控制面既解析外部不可信 HTTP/MCP 响应，又拥有宿主机 `docker` 组等价 root 权限（无 Docker Socket Proxy 或 Rootless/Kata 隔离）。 | [session.rs](../../crates/zen-agent-app/src/workspace/session.rs#L846-L863)、[packaging/team/README.md](../../packaging/team/README.md#L101) |
| **D1-6** | **认证与对话接口零限流**：未认证的 `/auth/pairing/redeem`、`/auth/device/start`、`/auth/device/poll` 和 `/api/v1/sessions/:id/prompts` 均无 IP/账号速率限制；`nginx-team.conf.template` 同样未配置 `limit_req_zone`，且将 `/health/*` 直接暴露到公网/外层入口。 | [team_auth.rs](../../bins/zen-agent-service/src/team_auth.rs#L639-L688)、[nginx-team.conf.template](../../packaging/team/nginx-team.conf.template#L35-L47) |
| **D1-7** | **全局唯一可变模型实例 + 失败调用永久扣减每日配额**：`SwitchableChatModel` 是进程级单例，管理员切模型会瞬间改变全队在途请求；`TeamBudgetChatModel::admit` 在发请求前即写入 `NEEDS_REVIEW`，若 LLM 返回 429/5xx/超时或不返回 `usage`，按「1 字节 ≈ 1 Token」高估（虚高 3–4 倍）的预占额度会锁死到次日 UTC 0 点。 | [chat_model.rs](../../bins/zen-agent-service/src/grpc/chat_model.rs#L23-L27)、[team_tokens.rs](../../crates/zen-agent-app/src/team_tokens.rs#L110-L145)、[sqlite/team_tokens.rs](../../crates/zen-agent-adapters/src/sqlite/team_tokens.rs#L105) |

#### B. 团队核心 Agent 能力断层（从「附加模式」变为「唯一主线」后暴露的缺口）

| 编号 | 缺陷描述 | 精确代码证据 |
|---|---|---|
| **D1-8** | **Team 模式能力面极窄（仅 16/209 RPC ≈ 7.7%），记忆/知识/历史/调度在团队下大面积失灵**：<br>① **ZenKB 团队知识库必失败**：`validate_scope` 要求精确等于顶层 `workspace_root`，但 Team 会话传入 per-session 子目录，导致 100% 返回 `ScopeDenied`；<br>② **跨会话历史检索全拒绝**：`history_search.rs` 硬要求 `ingress_authority_restriction='local_capable'`，排除所有 Team 会话；<br>③ **记忆沉淀与工作记忆归属错乱**：`admit_deposition_tx` / `commit_memory_archivist_page` 仍硬编码写入 `owner_id = local_single_user()`，Team 成员自动沉淀的记忆自己查不到；<br>④ **调度与 Stewardship 无 `owner_id`/`project_id`**：无法做团队成员隔离，且 `claim_due_background_jobs` 会反复空转已禁用用户的作业。 | [zenkb/mod.rs](../../crates/zen-agent-adapters/src/knowledge/zenkb/mod.rs#L88-L91)、[history_search.rs](../../crates/zen-agent-adapters/src/sqlite/history_search.rs#L88-L212)、[memory_store.rs](../../crates/zen-agent-adapters/src/sqlite/memory_store.rs#L2496-L2683)、[stewardship_store.rs](../../crates/zen-agent-adapters/src/sqlite/stewardship_store.rs#L34-L140)、[team_auth.rs](../../bins/zen-agent-service/src/team_auth.rs#L457-L480) |
| **D1-9** | **Team Web 作为唯一主入口，体验停留在「原型验证」级**：<br>• 无 SSE/WebSocket 实时流式输出，`submit_prompt` 同步阻塞 HTTP 最长 120s，靠 2.5s 轮询整树 `replaceChildren()` 破坏选区与滚动；<br>• 无「取消当前任务/打断输出」HTTP 接口与按钮；<br>• 无 Markdown / 代码高亮 / 折叠工具调用卡片 / 会话侧边栏 / 拖拽上传；<br>• 忽略后端 JSON 错误码（如配额满/容器满），统一映射为模糊提示；<br>• `team_web_tests.rs` 强加 **500 行 JS 硬上限**（当前 489 行），人为锁死了前端演进空间；<br>• `/` 与 `/team` 无重定向，直接返回 401/403；`auth.public_origin` 在配置校验允许 `http://127.0.0.1` 但 `TeamIngress::new` 运行时拒绝；<br>• 会话创建在冻结输入后才检查容器槽位，满载时留下无主准备记录且不可幂等重试。 | [team_sessions.rs](../../bins/zen-agent-service/src/team_sessions.rs#L28-L45)、[team_sessions.rs](../../bins/zen-agent-service/src/team_sessions.rs#L418-L501)、[team_web_tests.rs](../../bins/zen-agent-service/src/team_web_tests.rs#L119-L122)、[team_web.rs](../../bins/zen-agent-service/src/team_web.rs#L9-L17)、[workspace_files.rs](../../bins/zen-agent-service/src/workspace_files.rs#L120-L121) |
| **D1-10** | **核心 Agent 执行力短板**：委托子任务（`Queued`）有治理图无执行消费者；同轮多工具调用严格串行（`for tool_call in tool_calls` 逐个 await）；无 Plan Mode；Hook 仅 `InspectOnly` 不可阻断；策略配置存在暗坑（`service.json` 的 `approval.risk_rules` 在 Team 模式下被静默忽略，`workspace.publish_document` 维护者审批默认被注释掉）。 | [model_tool_call.rs](../../crates/zen-agent-app/src/app/services/model_tool_call.rs#L157)、[toml_risk_policy.rs](../../crates/zen-agent-adapters/src/policy/toml_risk_policy.rs#L56-L84)、[team-risk-policy.toml](../../packaging/policies/team-risk-policy.toml#L13-L15) |

#### C. Linux 服务端可观测性、数据运维与 CI 门禁

| 编号 | 缺陷描述 | 精确代码证据 |
|---|---|---|
| **D1-11** | **可观测性几乎为零**：`RUST_LOG` 被硬编码 `.with_env_filter("info")` 彻底忽略；未编译 `tracing-subscriber/json` 结构化日志；无 `/metrics` Prometheus 指标与 OpenTelemetry；`/health/ready` 仅读启动时写死的静态 `bool`，不探测 SQLite 连通性或磁盘状态；无按月/按模型/按项目的费用统计报表。 | [main.rs](../../bins/zen-agent-service/src/main.rs#L194)、[Cargo.toml](../../Cargo.toml#L82)、[team_auth.rs](../../bins/zen-agent-service/src/team_auth.rs#L372-L392) |
| **D1-12** | **长跑服务器数据生命周期与灾备缺失**：软删除文件/Blob 的 30 天回收**仅在进程启动时执行一次**（长跑不重启永不释放磁盘）；绑仓 Session 永不自动清理；事件表/审计表/过期令牌无归档轮转与 `WAL TRUNCATE`；无 `db backup` / `db restore` 子命令，灾备靠人工复制 38 行未演练 SQL；无统一 SQLite `user_version` 迁移账本与升级前自动备份。 | [workspace_files.rs](../../crates/zen-agent-adapters/src/sqlite/workspace_files.rs#L221-L233)、[session.rs](../../crates/zen-agent-app/src/workspace/session.rs#L583-L599)、[m3-governance-runbook.md](../plans/v0.23.0/m3-governance-runbook.md#L138-L202) |
| **D1-13** | **systemd / Dockerfile / 发布流水线未达到 Linux 生产交付标准**：两个 `.service` 单元零 systemd 沙箱指令（缺 `NoNewPrivileges`、`ProtectSystem=strict`、`MemoryMax`、`LimitNOFILE` 等）；Service Dockerfile 漏了 `chown 10001:10001 /data/zen` 与 `HEALTHCHECK`，无 `docker-compose.yml`；CI 仅跑 10 个 smoke test（**`zen-agent-service` 测试运行数为 0**），`.cargo/config.toml` 全局锁死 `jobs = 1`；`service-image.yml` 构建完镜像直接丢弃，无任何可下载 Release 产物。 | [zen-agent-team.service](../../packaging/team/zen-agent-team.service#L1-L21)、[Dockerfile](../../packaging/service/Dockerfile#L31-L39)、[ci.yml](../../.github/workflows/ci.yml)、[.cargo/config.toml](../../.cargo/config.toml#L1-L13) |

---

### 2.3 P2 · 结构债务、扩展性与性能瓶颈

1. **团队规模化下的语义检索性能炸弹**：实测 1 万条记忆热查询 p95 已达 `1,227 ms`（暴力全扫，见 [2026-11-23 复审](2026-11-23-zen-agent-framework-review-and-optimization-roadmap.md#L250)），`vector_gate` 仍在 Rust 侧扫描 10,000 条事件。20 人团队累计半年记忆量级下，暴力扫描必成秒级甚至十秒级瓶颈；同时默认开启 `local-embeddings` 将 `ort` + `tokenizers` + `onig` C 依赖编进每个服务二进制。
2. **工作区单体与架构摩擦**：`zen-agent-app` 达 **145k 行 src**；装配存在 `StorageRepos → RuntimeDependencyHandles → *ServiceDeps` 三重手工同步；`ports` 有 72/134 个单实现 SQLite 微 trait；`crates/*` 反向依赖 `bins/zen-agent-sandbox-init`；`runtime_architecture_smoke.rs` 仍保留约 1 万行源码文本断言；`domain` 仍零 `thiserror` 且混入 161 处 `anyhow`。
3. **双套 Docker 沙箱并存与启动冗余**：Team 模式已启用 v0.23 `DockerSessionContainers`，但 [grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L890-L897) 仍并行初始化 v0.20 `DockerSandboxRuntime`（使用同一配置但入口点完全不同）。
4. **遗留配置与安全细节**：`service/config.rs` ~2,400 行 + `local_profile.rs` 1,629 行过度扁平化；`feishu_callback.rs` 在启用 `encrypt_key` 但缺失 `app_id`/`tenant_key` 时仍未 fail-closed 且签名比对非常量时间（若保留飞书接入需顺手修复）；`zen-agent-channeld` 用全局 `Mutex` 串行转发飞书回调易触 3 秒超时；`packaging/sandbox/v0.20.0/zen-shell-linux-amd64` 将 691 KiB 预编译 ELF 直接提交进 Git；`rust-toolchain.toml` 写 `stable` 与 Dockerfile `1.98.0` / `1.91.1` 版本割裂；`tokio/test-util` 泄漏到生产 workspace features。
5. **治理与接入能力补全**：无法通过 HTTP/CLI 升降级现有成员 `org_role`、禁用/归档项目、查看/吊销单个活跃设备会话；渠道仅飞书（邮件通道为不可用空壳，缺企微/钉钉/Slack/通用 Webhook）；LLM Provider 仍较窄且 `taiyi-llm` 为私有 Git 依赖。

---

## 三、工作区减法清单：精准剥离 Windows 与个人本地包袱

在「纯 Linux 小团队服务器」定位下，全仓 23 个 Cargo 成员（约 69.8 万行代码）可做一次果断的瘦身：

```mermaid
flowchart LR
  subgraph Keep["保留并强化（核心服务端 10 包）"]
    SVC["zen-agent-service (Team HTTP/Web + gRPC + Ops CLI)"]
    APP["zen-agent-app (逐步拆分 team / skills)"]
    ADP["zen-agent-adapters (剥离 122 处 Win32 & keyring)"]
    DOM["zen-agent-domain / ports / core (重命名 server-config)"]
    SUB["context / runtime-query / scheduler / llm-bridge"]
    SBX["sandbox-protocol + sandbox-init (lib 抽至 crates/)"]
    DOC["zen-agent-document-worker (容器内 PDF 渲染)"]
  end

  subgraph Prune["归档 / 移出主线（个人与桌面遗产 9 包，~12 万行）"]
    TUI["zen-agent-tui + zen-agent-tui-app (32.6kL)"]
    CLI["zen-agent-cli (34.5kL, 193/209 RPC 在 Team 不可用)"]
    ACP["zen-agent-acp (16.9kL, 本地 IDE 桥接)"]
    CLT["zen-agent-client + presentation (28.8kL)"]
    HTTP["zen-agent-http (3.5kL, 个人单用户 Mobile 路由)"]
    CH["zen-agent-channeld + channel-composition (按飞书取舍)"]
  end

  SVC --> APP --> ADP --> DOM
  APP --> SUB
  ADP --> SBX
```

### 3.1 建议剥离 / 重塑对照表

| 类别 | 目标对象 | 当前体量 | 处理建议 |
|---|---|---|---|
| **直接移除/归档** | `bins/zen-agent-tui`、`crates/zen-agent-tui-app`、`crates/zen-agent-presentation`、`bins/zen-agent-acp` | ~55,400 行（src+tests）+ `ratatui`/`crossterm`/`syntect`/`pulldown-cmark`/`portable-pty`/`agent-client-protocol` | 100% 面向个人本地终端/IDE，服务端零消费，直接移出 workspace 并清理重型依赖。 |
| **移除或收敛** | `bins/zen-agent-cli`、`crates/zen-agent-client` | ~57,600 行 | 个人 209-RPC 控制客户端在 Team 模式 92% 报错；宿主机运维命令已内置于 `zen-agent-service`（`team-admin`/`check-team-deployment`）。如团队成员需远程 CLI，未来用轻量 HTTP 客户端（基于配对码 + `/api/v1/*`）替代 209-RPC gRPC SDK。 |
| **重定向替换** | `crates/zen-agent-http` + `bins/zen-agent-service/src/mobile.rs` | ~4,000 行 | 现为「个人单用户 OIDC Mobile」专用，在 Team 模式恒禁用。保留 `validate_request_headers`，删除个人 Mobile 路由，**将 `zen-agent-http` 改造为统一的 Team HTTP（Web + 未来团队移动端）API crate**。 |
| **模式统一** | `AuthMode::LocalDevSingleUser`、`ApprovalSubjectRole::LocalSingleUser`、`StaticPersonalPolicyEvaluator`、`PersonalBudgetLimit`、`.zen-agent` 本地目录假设 | 贯穿 `core`/`domain`/`app`/`service` | 删除个人单用户分支，默认且唯一运行时模式为 **Team Server**（开发/测试通过 `team_enforced` + 本地单人种子管理员运行，消除双轨行为分叉）。 |
| **清除 Windows 遗产** | 194 处 `cfg(windows)`、`windows-sys`、`cmd.exe`、16 MiB 线程栈与 `stack-probe`、`BackendKind::WindowsNative`、83 个 `.ps1`/`.cs` 脚本、`zen-shell-linux-amd64` 提交二进制 | 覆盖 6 个包 + 70% 的 `scripts/` | 仅保留跨平台安全文件名校验（如拒绝控制字符/路径穿越），其余 Win32/PowerShell/ConPTY 全部清理；`scripts/` 收敛为少量 Linux Bash/Python 运维脚本。 |
| **按需决策** | `bins/zen-agent-channeld` + `zen-agent-channel-composition` | ~4,450 行 | v0.25 已解耦飞书强依赖，且邮件通道无实现。若小团队不需要飞书回调可一并归档；若保留飞书，**建议将轻量 Webhook 接收直接并入 `zen-agent-service`（或修好 TOML/端口/Mutex 并发并移除未实现的 email 模块）**，减少一个独立部署进程。 |

> **预期减法收益**：Cargo workspace 成员从 **23 个降至 13–14 个**，代码库瘦身 **~12 万行（~17%）**，剥离 ~10 个重型终端/桌面/Win32 依赖，显著降低编译时间、CI 负担与架构认知复杂度。

---

## 四、面向 Linux 小团队服务器的新演进路线

原则：**先止血让 v0.25 真实可跑、可测、无泄漏 → 再做大减法清掉历史包袱 → 再补齐 5–30 人并发、团队核心能力与现代 Web 工作台 → 最后完成生产运维自动化与架构收口。**

### Phase 0：紧急止血与真实可运行基线（1–2 周）

**目标**：修复所有 P0 阻断项，让「无飞书纯内网 Linux 单机 + Docker + Nginx + 配对码登录 Team Web」真正端到端跑通，并纳入 CI 自动守门。

1. **打通无飞书 Team HTTP 与 Web UI（D0-1, D0-2, D1-9 部分）**：
   - 修改 [grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L1359-L1361)：只要 `team_enforced()` 为真即绑定 `auth.listen_address`，不再要求 `feishu.login.is_some()`。
   - 修复 [app.js](../../bins/zen-agent-service/assets/team/app.js#L99)（删除 `!token` 引用），统一 `TeamIngress::new` 与 `validate_public_origin` 的 loopback HTTP 开发规则，增加 `/` 和 `/team` 到 `/team/` 的重定向。
   - 移除 `team_web_tests.rs` 对 `app.js` 的 500 行人工限制，增加真实 JS/无头浏览器烟雾测试（登录 → 建会话 → 发消息 → 审批 → 退出）。
2. **封堵跨用户隐私泄漏（D0-3）**：
   - 为 `profile_facts` 增加 `owner_id` 列与迁移，彻底按 `owner_id` 隔离 `list_active_profile_facts_for_context`；新增跨用户 A/B 回归测试。
3. **解决无头 Linux 凭据阻塞（D0-4）**：
   - 新增 Linux 服务端 `ProtectedSecretBackend`（基于 systemd `CREDENTIALS_DIRECTORY` 或 `0600` 宿主 KEK 加密文件库），默认替换 `KeyringProtectedSecretBackend`，使 Git PAT / MCP OAuth 在 `nologin` systemd 节点可用。
4. **修复运维与 CI 盲区（D0-7, D1-11, D1-13 部分）**：
   - 修复 `zen-agent-service` / `channeld` 的 `RUST_LOG`（改用 `EnvFilter::try_from_default_env()`）并开启 `tracing-subscriber/json`；修复 `channeld.service` 的 TOML 路径与端口冲突（或直接决策并入/归档）。
   - 修复 `packaging/service/Dockerfile` 的 `chown 10001:10001 /data/zen` 与 `HEALTHCHECK`；同步 `packaging/team/` 模板为无飞书 `public_origin` 默认配置与统一的 `runtime-v0200.sqlite3` 路径。
   - 将 `zen-agent-service` 的 Team 集成测试（`team_auth`、`team_web` 等）与 `packaging/team/tests/` 纳入 `.github/workflows/ci.yml`，移除 `.cargo/config.toml` 的全局 `jobs = 1` 限速并加上 Cargo 缓存。

**退出门禁**：在一台干净 Linux 节点上，执行无飞书配置 → `check-team-deployment` 通过 → `team-admin` 发配对码 → 浏览器真实完成「登录 → 上传文件 → 发起对话 → 审批执行 → 下载产物」，并验证成员 B 无法看到成员 A 的工作区、产物与 `profile_facts`。

---

### Phase 1：战略瘦身——切除个人桌面与 Windows 遗产（2 周）

**目标**：把代码库和心智模型彻底统一到「Linux Team Server」，消除双模式维护税。

1. **剥离 Class C 包**：归档/移出 `tui`、`tui-app`、`presentation`、`acp`、`cli`、`client`（及个人 `zen-agent-http` 路由与 `mobile.rs`），清理对应依赖；将 `zen-agent-sandbox-init` 的共享库抽至 `crates/` 修复反向依赖（F7）。
2. **统一唯一服务端模式**：移除 `LocalDevSingleUser`、`StaticPersonalPolicyEvaluator`、`PersonalBudgetLimit`、`.zen-agent` 工作目录默认布局与个人 Mobile OIDC；重构 `zen-agent-core` 为清晰的 `zen-agent-config`（面向 FHS 目录 `/etc/zen-agent`、`/var/lib/zen-agent`）。
3. **清理 Windows 与 v0.20 冗余**：移除 194 处 `cfg(windows)`、`windows-sys`、16 MiB Windows 栈补丁、`WindowsNative` 枚举与 83 个 `.ps1` 脚本；清理 Team 模式下未使用的 v0.20 `DockerSandboxRuntime` 并行启动（[grpc.rs](../../bins/zen-agent-service/src/grpc.rs#L890-L897)）；将 `zen-shell-linux-amd64` 改为镜像构建期源码编译。
4. **大幅瘦身 gRPC 协议面**：既然不再服务 209-RPC 本地 CLI/TUI/ACP，将未使用的旧 gRPC Service/RPC 归档，控制面全面收口到统一 **Team HTTP API**（供 Team Web、未来小团队手机 App 和轻量 `zenctl` 共用）。

**退出门禁**：工作区成员 ≤14 个，全量 Linux `cargo test` 编译与运行时间显著下降（给出前后实测对照），`cfg(windows)` 与 `LocalDevSingleUser` 清零。

---

### Phase 2：小团队并发、稳定性与核心产品力重构（3–5 周）

**目标**：让 5–30 人团队在同一台 Linux 服务器上**流畅、安全、可控地日常工作**。

1. **突破 SQLite 并发与容量瓶颈（D0-5, D0-6, D1-1）**：
   - **读写分离连接池**：主库拆为 `1 writer` + `4–8 read-only` WAL 连接池，并将 `synchronous` 调整为 `NORMAL`（WAL 下业界标准，兼顾持久性与吞吐）。
   - **消除查询与内存风暴**：流式文件下载改为边读边写 + 令牌 TTL/撤销广播（替代每 64KiB 查库 + 100MiB 整包进内存）；`list_sessions` 合并为单条 JOIN/聚合查询；`GET /workspaces` 去掉无谓的 `BEGIN IMMEDIATE` 写锁；用进程内 `tokio::sync::broadcast` 事件总线取代 100ms SQLite 轮询。
   - **可配置容量与幂等准入**：`session_workspace.rs` 的容器全局上限与 `session_container.rs` 的 CPU/内存/PID 限制改为读取 `service.json` 配置；容量满时在冻结输入前校验并返回明确可重试 `429/503` 错误码（不留孤儿准备记录）。
   - **修复 Team 优雅停机**：`SIGTERM` 时广播取消在途 Turn、排空 HTTP/工具执行门禁（优雅窗口 20–30s，而非 1s），启动时将残留 `EXECUTING` 任务收敛为可核对状态。
2. **修复多用户隔离与沙箱/MCP 漏洞（D1-2, D1-3, D1-4, D1-5, D1-6）**：
   - **容器卫生与隔离加固**：空闲/清理时调用 `docker rm -f`；`session_worker` 退出前无条件清扫子进程组（`PR_SET_CHILD_SUBREAPER` + `-pgid` 强杀，复用 `sandbox-init` 的 `quiesce_workload_tree` 语义）；评估接入轻量 Docker Socket Proxy 或 Rootless Docker 降低控制面提权面。
   - **重做 MCP 多用户生命周期**：Stdio MCP 池纳入后台周期驱逐并修复 `Frame::Exit` 关闭握手；HTTP/SSE MCP 按 `(user_id/session_id, server_id)` 隔离会话状态与取消生命周期，去掉 SSE 全局 `Mutex` 与跨用户误杀，并补齐出站私网/Link-Local/CGNAT IP 黑名单与 DNS 钉扎。
   - **认证与对话限流**：在 Axum 中间件与 Nginx 模板双层加上 `/auth/*` 和 `/api/v1/sessions/*/prompts` 的令牌桶限流。
3. **打通团队级 Agent 核心能力（D1-7, D1-8, D1-10）**：
   - **团队知识库与记忆闭环**：修复 `ZenKbKnowledgeRetriever::validate_scope` 支持 `session_root.starts_with(workspace_root)`；修复 `history_search.rs` 允许同 `owner_id` 的 Team 会话检索；修复自动记忆沉淀/工作记忆写入真实 `session.owner_id`；补齐 **Project 级共享记忆/知识源** 管理接口；将团队记忆向量检索改为按 `owner_id` 分区增量索引或下推过滤，化解万条级秒级延迟。
   - **多模型路由与准确计费**：将 `SwitchableChatModel` 改造为支持按项目/会话选择模型 Profile（不互相污染），补齐准确 Token 估算 + LLM 错误自动释放预占配额 + 按日/月/成员/项目的费用报表。
   - **执行力升级**：只读工具调用并行化；为审批通过的 `Queued` 委托子任务补上受控执行消费者；开放 HTTP/Web 端「取消在途 Turn」接口；修正 `team-risk-policy.toml` 默认启用 `workspace.publish_document` 维护者审批并清理 `service.json` 中被忽略的 `approval.risk_rules`。
4. **升级 Team Web 工作台（D1-9）**：
   - 新增 `GET /api/v1/sessions/:id/events` **SSE 实时流式推送** 与 `POST /api/v1/sessions/:id/cancel` 取消接口，彻底替换 120s 阻塞请求与 2.5s 全量轮询。
   - 升级为现代化轻量前端（如 Vite + Preact/Svelte 构建后内嵌编译进单二进制）：支持流式 Markdown/代码高亮、可折叠工具调用与审批内联卡片、侧边栏工作区/会话切换与分页、拖拽上传与预览、透传后端真实错误码；管理后台补齐角色升降级、设备令牌查看与单设备吊销、模型状态切换、系统/容器健康面板与任务监控。

---

### Phase 3：生产级 Linux 运维自动化与架构收口（持续演进）

**目标**：实现「单条命令安装、可监控、可自动备份恢复、可平滑升级」的小团队自托管交付体验。

1. **完善 Linux 运维与交付（D1-11, D1-12, D1-13）**：
   - **可观测性**：暴露仅监听 loopback 的 `/metrics`（Prometheus：活跃容器数、SQLite 连接池等待/WAL 大小、HTTP/LLM 延迟与错误率、按成员/模型 Token 消耗）；`/health/ready` 改为真实探活 SQLite `SELECT 1` 与磁盘余量；审计日志支持 JSONL/Syslog 实时外发。
   - **内建灾备与生命周期**：新增 `zen-agent-service db backup`（`VACUUM INTO` + `integrity_check` + 校验和清单）与 `db restore --quarantine`；将软删除文件/Blob 30 天回收迁入后台定时任务；支持绑仓会话和过期令牌的策略化清理及定期 `PRAGMA wal_checkpoint(TRUNCATE)`；建立统一的 SQLite `user_version` 迁移账本与升级前自动快照。
   - **一键部署与真发布流水线**：加固 systemd 单元（`NoNewPrivileges`、`ProtectSystem=strict`、`ReadWritePaths`、`MemoryMax`、`LimitNOFILE`、`TasksMax`）；提供标准 `docker-compose.yml` + `Caddyfile`（零配置 HTTPS）+ 修正后的 `nginx-team.conf.template`；统一 `rust-toolchain.toml` 与 Dockerfile Rust 版本；将 `service-image.yml` 升级为完整 Release 流水线，自动发布 GHCR 多架构镜像（含 session-worker 镜像）与 GitHub Release Linux `.tar.gz`/`.deb` + SHA-256。
   - **增强 `doctor` 统一自检**：合并 `check-team-deployment` 与 `check-team-open-gate`，补上 `risk-policy.toml`、LLM API Key、凭据后端和反代/TLS 体检。
2. **按收益驱动的架构收口（P2 结构债）**：
   - 将 `zen-agent-app` 中的团队域进一步拆出 `zen-agent-team`，消除 `StorageRepos → RuntimeDependencyHandles → *ServiceDeps` 三重装配表示；
   - 按消费者能力聚合 `ports` 中 72 个单实现 SQLite 微 trait；
   - 用行为契约测试替换 `runtime_architecture_smoke.rs` 中的万行源码字符串断言；
   - 在 `domain`/`ports` 引入 `thiserror` 规范领域错误，并将 `local-embeddings` 改为可选 feature（非默认编入服务二进制）。

---

## 五、云端服务器部署适配评估

重新定位为 Linux 小团队运行时后，项目**非常适合部署到单台云端 Linux 服务器（ECS / CVM / EC2 / VPS）**，但**当前不适合直接部署为多副本 Kubernetes / Serverless 云原生形态**。

### 5.1 两种云端形态对比

| 云端形态 | 可行性 | 关键依据 |
|---|---|---|
| **单台云端 Linux VM（推荐）**<br>4C8G–8C16G Ubuntu 24.04 + 独立数据云盘 | **完全可行**（修复 Phase 0 后即可上线） | 云主机天然支持挂载独立数据盘给 `/var/lib/zen-agent/workspaces`（满足 [team_deployment.rs](../../bins/zen-agent-service/src/team_deployment.rs#L149-L189) 的独立磁盘隔离校验）、便于通过 Nginx/Caddy + Let's Encrypt 启用正规 HTTPS 证书，且易用云盘快照与安全组。 |
| **K8s / Serverless 多副本** | **当前不支持** | 强耦合 SQLite 本地文件 + OS `flock` 单进程锁（[mobile.rs](../../bins/zen-agent-service/src/mobile.rs#L35-L51)）、宿主机 `/run/docker.sock` 与本地目录 bind mount，以及进程内状态（`SessionMcpPool`、临时 CSRF HMAC 密钥等）。对 5–30 人团队不建议过早分布式化。 |

### 5.2 公网云主机相较纯内网的新增加固项

1. **接入层优先私有隧道，公网暴露必须限流与隐匿探针**：优先通过 Tailscale / WireGuard / 企业 VPN / 办公 IP 白名单访问 443；若直接公网访问，必须在 Nginx 与 Axum 层为 `/auth/pairing/redeem`、`/auth/device/*` 和对话接口配置限流，并禁止公网访问 `/health/*` 与 `/metrics`。
2. **云元数据服务（IMDS）出站防护**：Session 容器内已通过 `--network=none` 隔离，但宿主机 `zen-agent-service` 的出站 HTTP/SSE MCP 客户端目前缺少私网/Link-Local（`169.254.169.254`）/CGNAT（阿里云 `100.100.100.200`）IP 黑名单与 DNS 钉扎（对比 Web 检索 [web/config.rs](../../crates/zen-agent-adapters/src/web/config.rs#L124) 与 ZenKB [zenkb/config.rs](../../crates/zen-agent-adapters/src/knowledge/zenkb/config.rs#L154) 已有防护）。云主机侧应强制开启 IMDSv2 / 禁用非必要实例角色，并在 Phase 2 补齐 MCP 出站 IP 校验。
3. **无头凭据与双盘灾备**：云端 Linux VM 100% 为无头环境，必须先完成 D0-4（脱离桌面 D-Bus Keyring）；数据存储建议拆分为运行库盘与独立工作区云盘，配合定时 `VACUUM INTO` 同步对象存储（OSS/S3）与每日快照。

---

## 六、关键决策点（供团队拍板）

在启动 Phase 0 之前，建议明确以下 4 个方向性决策：

1. **关于 `zen-agent-channeld` 与飞书接入**：小团队现阶段是否仍需要飞书回调/审批卡片？如果不需要，直接归档 `channeld`；如果需要，建议**合并进 `zen-agent-service` 单进程运维**（并删掉未实现的邮件轮询），减少一套独立守护进程与配置文件。
2. **关于 Team Web 技术栈**：现在明确是小团队主入口，是否同意取消 `app.js ≤ 500 行` 限制，引入极简现代前端栈（如 Preact/Vue/Svelte + Vite 构建后内嵌单二进制）以支持 SSE 流式 Markdown、工具卡片与完整管理后台？
3. **关于 `zen-agent-cli`**：个人 CLI 退出后，团队成员是否只需要 **Web +（未来）手机 App**、宿主机管理员使用 `zen-agent-service team-admin / doctor / db`，还是希望保留一个极简 HTTP 远程 `zenctl`？
4. **关于多用户沙箱安全级别**：5–30 人小团队首发节点，是否先落「修复 `docker rm` + 进程组清扫 + 可配额上限 + 封堵 `profile_facts` 泄漏」，再视云端/安全等级评估 Docker Socket Proxy / Rootless Docker / 每用户 UID 映射？
