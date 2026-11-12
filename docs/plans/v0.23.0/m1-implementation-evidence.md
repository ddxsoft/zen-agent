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
