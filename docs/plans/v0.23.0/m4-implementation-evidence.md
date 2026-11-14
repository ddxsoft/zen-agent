# v0.23 M4 实施证据

## 基线及执行约束

2026-11-15 用户要求切分 `v0.23-m4`，不用子代理、顺序执行 M4 计划。已在 `E:\taiyi-soft\zen-agent` 从 M3 基线 `11426f870085925d10eedfcf4d7d38d7d4037ca7` 创建并切换该分支，保留计划整理的三份未提交文档；未新建 worktree。

按 [实施计划](2026-11-15-v0.23.0-m4-web-management-migration-release-implementation-plan.md) 执行。单 Cargo、进程临时 `CARGO_INCREMENTAL=0`、`-j1 --locked --offline`、测试单线程；只跑新增/直接影响目标，不重跑 M3 基线或工作区全量测试。本机 E 盘开始约 1.2GiB，不尝试完整服务可执行文件链接，不以重负载复现断电。

## T2.1：必要管理 API（编码与核心验证完成）

先添加 service 库内两个真实 SQLite/HTTP 反例 `team_management_admin_scope_and_audit`、`team_management_owned_workspaces`。使用原 TeamIngress/token 认证与真实数据存储，未启动生产监听器、Provider、Docker 或外部 IM。

定向命令：

```text
cargo test -p zen-agent-service --lib --no-default-features --config 'profile.test.package.zen-agent-service.debug=0' team_management_ -j1 --locked --offline -- --test-threads=1
```

RED 日志 `.dsh-tmp/m4-t21-management-red.log`：两个新入口原先均 403、预期 200，2 failed，0.65 秒；确认为功能缺失反例。构建 4m01s 后磁盘余量约 0.7GiB，先停止后续构建、完成最小代码。

确认无 Cargo/rustc/link/test 运行后，沿用此前缓存清理授权，仅删除该次 RED 的 `zen_agent_service-f3662b1054e0c22a.pdb` 与已有通过证据的 `team_workspace_files-0885459b42a046c7.pdb`，共 935108608 字节；逐一确认绝对路径位于本仓库 `target/debug/deps`。保留 EXE、依赖、日志和业务数据，未递归清理。余量约 1.57GiB 后启动唯一一次 GREEN 定向验证。

GREEN 日志 `.dsh-tmp/m4-t21-management-core.log`：同命令 exit 0，**2 passed / 0 failed，0.65 秒**，关联编译 4m26s；既有 warning 保留。服务库测试已覆盖本次关联编译，没有额外重复 cargo check、全量测试或完整服务程序链接。

实现内容：

- 新有界管理列表（默认 50/最多 100，稳定 ID 游标）在 SQL/事务中重查当前 enabled/角色及目标项目成员范围。HTTP POST 创建用户固定 Member，创建项目无需 Git；真实 Admin 与同事务审计失败回滚，拒绝未知字段/客户端 owner/角色。已有 host-only bootstrap 不被直接暴露。
- 本人 Workspace 列表/创建在事务中复核当前本人/项目范围，Admin 没有私人资源例外。默认 Workspace 原唯一索引幂等建立且记录审计；项目撤权后列表不再包含该项目 Workspace。保留既有 WorkspaceId 的合法旧格式，不假设全为 UUID。
- 策略摘要沿实际 admission evaluator→Runtime→ZenAgentApp→原 TeamIngress 的可信 app 引用投影，不重新读磁盘、不在入口另建策略真源；当前 Admin 方可查询，未装配 Runtime 明确 503。
- 安全 DTO 不含外部身份/密钥。默认失败的新 port 方法保证其他替身/非团队装配不隐式开放。未修改全局 Cargo 配置或 Cargo.lock。

两个核心用例覆盖 HTTP 路由可共存、Member/过时 Admin 拒绝（含旧 Actor 直接存储调用）、管理分页、目标成员范围、同事务审计回滚、私人 Workspace/默认幂等/项目撤权，以及原 evaluator 摘要的 revision/覆盖规则。尚未进行 Web 浏览器或真实部署验证，不据此宣称整个 M4 出口通过。

按用户禁止子代理的要求完成主工作区源码自审；检查 SQL 先限定 scope 再分页、创建事务与审计原子性、固定 Member、policy 从同一运行时实例取得、未知字段拒绝及既有路由匹配。自审未扩建角色编辑器、通用 CRUD、秘密管理或 IM 接入。T2.2 将继续顺序执行。

M1–M3 后置运行出口、真实备份迁移及 M4 试点均未验，`release_ready=false`。
