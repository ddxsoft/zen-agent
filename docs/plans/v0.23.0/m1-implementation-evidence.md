# v0.23.0 M1 实施证据

本记录区分已验证实现与后续任务，不代表 M1 已整体完成。

## 验证记录索引（提交、日期、命令）

日期为实施日期，提交与提交日期以 `git log` 为准。除特别注明外，命令在 E 盘 `.dsh-target`、`TEMP/TMP=.dsh-tmp`、`CARGO_PROFILE_DEV_DEBUG=0`、`CARGO_PROFILE_TEST_DEBUG=0`、`CARGO_INCREMENTAL=0` 的低资源环境执行；服务目标带 `--no-default-features`（关闭与本项无关的本地 embedding）。

| 任务 | 提交 | 提交日期 | 主要命令 | 实际结果 |
| :--- | :--- | :--- | :--- | :--- |
| T1.1 | `be743799` | 2026-11-12 | `cargo test -p zen-agent-adapters --test team_identity_store` | 4 passed |
| T1.2 | `097f8002` | 2026-11-12 | `cargo test -p zen-agent-app --test team_workspace_runtime`；`--test sqlite_session_store_smoke` | 5 passed；另 7 个身份/Session 存储用例 |
| T2.1 | `bfbe5573` | 2026-11-12 | `cargo test -p zen-agent-app --test team_identity_mapping`；service 参数解析单测 | 3 passed；1 passed |
| T2.2 | `d5536f92` | 2026-11-12 | app `team_im_conversation`；channeld `channeld_config_smoke`；service `feishu_callback_http_smoke` | 3 / 16 / 6 passed |
| T3.1 | `c15ebcf2`（修复 `b616dea5`） | 2026-11-12 | adapters `feishu_identity`；service `team_auth` | 协议 1 passed；集中用例 4 passed |
| T3.2 | `d038aa22`（修复 `54209261`） | 2026-11-12 | client `team_auth_client`；cli 解析；tui `v0203_recovery`；`cargo check -p zen-agent-acp -p zen-agent-tui` | 1 / 1 / 1 passed；check exit 0 |
| T4.1 | `93b8038c` | 2026-11-12 | app `team_resource_authorization`；service `team_auth` | 1 passed；5 passed |
| T4.2 | `2b939e0a` | 2026-11-13 | app `team_retrieval_authorization`；app `v0223_history_tools` 定向 | 1 passed；1 passed |
| T4.3 | `e1331373` | 2026-11-13 | app `team_approval_authorization`；adapters `policy_tool_approval_atomicity` 定向 | 1 passed；1 passed |
| T5 | `d0e09884` | 2026-11-13 | adapters `team_open_gate`；service `team_auth` 定向；`cargo check --workspace --all-targets --no-default-features --keep-going -q -j1` | 1 passed；1 passed；exit 0 |

## T1.1（已有提交）

- 实现：`be743799`；验收记录：`251c437b`。
- 团队模型、基础存储、离线 team-admin；原记录为 4 个身份存储测试通过。

## T1.2（本次）

- 新增 WorkspaceService，供后续认证组合调用；普通 HTTP/gRPC 登录及团队模式挂载仍由 T3 实现，本次不提前开放团队入口。
- 默认 Workspace 使用唯一索引和 INSERT ON CONFLICT 原子处理首次并发；读取 Workspace 的端口与 SQL 同时要求 owner。
- SessionRecord 持久保存非空 owner、workspace、可空项目和仓库预留快照；SQLite 条件 UPDATE 拒绝改变归属/快照。
- 团队 Session 按服务端分配的 owner/workspace/session 路径隔离；禁止绝对路径、父目录跳转及存储祖先链接，保留当前 ingress 限制。
- 既有构造点机械补齐字段；共用 UserId::local_single_user() 显式标识现有本地单用户身份。不将该身份用于旧数据认领或远程认证。
- 旧库存在无归属 Session 时以 team.migration_required 停止普通装配；不会自动给管理员或本地用户。维护态登录/人工确认与真实迁移留在 T5。

### 实际验证

编译环境：CARGO_TARGET_DIR=.dsh-target，TEMP/TMP=.dsh-tmp（均在 E 盘），CARGO_PROFILE_DEV_DEBUG=0，CARGO_PROFILE_TEST_DEBUG=0，CARGO_INCREMENTAL=0。默认调试符号配置曾因 rustc 内存分配失败退出，改为低资源配置后执行下列验证。

| 命令 | 实际结果 |
| :--- | :--- |
| cargo test -p zen-agent-app --test team_workspace_runtime -q | 5 passed；并发幂等、无项目会话、owner/目录拒绝、归属不可变、成员变更、未知归属迁移拒绝 |
| cargo test -p zen-agent-adapters --test team_identity_store --test sqlite_session_store_smoke -q | 7 passed（4 身份存储 + 3 Session 存储）；包括重开库、路径回填及列表/筛选 |
| cargo check --workspace --all-targets -q | exit 0；公共 SessionRecord 字段变更已通过所有工作区目标编译检查，存在既有告警 |

红灯证据：实现前定向目标因缺少 zen_agent_app::workspace 无法编译；新增 API/字段后，同一目标 5 个真实 SQLite/文件系统用例通过。未运行 cargo test --workspace、压力测试、Docker 或飞书真机验证。

### 范围与兼容

旧路径回填用例改为明确保存已知本地 owner，保留原有路径回填断言；无 owner 的历史库由新增反例验证拒绝启动。线上存量库需要 T5 迁移后才可使用团队模式。认证拦截、通道发送者、全局管理授权及跨资源检索授权仍未实现。

自行审查：核对了 Session INSERT/SELECT/UPDATE 参数、默认 Workspace 并发冲突处理、目标项目成员检查和目录授权根；未派发子代理。编译检查曾发现旧测试中的单行构造点遗漏，补齐后恢复检查通过。

## 2026-11-12：M1 收敛重设计（文档交付）

