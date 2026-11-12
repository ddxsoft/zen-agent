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
