# v0.23.0 M1 实施证据

本记录区分已验证实现与后续任务，不代表 M1 已整体完成。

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