- 依据用户确认，重写 M1 设计与实施计划，并同步上层设计/里程碑；代码基线仍为 097f8002，已完成任务仍为 T1.1/T1.2（2/10），未增加实现完成数。
- 新顺序：T2.1 统一精确范围身份映射与离线登记 → T2.2 机器人直接对话/统一 profile → T3.1 OAuth+设备请求+token+入口认证 → T3.2 共用客户端 → T4.1 资源与旧 mobile 桥 → T4.2/T4.3 → T5。
- UserId/ActorContext 是新业务唯一身份；OwnerKey 完整 tuple/hash 只留兼容/迁移边界。团队模式的旧 pairing/绑定不再维护第二套成员资格。
- 移除独立 OAuth state 表和 ImConversationPort 总包装规划；OAuth state 合入 team_login_requests。飞书聊天无 OAuth 前置；同一 service.json 配置供 service/channeld 使用。长连接与扫码建应用为后续独立优化，不计 M1 出口。
- 上一轮仅生成两个未提交测试草稿，适配器红灯因缺少 team_iam/IdentityProviderPort 编译失败；没有生产实现或通过证据。草稿已保存在工作区 .dsh-tmp/m1-redesign-drafts，移出 Cargo 自动发现目录，不提交；后续按新任务职责重新编写用例。
- 本次未修改生产代码、未运行 Rust 编译或测试；文档验收仅核对本地链接、文件落点、任务依赖、状态和 git diff。没有用文档检查替代未来功能验收。

文档核验：5 份文档的本地链接、代码围栏、任务顺序和陈旧状态扫描通过；T1.1/T1.2 的原实施计划段落与 HEAD 完全一致；git diff --check 通过。自行审查补充了团队 enabled 的唯一来源、内部路由键与真实 chat_id 的区别、浏览器确认入口校验，以及旧库维护装配的边界。

## 2026-11-12：T2.1 统一身份映射与离线登记

- domain 新增私有字段、无 Deserialize 的 ExternalIdentity；飞书键固定为 provider=feishu 与紧凑 JSON `[app_id,tenant_key,open_id]`。三个输入各非空且最多 512 UTF-8 字节，保留原值，不按显示名或邮箱合并。
- app 新增 TeamIdentityService，复用 TeamIdentityStorePort。resolve_enabled 每次查询当前成员，未知身份返回 team.identity.unregistered，停用返回 team.user.disabled；拒绝用预留 local_single_user 身份进行外部认证。真实事件或 OAuth 来源验证仍由后续可信入口负责。
- 离线 team-admin 新增 link-feishu-identity，四个参数必填。link_registered 只绑定已有用户，不创建/启用成员；同用户重复或并发登记幂等，不同用户争用由现有数据库唯一 INSERT 裁决，不能改绑。
- 未修改 ports、SQLite 表/写入逻辑或依赖；未增加 OAuth、登录状态、HTTP 入口、OwnerKey 桥或机器人对话装配。命令仍直接打开库，不启动监听。

### 实际验证

沿用 E 盘 CARGO_TARGET_DIR=.dsh-target、TEMP/TMP=.dsh-tmp，CARGO_PROFILE_DEV_DEBUG=0、CARGO_PROFILE_TEST_DEBUG=0、CARGO_INCREMENTAL=0 的低资源配置。

| 命令 | 实际结果 |
| :--- | :--- |
| cargo test -p zen-agent-app --test team_identity_mapping -q | 3 passed，exit 0；真实 SQLite 精确范围映射、未知/停用/本地保留身份拒绝、登记幂等/并发不改绑、输入边界 |
| cargo test -p zen-agent-service --no-default-features --lib team_admin::tests::link_feishu_identity_arguments -q | 1 passed、19 filtered out，exit 0；参数正确落入新分支，缺任一必填参数被拒；关闭与本项无关的默认本地 embedding 特性 |
| rustfmt --edition 2021 --check（本项四个新增/修改 Rust 实现与测试文件） | exit 0 |

红灯证据：实现前同一 app 定向目标编译失败，缺少 team_iam 和 ExternalIdentity；实现后同目标 3 个用例通过。服务解析目标一次通过。编译存在既有告警，无本项测试失败。

覆盖调整：未找到既有服务命令解析测试，故在 team_admin 模块内新增 1 个单元测试，不新增测试二进制或命令端到端套件。底层存储未变，不重跑已通过的 team_identity_store；未运行全工作区编译/测试、压力测试或飞书真机验证。

自行审查：核对规范键无分隔符歧义、唯一约束裁决并发、实时成员状态和角色读取、未知成员不自动创建、本地身份不用于外部认证，以及离线命令到应用服务的调用。未使用子代理。计划与上层进度同步为 3/10，下一项 T2.2；M1 整体仍未完成。

文档核验：本项 4 份更新文档的本地链接、代码围栏及 T2.1 复选框状态通过检查；git diff --check 通过。


## 2026-11-12：T2.2 飞书按人对话与统一 profile

- 飞书事件保留内部精确 app_id/tenant_key，profile 投影到既有 FeishuChannelConfig；SQLite 在原配置表增加两个可空字段，既有配置保持 None，不用展示 summary 进行成员匹配或出站 token 请求。
- 保留原始 body 摘要、验签/解密与 receipt 去重；团队事件严格校验应用/租户、事件时间窗和聊天类型。回调桥使用服务端接收时钟，忽略转发方声明的接收时间。
- 可信事件经 T2.1 映射为实时启用成员和 ActorContext，扩展现有 ChannelSessionResolver 创建 WorkspaceService 会话。原表内部 thread 键为紧凑 `[adapter_id,chat_id,UserId]`，每次取会话再次核验 owner。按会话排队提交防止并发 prompt.turn_busy，不串行化不同用户的模型执行；receipt/首次路由的短锁在模型执行前释放。
- 团队路径不创建第二份旧 identity/pairing 成员状态。旧 Active 的 chat-only 绑定不授予成员资格；普通声明发送者的入口、旧绑定/配对写入和 profile 配置覆盖被拒绝。原始 chat_id 保留在消息/证据中，流式回复使用原值，普通飞书出站从内部路由恢复原 chat_id。
- core 增加 feishu 与 auth.channel_bridge_secret_ref 配置；login 可省略。service 启动时投影配置并检查 env 引用，channeld --profile-dir 从同一 service.json 派生网络参数，只读取独立桥凭据，不读取 App Secret。旧 --config TOML 仍可读取，两种输入互斥。
- 生产 gRPC 桥移除 fixture-token 硬编码，改为 env 解析与独立 x-zen-channel-bridge 元数据校验，普通用户 bearer 不能代替桥凭据。当前维护装配要求 loopback，公网只代理 Webhook；未提前交付 T3 登录、T4 资源授权或 T5 生产开放。
- 接入操作见 [飞书最小接入](m1-feishu-setup.md)：一份 profile、成员离线登记、环境引用、应用事件/权限、两条启动命令和 Webhook/OAuth 代理边界。旧闭环夹具同步为显式桥凭据和 env 验证引用，未追加执行该目标。

### 实际验证

环境沿用 CARGO_TARGET_DIR=.dsh-target、TEMP/TMP=.dsh-tmp（E 盘），CARGO_PROFILE_DEV_DEBUG=0、CARGO_PROFILE_TEST_DEBUG=0、CARGO_INCREMENTAL=0。

| 命令 | 实际结果 |
| :--- | :--- |
| cargo test -p zen-agent-app --test team_im_conversation -q | 3 passed，exit 0；A/B 同群私有 Session、无 OAuth/旧 pairing、首次并发/重复消息、未知/停用/错误范围拒绝、旧 Active 不能放行、跨 owner 路由拒绝 |
| cargo test -p zen-agent-channeld --test channeld_config_smoke -q | 16 passed，exit 0；既有 15 个用例 + 1 个同 profile/无 login 派生、缺字段及输入冲突用例 |
| cargo test -p zen-agent-service --no-default-features --test feishu_callback_http_smoke -q | 6 passed，exit 0；既有 HTTP 回调行为 + 1 个独立桥凭据的缺失/错误/普通 bearer 拒绝与正确凭据接受用例 |

共 3 个目标、25 个通过用例。成功后没有重跑这些目标，未运行 T2.1、Workspace/存储回归、全工作区编译/测试、压力或真实飞书验证。服务测试关闭与本项无关的默认本地 embedding 特性，编译存在既有告警。

红灯与修复：新应用目标首先因缺少 FeishuProfileConfig/with_team_feishu 失败，配置目标因缺少 profile 输入能力失败。实现后的实际行为测试发现同人不同消息并发触发 prompt.turn_busy，以及新拒绝文案不满足既有脱敏规则；分别以按会话提交锁和短原因文案修复后通过。夹具使用与 service 一致的审批 authority 初始化路径，不绕过生产审批。

必要兼容修复：channeld 单独使用 channels 特性时，适配器无条件导出 SQLite 历史类型导致编译失败；对该既有导出补齐 feature=full 条件。新增可空领域/配置字段的原有 Rust 构造点机械补齐 None/空值，未重写其测试行为。

自行审查使用 requesting-code-review / verification-before-completion 的检查要求，遵守用户不使用子代理的约束：核对可信入口与 owner 校验、唯一成员来源、同会话并发、原始回复地址、环境凭据不回显、profile 覆盖限制和后续任务边界。M1 更新为 4/10；下一项 T3.1。真实飞书闭环与 M1 整体出口仍待验收。

提交前文档检查：5 份更新/新增文档的本地链接、代码围栏及 T2.2 六项复选框检查通过；git diff --check 通过。保留现有 v0.23-m1 分支，不合并或推送；.dsh-tmp 编译/日志产物不进入提交。


## T3.1：修订版单一登录与真实入口认证（2026-11-12）

已完成，按二次收敛计划实施；本项完成后 M1 为 5/10，下一项 T3.2。T4 授权与 T5 开放门仍未交付，不能据登录可用开放生产团队数据。

### 实现与边界

- 固定官方 accounts.feishu.cn/oauth/v3/token、open.feishu.cn/open-apis/authen/v1/user_info；禁重定向、连接/请求超时、64 KiB 响应上限，所有上游错误统一脱敏。userinfo 与 IM 复用精确 app/tenant/open_id 的 ExternalIdentity 和既有启用成员映射。飞书 token 不返回客户端、不落库。
- 两张认证表复用运行时库：team_login_requests 仅单一 pending→authorized→confirmed→consumed 生命周期，没有 config_hash 或 state_consumed；state/browser/device/user code 均只存散列。state 原子消费后才请求上游；事务内只兑换一次，唯一 token_hash 仲裁重复写入。
- 设备/浏览器/state 使用已有 getrandom 产生 256 位随机数；五分钟期限、五秒轮询；用户码只定位已存在请求。CSRF、Secure/HttpOnly/SameSite=Lax Cookie 和固定回调共同绑定浏览器。启动清除未完成登录，配置更新通过重启使在途请求失效，不保留配置指纹。Zen token 三十天，逐次检查到期、撤销和实时 enabled，角色不缓存进 token。
- HTTP 真实 router 提供设备确认/start/poll/callback、me/revoke；复用既有 Host/Origin/query-token 防护，精确按 method/path 豁免公开入口；错误与响应 no-store/no-referrer，提取器失败同样脱敏。
- gRPC Server 最外层挂单一异步认证 layer，覆盖全部生成服务及后续新增方法；公共例外仅健康/start/poll，飞书转发只接受独立服务凭据。WhoAmI/revoke 使用 ActorContext，未迁移业务统一关闭。旧 mobile 团队装配拒绝，local_dev_single_user 必须明确且只限 loopback；初始化 profile 写明本地模式，缺 auth 的旧 profile 不匿名回退。
- 本地旧 Session 在正式 fenced 存储初始化之前，仅对空 owner 回填禁用本地哨兵及默认 Workspace，并记录行数。原始文件与 M0 fenced 目录分别定位，目录须先验证既有 epoch fence；不放松 M0 合同。团队模式拒绝无主/哨兵 Session，本地哨兵仍不能认证或进入 WorkspaceService。
- 操作协议与代理配置更新见 [飞书最小接入](m1-feishu-setup.md)。不新增 LegacyOwnerAdapter、独立 OAuth state 表、通用 IAM 或迁移认领流程。

### 实际验证与停止范围

环境沿用 .dsh-target、.dsh-tmp（E 盘）、关闭调试符号/增量；service 使用 --no-default-features，未编译与本项无关的本地 embedding。

| 验证 | 实际结果 |
| :--- | :--- |
| adapters::feishu_identity | 之前定向目标 1 passed，六种协议场景；本次仅格式化，未改协议行为，引用 .dsh-tmp/t31-adapter-green.log，不重复运行 |
| service::team_auth | 集中目标 4 个用例：状态机、浏览器真实 router、本地旧库、实际 HTTP/gRPC 服务。首次 3 passed/1 failed（fenced 路径），修复后仅失败的 grpc_server_authenticates_all_descriptor_entries 1 passed/3 filtered，见 .dsh-tmp/t31-network-green.log |
| 本地归属受改动用例 | 仅 local_legacy_ownership_is_idempotent_and_team_rejected 1 passed/3 filtered；补全真实旧 Session，通过正式 fenced 连接读取，重复准备为零、团队仍拒绝；见 .dsh-tmp/t31-local-fenced.log |

服务用例从 FILE_DESCRIPTOR_SET 遍历全部非公开 RPC 验证无认证拒绝；真实 gRPC 验证正常/伪造/到期/撤销/停用、token_hash 唯一、公共登录与健康、普通用户不能调用桥、桥凭据不能冒充用户、正确桥凭据仅转发。生产挂载的 HTTP me 验证 401/200；浏览器用例使用真实 router 覆盖 Cookie/CSRF/state、一次回调/兑换、Host/Origin/token 解析与旧数据路由关闭，从既有 HTTP router 读取路径清单，不维护另一份业务白名单。重启失效同时证明已签发 token 保留。

红灯为缺少 TeamIngress/router；首次编译修复 tonic MetadataMap API 调用。实际网络 fixture 随后发现配置路径已被 M0 转为 fenced 目录，新增预检查与 fixture 均改为解析其真实 database_path。其余已通过用例不重跑；没有运行全工作区、M0/旧 T2 全套、压力或真机验证。真实飞书闭环仍待 M1 最终验收。

自行审查采用 requesting-code-review/verification-before-completion 的边界检查，按用户要求不使用子代理；保留当前分支，不合并或推送，.dsh-tmp 产物不进入提交。

## T3.2：CLI/TUI/ACP 共用认证客户端（2026-11-12）

已完成；M1 更新为 6/10，下一项 T4.1。团队资源入口仍须等待 T4/T5，不因客户端登录完成而开放。

- `zen auth login/status/logout` 接入共用设备登录客户端。只显示确认 URL、用户码和公开身份；最长五分钟，遵循 interval/slow_down，支持 Ctrl-C。login 未启用时提示管理员配置；没有 token 命令参数。
- 复用 adapters 的 ProtectedSecretBackend/keyring，增加 protected-secrets 窄特性，客户端不引入 full 适配器。凭据账户按规范化 scheme/host/port 的散列区分；不新建文件凭据库，不存在明文文件回退。
- 共用连接器包装既有缓存 Channel，每次 RPC 读取对应地址的当前凭据，普通/流式请求一致。Authorization 标为敏感；跨地址隔离，HTTPS 使用系统根证书，HTTP 凭据仅限 loopback。公开设备 start/poll 走内部原始连接，不会被失效凭据阻断。缺少凭据只发起一次请求，由服务端决定显式本地模式或拒绝，没有认证失败后的匿名重试。
- logout 先清除本地，再限十秒尝试服务端撤销；失败返回撤销未确认的警告，不声称已撤销。已建立的流不主动中断，后续请求不再携带已清除 token。
- TUI 复用既有配置/客户端，认证错误不再丢成普通 WatchFailed，不降级轮询或自动重连；显示登录/安全存储提示，保留待提交输入和审批/操作状态，登录后手动重连。ACP 改用共用 endpoint 解析并支持 --profile-dir；登录提示通过协议错误返回，保持 stdout 协议纯净，不另建浏览器流程。

### 最小验证证据

| 验证 | 结果 |
| :--- | :--- |
| `cargo test -p zen-agent-client --test team_auth_client -q -j 1` | 1 passed；单一服务 fixture 覆盖登录、旧连接 unary/stream 共用凭据、地址隔离、正常撤销、撤销失败仍清除、等待中的轮询取消、未启用 login 的管理员提示与非 loopback HTTP 拒绝。见 .dsh-tmp/t32-client.log |
| `cargo test -p zen-agent-cli --test cli_domain_tree_smoke auth_commands_parse_without_accepting_tokens -q -j 1` | 1 passed / 4 filtered；沿用既有解析目标，验证三个 auth 动词/路由、label 与拒绝 token 参数。见 .dsh-tmp/t32-cli.log |
| `cargo check -p zen-agent-acp -p zen-agent-tui -q -j 1` | exit 0；见 .dsh-tmp/t32-frontends.log |
| `cargo test -p zen-agent-tui-app --test v0203_recovery authentication_failure_stops_recovery_until_manual_retry -q -j 1` | 1 passed / 4 filtered；认证/存储失败停止自动恢复，手动重连仍可用；见 .dsh-tmp/t32-tui.log。此目标也编译最后新增的 TUI 处理 |

客户端反例先因缺少 auth API/依赖失败，实现后通过；自审修改 logout 的清除顺序并加强实际等待中的取消检查，仅重跑受影响的同一 fixture。TUI 自审发现错误被丢失，在既有恢复目标增加一个分支，先确认缺少认证失败类型，再实现通过。构建中一次 E 盘空间不足，仅清理四个核实过路径的旧 rlib（约 1.2 GB）后继续该未通过目标；未清理源文件或用户数据。

总计三个定向用例通过，成功后不重复运行，未运行全工作区、旧 T3.1 目标或三套端到端测试；现有未使用代码告警未扩展处理。真实飞书/系统 keyring/HTTPS 部署联调留待最终验收。

使用 requesting-code-review / verification-before-completion 自审，无子代理。保留当前 v0.23-m1 分支，不合并/推送；仅提交本项明确文件，保留同时出现的服务端、存储与 ports 外部修改，.dsh-tmp 不进入提交。


## T4.1：资源授权与全局管理（2026-11-12）

已完成；M1 更新为 7/10，下一项 T4.2。仅供测试/维护环境装配，生产团队开放仍需 T4.2/T4.3/T5；ready 的 data_ready 仍为 false。

### 调用面盘点与实现

| 入口类别 | 本次收口 |
| :--- | :--- |
| 用户 Session / Workspace | 新 TeamResourceService 只接收可信 ActorContext，重新读取当前成员；get/list 的 SQL 先约束 owner、有效用户与目标项目成员，再分页。Workspace 复用既有 owner SQL 与目标项目检查。StartSession 使用服务端 owner/workspace/session 路径，客户端不能指定 owner。 |
| 事件 / transcript / 路径 | 订阅前验证父 Session；事件 SQL 联接父 Session 约束 owner。流中继续检查成员与项目权限，重连重新经过 token 认证。直读 transcript/路径先验证不可变的 Session 归属；保留授权根 canonicalize 与路径逃逸拒绝。诊断等未收口入口继续关闭。 |
| Task get/list/cancel | 查询通过父 Session 联接授权。取消在应用层复用既有审批、后台 job 与事件流程；最终 UPDATE 再约束 owner、有效成员、目标项目与固定 Session。原始端口只供可信进程内装配使用，远程普通调用仅能进入带 actor 的资源入口。执行/审批等剩余入口待 T4.3。 |
| 保留 artifacts / outputs / document_exports | access schema v4 仅增 nullable user_id 与索引，不改旧 tuple/hash/body、不合并表。output 只按规范 Session 的非本地 owner 回填，document_export 按同 owner 的父 output 回填；读取 SQL 在取数据前约束 UserId。新 HTTP 入口只接受 Zen token，返回中不再携带旧 owner tuple。 |
| 全局 Provider | SwitchModel / SwitchProviderProfile 在实际动作开头重新读取 Admin 资格；Member 返回 PERMISSION_DENIED。其他全局策略、配额、凭据等未完成动作仍由团队入口拒绝，不默认放行。 |
| 全局 Channel | SetChannelEnabled 同时在 gRPC 与 Channel 应用服务动作检查当前 Admin；团队装配下旧无 actor 的启停方法拒绝调用。独立 team_enforced 装配标记也覆盖未配置飞书的团队服务。 |
| 服务专用 / 未分类入口 | IM 转发继续只接受独立 x-zen-channel-bridge 服务凭据，不能冒充用户。Memory/History/Knowledge、执行、审批和其他未收口 RPC 仍拒绝 team.migration_required；旧 mobile HTTP router 不挂载。 |

旧数据边界：artifacts 没有 Session 来源证据，不能凭旧 hash、默认用户或 Admin 自动认领；未确认归属保持 NULL 并统一 not_found。保留后续可信归属写入后的读取能力，认领/争议流程留待已规划的迁移工作。本次没有 LegacyOwnerAdapter、第二套生产 OIDC 校验或 member_file 语义变更。测试里的旧 OIDC verifier 仅用于证明反例凭据确实有效。

团队模式只复用已配置 mobile_http.access_database_path 指向的既有文件，不创建新 access 库，不读取旧 identity/member/bindings 文件，也不监听旧 mobile 端口。数据经统一团队 HTTP 入口访问：`/api/v1/team/artifacts/:id`、`outputs/:id`、`document_exports/:id`、`document_exports/:id/pdf`、`document_exports/:id/pages/:page`。下载复用原有 ready、manifest、哈希和字节数校验；跨 owner（含 Admin）与不存在资源使用相同错误分支。

### 最小验证证据

沿用 E 盘 target/TEMP/TMP、debug=0、incremental=0、单编译任务的低资源设置。

| 命令 | 结果 |
| :--- | :--- |
| `cargo test -p zen-agent-app --test team_resource_authorization -q -j 1` | 1 passed；一个 A/B/Admin fixture 覆盖 Session 直读/分页、Workspace、事件、取消任务、output/export 证据回填、Artifact 可信归属/无归属拒绝、PDF 下载和损坏字节拒绝。日志 .dsh-tmp/t41-app-green.log。 |
| `cargo test -p zen-agent-service --no-default-features --test team_auth -q -j 1` | 5 passed；复用原真实服务器验证无认证 RPC 拒绝，新增 Member 拒绝/Admin 成功的模型切换及通道启停、owner Session 直读/事件订阅；真实 HTTP router 验证 owner 200、A/Admin 404，以及通过旧 OIDC verifier 的有效 token 仍为 401。日志 .dsh-tmp/t41-service.log。 |
| `git -c core.safecrlf=false diff --check` | exit 0。 |

红灯为新 fixture 缺少 team_resources 模块；实施中修正 SessionList 快照公开导出、fixture 使用 M0 fenced 审批库、类型与 Axum 0.7 路由接线。修改取消写入后仅续跑受影响的集中 fixture；服务目标通过后不重复。旧 schema 升级测试只同步当前/未来版本常量，未追加运行其完整目标。未跑全工作区、额外 E2E 二进制、压力、Docker 或真机验证。

按 requesting-code-review / verification-before-completion 自审：SQL owner 条件、不可变归属、父子关系、列表/错误体、服务桥隔离与路径/下载校验均已核对。按用户要求不使用子代理；保留当前 v0.23-m1 分支，不合并/推送，.dsh-tmp 不进入提交。


## T4.2（Memory、History 与目标项目检索，2026-11-12）

本项完成后为 8/10；下一步 T4.3。T4.2 交付受控组合接口与持久查询边界，不提前打开团队检索/执行 RPC，不将 data_ready 标为 true。

### 实现与授权边界

- `RetrievalOwner` 增加 UserId/可选目标 ProjectId，仍不可反序列化。`TeamRetrievalService` 从当前有效 actor 与 owner Session 构造上下文；MemoryRecallQuery 的 owner 字段跳过模型反序列化，旧本地入口显式使用本地哨兵。
- Memory 保存 owner_id；候选、FTS/关键词/旧向量通道、计数和引用 ID 解析均在 SQL 中限制 owner 与 workspace/session。新引用回读复用相同 SQL 范围，不先读内容再过滤；插入时直接保存 owner，避免先写本地哨兵再更新带来的全局 USER 修订；旧读取/更新/向量维护入口限定本地记录，拒绝更新时不触碰团队索引。
- SemanticMemory 使用 `OWNER:<UserId>:USER/WORKSPACE:<id>` 分区；构建快照、source/vector 页、revision trigger 均携带该分区。source/vector 游标绑定 generation，跨用户游标拒绝。升级一次性废弃旧语义 generation，保留 Memory 原件；owner 列在安装语义 schema 前创建，后续安装可重入。
- History 投影持久保存父 Session owner；发现候选及 FTS SQL 在排名/LIMIT 前限制 owner、workspace、目标 project。搜索/回读游标与不透明引用包含完整 owner 作用域；回读重新检查来源 Session 的用户、项目启用与当前成员关系。
- HistoryTurnGrant 新增内部团队绑定方法，先从存储核验 actor 与 Session，再保留既有 turn、可信 ingress、授权根与取消租约。无 actor 的旧方法只服务本地哨兵；不放开 RemoteHttp/其他 remote origin，不把新建团队 Session 从 unclassified/restricted 提升为 local_capable。测试里的 local_capable 证据仅通过 fixture SQL 设置。
- Knowledge 复用现有 registry，团队装配增加受限 wrapper；`team_knowledge_sources` 保存明确 project/backend/source 绑定。查询和引用回读前后重新核验当前成员、用户和目标 Session；Maintainer 身份不会扩大到其他项目。source allowlist 在委托后端前填入请求，返回引用也验证同 backend/source。
- 后端须明确支持查询前 source scope；ZenKB 支持该合同，当前 filesystem 后端不能证明该能力，在团队绑定下拒绝。ZenKB 引用绑定缓存以 user/project/workspace/session/task/turn/authorization digest 的 namespace 哈希隔离，fetch 使用同一可信 scope。
- 既有本地 MemoryRecallQuery、RetrievalOwner、KnowledgeFetchRequest 构造点仅同步新增字段。旧 prompt/tool/feedback 身份接线仍按 T4.3 处理，未将本地哨兵升级为团队身份；无团队上下文的 Knowledge 请求在团队 registry 中拒绝。不实现 M2 文档发布/版本存储，也不新增管理台或迁移认领流程。

### 必要验证与停止条件

低资源环境沿用 E 盘 `.dsh-target`、TEMP/TMP=`.dsh-tmp`、debug=0、incremental=0、单编译任务。

| 命令 | 实际结果 |
| :--- | :--- |
| `cargo test -p zen-agent-app --test team_retrieval_authorization -q -j1` | 1 passed；同一 A/B 两项目 SQLite fixture 验证 User/Workspace/Session 私有记忆直读、重复查询、FTS/关键词候选与引用解析、owner 语义构建/向量页/跨 generation 游标拒绝、History 跨项目搜索/锚点直读/游标、Knowledge 原生前置过滤/跨项目引用/不支持过滤后端拒绝，以及移除成员后的 Memory/History/Knowledge 新请求拒绝。日志 `.dsh-tmp/t42-green.log`。 |
| `cargo test -p zen-agent-app --test v0223_history_tools team_history_grants_preserve_ingress_owner_and_revocation -q -j1` | 1 passed、31 filtered；同项目共享 workspace/root 的 A/B 仍不能越 owner，正确 owner 可搜索并回读，错误 actor/无 actor/远程 ingress 拒绝；既有引用在成员移除后拒绝，取消租约继续生效。日志 `.dsh-tmp/t42-history.log`。 |
| `git -c core.safecrlf=false diff --check` | exit 0。 |

红灯为新集中 fixture 缺失 team_retrieval 模块；实施过程中按实际错误修正新增字段导入/导出、运行时构造返回类型、Memory owner 列的 schema 安装顺序，以及 fixture 的本地入口证据。自审又修正团队 Memory 插入时的 owner 原子落库，新增断言确认没有全局 USER 修订；仅回归受影响的集中 fixture，History grant 用例通过后未重跑。未跑全工作区、历史完整目标、真实外部知识库、飞书真机或压力测试。Knowledge fixture 使用受控原生 source-scope 后端；ZenKB 真实网络和服务端 ACL 不属于本次离线验证证据。

按 requesting-code-review / verification-before-completion 自审了 SQL 过滤位置、模型输入边界、分区/游标/引用缓存和撤权重查；按用户要求不使用子代理。使用 finishing-a-development-branch 保留 `v0.23-m1` 分支，不合并/推送；临时测试文件不进入提交。


## T4.3（Task、工具、审批与后台续跑身份，2026-11-13）

本项完成后为 9/10；下一步 T5。沿用当前 v0.23-m1 分支；团队执行/检索 RPC 门禁和 data_ready=false 保持，不能以本项完成作为生产开放证据。

### 实现与授权边界

- TrustedIngressContext 携带不可从协议反序列化的 ActorContext，turn 保存经 Session 绑定的 actor/project。飞书重新解析当前启用用户并将身份传入 prepared-submit；普通与 prepared-submit 均经过 Session owner 授权。with_actor 不授予可复用审批能力；origin、loopback 和审计 actor 字符串不充当用户认证。
- Task、background_jobs、既有 scoped_approval_requests_v1 保存 owner_id/project_id。Task 和后台记录从固定父记录原子继承，归属/Session/workspace/turn 不可重派；审批插入从规范 Task 取得归属，已知团队 Session 缺少匹配 Task 时拒绝。本项不新增审批账本或协议 owner 字段。
- 工具在策略准入和实际执行前检查持久 Task、当前 enabled 用户与目标项目成员关系，Session 路径和工作目录必须与持久记录一致。普通 owner 不能操作他人 Task；Admin 没有私有工具、审批代签或跨 owner 消费例外。
- 审批决策、policy-tool/prompt Once 消费、沙箱进程/输出写回的执行意图在原有 SQLite 写事务内校验可信 actor 与请求 owner/session/turn/项目，再沿用现有 sealed input、操作摘要、scope、TTL、breaker 和一次消费条件。团队决策限定 Once；审计 actor 记可信 UserId。审批后续跑保留 turn actor，并在新受保护操作前重查权限。
- 调度从持久 Task 恢复当前用户身份；后台记录 owner/project 与 Task/Session 固定关联，执行准入重新检查项目成员及用户状态。payload 若含 workspace/session，必须与所属 Task 相符；无权按 PolicyBlocked 失败，不构造本地可信身份继续执行。不扩建主动撤权广播、配额或 M3 R4 路由。
- 旧 owner 缺失的 Pending/Approved 直接转为既有 STALE 状态并写入原审批审计流，不为其回填 owner；Consumed 保留。Task/后台可从规范父记录继承归属。普通 SQLite、authority-first 内存连接及 fenced 迁移安装顺序兼容；authority-only staging 不凭空创建运行时身份。
- prompt/on-demand 记忆召回和会话记忆写入使用 Session owner；Knowledge 搜索保留目标项目 scope，缩小 backend 列表时不丢团队身份；工具/模型反馈跟踪携带 owner/project。保留 History 与显式反馈既有 ingress 限制，不由本步开放 remote origin。

### 必要验证与停止条件

沿用 E 盘 .dsh-target 和 .dsh-tmp、debug=0、incremental=0、单编译任务。

| 命令 | 实际结果 |
| :--- | :--- |
| `cargo test -p zen-agent-app --test team_approval_authorization -q -j1` | 1 passed。一个真实 SQLite fixture 覆盖无可信 actor/伪造审计 actor、跨 owner/Admin 决策与消费、沙箱独立准入拒绝、同 owner 工具准入和 Once 消费/防重放、停用用户、目标项目撤权及恢复、后台持久身份和执行准入、旧 Pending/Approved 失效及 Consumed 保留；同时检查普通/内存/fenced 初始化。日志 .dsh-tmp/t43-final.log。 |
| `cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity concurrent_consume_returns_binding_to_exactly_one_caller -q -j1` | 1 passed、8 filtered。消费事务改动仅定向回归并发 Once：只有一名调用者获得 sealed replay input。日志 .dsh-tmp/t43-once.log。 |
| `git -c core.safecrlf=false diff --check` | exit 0。 |

红灯确认新 fixture 缺少 team_execution 模块。实施中按实际编译错误修正 fixture 参数、命令载体构造和租约 token；自审补齐独立沙箱事务、后台 payload/工具 Session 固定范围及 schema 安装顺序后，仅重跑受影响集中目标。其余历史 fixture 只同步新增非协议字段，未运行全工作区、完整 M0、History 全量、飞书真机、外部模型/知识库、Docker 或压力测试。

按 requesting-code-review / verification-before-completion 完成自审；遵循用户要求不使用子代理、不合并或推送。.dsh-tmp 为既有未跟踪目录，不进入提交。T5 仍需核查真实存量归属完整性与开放门。


## T5（存量归属复核与受控开放，2026-11-13）

T1–T5 共 10/10 个子任务已完成代码实施和离线定向验证并全部提交：T5 代码为 `d0e09884`（14 个文件 +530/−26），T5 runbook、证据与 2026-11-13 复核修订在同一轮文档提交中入库。真实部署/飞书闭环仍待验收。沿用 `v0.23-m1`，不增加认领/隔离流程。操作步骤见 [开放 runbook](m1-open-gate-runbook.md)。只读检查独立放在 sqlite/team_open_gate.rs；不在 schema 安装中隐式修复数据。

### 实现与边界

- 使用真实 SQLite 只读连接和一个读事务检查 Session owner/workspace、当前启用用户、Workspace owner/project/归档状态、默认 Workspace 唯一性，以及旧无身份活动审批。报告保存 UTC 时间、实际数据库路径和表/行 ID/原因；重复检查问题列表稳定。
- fenced 路径复用 M0 的路径/目录/完整性检查，使用 WAL-aware 只读视图；不执行迁移、创建缺失数据库或改审批状态。旧 schema 缺 owner 列也给出具体 Session 行，而非 ALTER/回填。
- team_enforced 对已有库在自动 schema 安装前检查，对新库初始化后再次检查；问题以 team.migration_required 拒绝装配，具体行保留在主机报告。local_dev_single_user 才调用既有本地 Session 回填，不为团队默认分配 owner。
- 主机 `check-team-open-gate --database-url ...` 可独立输出 JSON 并用退出码表达结论，不加载认证配置、不启动监听。生产启动通过后 readiness 的 data_ready=true 表示本次启动检查通过；不是持续全库扫描，也不公开问题行/主机路径。
- 只增加开放已收口的 SubmitPrompt/RespondApproval：从认证扩展获得 actor，先检查 Session 或审批所属 Task，再调用 T4.3 可信 ingress；Once 事务条件不变。保留其他未收口 RPC 的拒绝、当前 token/enabled/资源授权检查及 Admin 私有资源限制。

### 必要验证

沿用 E 盘 .dsh-target、TEMP/TMP=.dsh-tmp，debug=0、incremental=0、单编译任务。

| 命令 | 实际结果 |
| :--- | :--- |
| `cargo test -p zen-agent-adapters --test team_open_gate -q -j1` | 1 passed；完整库可开放，无主/未知/停用 owner、重复默认 Workspace 拒绝；旧 Pending/Approved 只报告不失效，Consumed 保留，缺 owner 列与重复结论稳定，缺失数据库不创建。日志 .dsh-tmp/t5-green.log。 |
| `cargo test -p zen-agent-service --no-default-features --test team_auth grpc_server_authenticates_all_descriptor_entries -q -j1` | 1 passed、4 filtered；复用实际 HTTP/gRPC 服务，检查 readiness、认证描述符覆盖、跨 owner 提交拒绝、审批入口受控放行、停用 Session owner 后启动拒绝并报告行 ID。日志 .dsh-tmp/t5-service.log；验证日期 2026-11-13（+08:00）。 |
| `cargo test -p zen-agent-app --test team_approval_authorization -q -j1` | 1 passed；因 schema 批量 SQL 执行方式修复，定向回归 T4.3 身份/Once/旧审批失效及普通、内存、fenced 初始化合同。未改消费事务，不重复 M0。日志 .dsh-tmp/t5-approval.log。 |
| `cargo check --workspace --all-targets --no-default-features --keep-going -q -j1` | exit 0；M1 出口全工作区/全目标编译检查。低资源配置关闭默认 features，未验证 local-embeddings 默认组合；保留既有告警。日志 .dsh-tmp/t5-workspace-check.log，退出码 .dsh-tmp/t5-workspace-check.exit.txt。 |
| `git -c core.safecrlf=false diff --check` | exit 0。 |

红灯为新集中 fixture 缺少 inspect_team_open_gate 方法。服务接线暴露 T4.3 schema 安装中 raw_sql.execute 的非通用 Send 生命周期问题，源函数显式 Send 诊断确认后，改用 Executor::execute 批量执行相同 SQL；诊断包装已移除，不改变事务/触发器语义；自审修正缺 owner 列时默认 Workspace 子查询仍引用旧列的问题，集中 fixture 加入该反例。仅在相关改动后续跑原目标，不重跑既有 M0/历史全量，不增加备份/隔离/确认 fixture。 出口编译另外发现 3 处前序新增字段未同步的旧 fixture：grpc_smoke 两处可选桥凭据，以及 SessionService 单元 fixture 的可选 team_store，均仅补 None，不改测试行为。

### 2026-11-13 复核发现的出口缺口（历史记录，离线项已由下节关闭）

2026-11-13 复核对照代码与 `git log` 发现的问题已处理：T5 提交 `d0e09884`，M2 计划提交 `c88a1a05`。以下为仍未关闭的出口缺口，已在计划 §5 记录：

- **T5 与 M2 计划未提交（已解决）**：复核时 `feat: gate team mode on complete ownership` 不存在于 `git log --all`，M2 计划未被跟踪；现已分别提交为 `d0e09884` 与 `c88a1a05`。
- **默认 features 未编译**：出口只跑过 `cargo check --workspace --all-targets --no-default-features`，默认（含 local-embeddings）组合自 T1.2 之后未再编译，须补一次默认 features 全工作区编译。
- **缺少既有目标定向回归**：证据全部是新增集中 fixture，未列明受影响的既有目标（session 存储、`feishu_callback_http_smoke`、M0 一次消费、`service::team_auth`）的回归结果；`cargo test --workspace` 留 M4 不能替代这一层。
- **证据不可复现**：多处结论引用 `.dsh-tmp/*.log`（未纳入 Git），`adapters::feishu_identity` 为"之前通过、本次仅格式化未重跑"。外部复核者无法从仓库独立复现，须补命令、日期与提交 SHA。
- **开放门覆盖范围**：只检查运行时库的 sessions/team_users/team_workspaces 与旧审批表；access 库 artifacts/outputs/document_exports 和 memories/history 的归属不在检查内，旧行在团队模式下不可见。已在 runbook 与计划 T5 标注，不扩大为 M1 交付。

### 出口与 M4 待办

#### 2026-11-13 M2 分支前的 M1 离线收尾

基线为 `775546cc` 加本节同提交的三文件修复：将 memories_owner_scope 索引移到 schema.rs 中 owner_id 列安装之后；team_auth 的旧库 fixture 增加真实旧 memories 表。修复没有放宽归属或 Once 合同。使用当前工作区最终源码重新运行 team_auth 和默认 features 编译；其余三项目标复用同轮、源码未再变化的成功输出，不重复测试。以下完整命令与结果留在仓库，临时日志仅为辅助，不作为唯一证据。

环境：Windows/PowerShell，仓库根；`CARGO_TARGET_DIR=E:/taiyi-soft/zen-agent/.dsh-target`，`TEMP`/`TMP=E:/taiyi-soft/zen-agent/.dsh-tmp`，`CARGO_PROFILE_DEV_DEBUG=0`、`CARGO_PROFILE_TEST_DEBUG=0`、`CARGO_INCREMENTAL=0`；以下命令均保留默认 features。

| 完整命令 | 2026-11-13 实际结果 |
| :--- | :--- |
| `cargo check --workspace --all-targets --keep-going -q -j1 --offline --locked` | exit 0；最终源码重新检查，含 local-embeddings 默认组合，有既有告警 |
| `cargo test -p zen-agent-service --test team_auth -q -j1 --offline --locked` | 最终源码重新运行，5 passed / 0 failed |
| `cargo test -p zen-agent-adapters --test sqlite_session_store_smoke -q -j1 --offline --locked` | 同轮有效记录：3 passed / 0 failed |
| `cargo test -p zen-agent-service --test feishu_callback_http_smoke -q -j1 --offline --locked` | 同轮有效记录：6 passed / 0 failed |
| `cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity concurrent_consume_returns_binding_to_exactly_one_caller -q -j1 --offline --locked` | 同轮有效记录：1 passed / 0 failed / 8 filtered |

复现时检出本节所属的 `fix: order legacy memory ownership schema before indexing` 提交（`git log --all --oneline --grep="order legacy memory ownership"` 可定位）；历史 T1–T5 提交与验证日期见文首索引。不将历史未重跑的 feishu_identity 称为本次重新验证。默认 features 编译、受影响既有目标回归及可复现命令三项离线缺口已关闭；真实飞书/HTTPS/keyring/生产数据根开放仍未验。未运行工作区全量测试、压力或跨平台矩阵。

本次数据根仅为 .dsh-tmp 下自动清理的临时真实 SQLite fixture；没有对生产库执行开放或冒充真实部署证据。飞书双成员聊天、CLI OAuth/token 撤销、跨用户链接与两入口同一 UserId 的真机闭环、系统 keyring/HTTPS 部署仍待具备真实配置后验收；此前离线记录不等于真机完成。

M4 试点前：根据真实数据实施多用户存量隔离与认领、跨库引用处理、备份/散列/重入/回滚演练；若存在旧 mobile 用户，再验证 legacy_owner 完整元组映射。T5 不实现上述流程。

按 requesting-code-review / verification-before-completion 自审；遵循用户指令不使用子代理。按 finishing-a-development-branch 保留当前分支，不合并/推送；.dsh-tmp 不进入提交。
