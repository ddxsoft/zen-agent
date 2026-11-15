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

## T2.2：内嵌工作台（编码及核心验证完成，浏览器运行待验）

三个固定资源内嵌至原 TeamIngress：`/team/`、`/team/app.js`、`/team/style.css`。仅精确 GET 匿名可用，仍经过原 Host/Origin 校验；其他方法、未知路径和 API 不随页面开放。响应 no-store，同源 script/style/connect CSP，不允许 inline/eval；API 原 CSP 保持。

无框架、CDN、Node 构建步骤或新监听端口。原设备登录与飞书确认页仍负责确认，新增 `web` 设备类型；Token 仅在页面闭包内存，401 清身份，退出复用 revoke（204），刷新重新登录。请求与下载有 120 秒取消边界，退出取消在途请求；不将 bearer 写 URL/HTML/存储/日志。页面用 textContent 构造服务数据，管理员界面消费原创建/启停/项目成员/配额/审计 API；202 如实显示停止待处理。策略只读，身份关联保留 host-only 命令。

审计筛选固定时间窗后翻页，CSV/JSONL 带 Authorization fetch，完整接收且不超过 100MiB 才生成本地 Blob；中断不生成部分文件。无 Git 秘密编辑器、Web 聊天或任务控制台。

唯一用例 `team_web_static_assets_keep_api_private` 首次 RED：`/team/` 401（预期 200），`.dsh-tmp/m4-t22-web-red.log`。静态路由实现后一次 GREEN：1 passed/0 failed，0.29 秒，编译 43.05 秒，`.dsh-tmp/m4-t22-web-core.log`。自审沿登录调用发现原 device kind 仅 cli/tui/acp；在同一用例加真实 start 入口断言，RED 为 400（预期 200），`.dsh-tmp/m4-t22-login-red.log`；没有运行其他历史目标。最小修复仅扩原类型白名单，确认/发 token 规则不变。

`node --check bins/zen-agent-service/assets/team/app.js` 及改动空白检查通过。最终同一用例复验 `.dsh-tmp/m4-t22-login-core.log`：exit 0，1 passed/0 failed，0.29 秒，关联编译 2m10s；未重跑 T2.1 或其他历史用例。主工作区自审补正了 revoke 的 204 处理、登录错误提示、退出后的在途响应和审计分页固定时间窗。

尚未提供并连接部署 HTTPS/真实飞书登录环境，浏览器登录→管理→退出实测仍未验，归入 T3.3；源代码/替身入口结果不能替代真实登录。

## T2.3：本人文件与固定版本（编码及核心验证完成，浏览器运行待验）

新增历史元数据 GET `/api/v1/workspaces/:id/files/:file/versions`，默认 50/最多 100，版本号游标。沿原 WorkspaceService 校验本人/当前项目资格，具体存储只读事务内重查 enabled、owner、未归档、当前项目成员及未删除文件，再分页；没有 Admin 私人文件例外。输出 file_id/path/version/sha256/size/created_at，不含 blob 或宿主路径。原版本下载和当前版本列表合同保持。

版本表仅新增 nullable `created_at`，新上传在提交版本时写真实 Unix 秒，历史行保持 NULL；没有用升级时间回填旧版本。原始字节上传已在新用例 RED 阶段成功提交 9000/9001 字节两版本，证明 Request 原始流不受 DefaultBodyLimit 的 8192 字节 JSON extractor 限制；不新增 multipart/base64，不扩大 JSON 全局上限。

工作台提供本人 Workspace 有界选择/创建、可选项目、文件列表/历史、File 原始体上传、下载和显式确认软删除。409 保留 File、刷新版本、要求用户再次确认，不自动覆盖/重试。所选 Session 输入固定 file_id/version/target_path，服务端仍解析 hash；创建完成显示 Session ID，后续用原客户端。Artifact 按已有 ID 下载，保存/分享不新增直写入口。

可选仓库 GET 只投影远端/ref/绑定版本/发布状态，排除 credential_id/owner/秘密/宿主路径。Web 不编辑凭据/绑定；空绑定显示可直接处理文件。CLI 使用通用 JSON 接收该 GET，既有上传/下载版本与 409 映射不受影响，TUI/ACP 没有本次必须改动的共享 DTO。

唯一新增 `team_management_file_versions_are_owned` 复用真实 SQLite/TeamIngress：RED `.dsh-tmp/m4-t23-files-red.log` 为历史入口 403（预期 200），两次大于 8KiB 上传已成功；GREEN `.dsh-tmp/m4-t23-files-core.log` exit 0，1 passed/0 failed，0.37 秒，关联编译 4m38s。覆盖 A 的两版本/分页、B 与另一 Admin 404、当前版本不变、冲突与旧字节下载/软删除，以及仓库 GET 空状态/安全字段。未重跑 T2.1/T2.2。

构建前确认无 Cargo/rustc/link/service-test 运行，仅删除上一轮已结束的 `zen_agent_service-f3662b1054e0c22a.pdb`（640454656 字节），验证绝对路径属于本仓库 target/debug/deps，余量恢复约 1.57GiB。未递归清理、未删除测试程序或依赖。

本机 Node/Python 均未安装 Playwright，不为本项新装框架。真实浏览器文件操作及容器 Session 准备待部署 T3.3，不能以 HTTP fixture 冒充浏览器或真实 Docker 验收。

主工作区自审确认新查询在同一只读事务中校验当前 scope 后分页，仓库 GET 删除敏感标识不修改内部绑定 DTO/执行流程，上传保持原始流限额，固定输入不会随新版本漂移。JS 语法及改动空白检查通过；未发现本次必须同步修改的 CLI/TUI/ACP 合同。

## T3.1：只读存量盘点（编码、核心及 CLI 关联检查完成，真实盘点/备份待验）

新增 host-only `team-data scan --config --output`，不使用正常可写连接/迁移/Runtime，不解析模型或飞书秘密。显式配置拒绝进程路径覆盖，沿正常服务路径语义定位真实核心库及独立 access（含保留的 disabled mobile 配置）；代码核对 providers 当前与核心库共用连接，在报告 roles 中明确，不虚构独立库。核心 fenced 目录、持久 file-bytes/候选、UserId 私有目录、Session 实际 working_directory 及配置语义索引根纳入文件清单。

SQLite 每库一个只读事务，有界 16 行读取生成表/记录摘要、数量、键/引用、owner/项目、记录字节与可确认文件逻辑字节；文件流式 SHA256/长度及前后元数据检查。旧正文、blob 原文、凭据不写报告。缺表/不可读 schema 有固定问题与 null 计数，缺失源直接失败，不能冒充零行。文件根缺失明确标记 missing。多库/文件没有跨源原子快照保证，正式清单需停写窗口。

旧证明按原 `OwnerKey` 规范对象序列化 hash 校验，`legacy_owner` 紧凑/带空白三元组归一再判唯一；不同 instance 不因 subject 相同合并，映射多目标为冲突，目标停用/未知不算可证明。来源记录缺少可校验 tuple 的裸 hash 不直接认定证明；Session/输出依赖记录保留原键/摘要，scan 不回填 owner、不改变可见性。current_owner 只表示当前字段引用启用 UserId，不代表聚合迁移/开放门已通过。

报告拒绝覆盖和写入扫描文件根；Unix 0600，Windows 在 CREATE_NEW 时设置 owner-only protected DACL。报告在主机私有目录留存，不进仓库/Web。

唯一 adapters 用例 `scan_preserves_source_and_reports_ambiguous_owners` 使用真实核心/access 双库：RED `.dsh-tmp/m4-t31-scan-red.log` 为预期未实现错误。初次 GREEN 运行发现 Windows canonical 路径祖先检查错误；调用栈及 0.47 秒最小路径诊断确认 VerbatimDisk prefix 的 has_root=true 但自身不可打开（os error 1），改为跳过 Prefix 组件、从 RootDir 检查，未放宽实际祖先/重解析点检查。失败与修复日志分别 `.dsh-tmp/m4-t31-scan-core.log`、`m4-t31-scan-core-fixed.log`、`m4-t31-scan-failure-trace.log`、`m4-path-probe.rs`，全部留本地。

最终 `.dsh-tmp/m4-t31-scan-core-prefix.log` exit 0，**1 passed/0 failed，0.50 秒**，关联编译 44.83 秒。验证源 DB/文件字节不变、完整三元组证明/未知/冲突、空表明确零行、文件散列/字节、受保护新报告与拒绝覆盖、缺源拒绝且不创建。命令使用单 `-j1 --locked --offline` 和 adapters 包测试 debug=0，未运行其他目标。构建前仅清除上轮已结束的服务 PDB（550014976 字节），无递归缓存清理。

新增 [M4 部署运行说明](m4-deployment-runbook.md) 引用原 M3 停写/SQLite backup API/同窗文件备份/独立根恢复规范。**尚未取得真实部署清单、实际备份或恢复证据，不能给出“无需真实迁移”结论**；T3.1 运行出口保持未验。

`cargo check -p zen-agent-service --bin zen-agent-service --no-default-features -j1 --locked --offline` exit 0，1m14s，日志 `.dsh-tmp/m4-t31-cli-check.log`；只检查新增 CLI 与关联库，不链接完整服务、不以此替代 T3.4 最终默认 features/all-targets 回归。新文件 rustfmt、改动空白检查通过。主工作区自审已核对无可写源连接、无启动恢复/归属回填、tuple 归一与 hash、缺源/不可读表显式失败、报告新建 ACL 及实际路径基准；不使用子代理。
## T3.2：提议与本人确认（本节为先前提交记录，后续 apply 见下节）

已新增 `team_data_migration_issues`：源库/表/行唯一键、源项摘要、依赖集合及摘要、问题分类、状态、目标/管理员/确认用户、有效期与处理结果。源正文、凭据不进入此表。提议重新只读盘点，与报告的实际源项、完整旧证明和文件摘要逐一比较；按共享资源引用及旧 owner 组保守合并依赖集合，不以用户/项目身份作为资源连接边。已登记用户的现有数据（包括停用用户）不能被认领转走。只对记录元数据进行提议，未修改源归属或文件字节。

`claim_requires_target_confirmation_and_keeps_unknown_hidden` 使用真实 fenced 核心库和真实 access 库。初次导出修正后 RED `.dsh-tmp/m4-t32-claims-red.log`：`team.data.claims_not_implemented`，1 failed，0.42 秒。首次 GREEN 尝试 `.dsh-tmp/m4-t32-claims-core.log` 因夹具使用普通 runtime 连接而缺审批 authority 表，被 `inventory_unresolved` 拒绝；仅给失败用例补充问题断言定位，`.dsh-tmp/m4-t32-claims-diagnosis.log` 显示缺 `scoped_approval_requests_v1`。改为真实 `connect_v0200_fenced` 初始化夹具，未放宽盘点拒绝规则。

修正后 `.dsh-tmp/m4-t32-claims-core-fixed.log` exit 0：**1 passed / 0 failed，1.88 秒**，关联编译 47.98 秒。覆盖管理员当前权限、目标本人列表、管理员/其他用户拒绝代确认、错误摘要、审计触发失败回滚、重复提议保留确认、更换目标清旧确认、停用/过期拒绝、源变化拒绝旧报告，以及确认前本人 Session 查询不可见、普通开放门拒绝。没有重跑已通过的 T3.1 盘点用例。

维护连接只打开已有模式并安装迁移问题表，不运行普通 schema/bootstrap/recovery。host-only propose 从环境变量引用取得原 Zen 管理员 Token，认证后事务重查角色；不会信任命令行 UserId 或代填确认。serve-confirmations 使用原 profile 锁、原认证 HTTP 监听地址和原飞书登录，路由只含登录/退出、me、本人认领及三个固定 Web 资源。工作台维护导航仅显示认领，普通模式可显示同一认领入口。未知 schema/源项仍失败关闭。

维护路由边界 RED `.dsh-tmp/m4-t32-maintenance-red.log`：装入原普通 router 后 `/api/v1/workspaces` 返回 200（预期 403），1 failed，0.36 秒，关联编译 4m48s。实现专用路由后 `.dsh-tmp/m4-t32-maintenance-core.log` 在非法确认字段的状态码断言失败：Axum 已拒绝并返回标准 422，测试原写 400；计划没有约定必须返回 400，因此保留原行为，将断言修正为 422，没有放宽字段拒绝。

最终 `.dsh-tmp/m4-t32-maintenance-core-fixed.log` exit 0：**1 passed / 0 failed，0.32 秒**，服务库关联编译 46.28 秒。覆盖误装普通依赖仍拒绝文件/用户/项目/策略/Session/gRPC 路径、只显示本人提议、Admin 不能代确认、拒绝客户端 target、匿名/停用 Token 拒绝、静态页和原设备确认页可达，以及维护 me/health 标记。新增 CLI 实现亦被该服务库编译覆盖；未链接/启动完整服务，未另跑历史目标。复验前确认无构建/测试运行，仅移除已结束 RED 的单个服务 PDB（551817216 字节，绝对路径核验位于本仓库 target/debug/deps），沿用缓存清理授权。`node --check` 和改动空白检查通过；真实浏览器登录仍留 T3.3。

依用户要求在主工作区自审，未使用子代理；核对维护路由白名单、Host/Origin 与当前身份复用、JSON 严格字段、实际管理员来源、现有用户不可转移、摘要/目标变化后的确认失效和事务审计。没有新增迁移管理平台、秘密编辑器或通用权限模型。

**截至本节提交，尚未实现 apply、跨库中断重入、完整依赖隔离后的局部开放或真实数据迁移；T3.2 未完成。** 当前普通开放门对任何迁移非 complete 集合均拒绝，因此不会把“已提议/已确认”当作已迁移放行。没有真实备份或“无需真实迁移”结论，`release_ready=false`。

## T3.2：已覆盖来源的 apply 与中断重入（进行中）

新增 host-only `team-data apply`，明确要求升级根、备份根、备份配置及备份报告，取得两个 profile 锁，不装配 Runtime/模型/通道/容器。核对根不重叠、无重解析点/硬链接、实际 Session 路径位于升级副本、独立备份 SQLite integrity、全部基线表的数量/摘要、源项及文件长度/散列。backup scan 仅将保留在备份库中的 Session 升级根前缀映射到对应备份文件目录，不改数据库内容，不回读升级文件。

来源聚合按保留的 owner/资源 ID 与依赖边处理；简单 Session/Task、记忆/历史、Workspace 文件元数据、审批及 access 记录保留原 ID、旧 tuple/hash、正文/字节和历史引用。项目文档保持已有项目与发布者，不猜为个人归属；全局审批/记忆 schema、retention 配置表继续进入表级清单，但不生成个人认领项。默认 Workspace 幂等建立，旧未决审批终止、grant 撤销，Task 非终态取消，不重放执行或新建 Git 绑定，未清空配额账本或已有内容。

提议、确认和 apply 的源行摘要与文件载荷绑定；SQLite/WAL/SHM/journal 原始文件散列不作行归属证明，避免合法登录/审计提交和 SQLite snapshot 布局变化使确认失效。核心库先持久化关闭标记，再建立 access 屏障；access 逐源项事务持久化结果摘要，核心依赖集合与完成审计同事务。中断保留 needs_review 和屏障，重入核对原摘要或完成摘要后续做；最终引用及普通开放门核对后才释放屏障，不声称跨 WAL 原子提交。

初始 apply RED `.dsh-tmp/m4-t32-apply-red.log` 为未实现行为，1 failed，2.09 秒。首次实现 `.dsh-tmp/m4-t32-apply-core.log` 中认领用例通过、迁移用例被原 `tasks_execution_immutable` 正确拒绝（SQLite 1811）。初次临时移除 Task 保护的补丁因未展示恢复路径，被自动审批审查拒绝，未执行。随后用独立临时 SQLite/WAL 的双连接小检查证明 BEGIN IMMEDIATE 中原样恢复后 COMMIT、失败 ROLLBACK 均保留原触发器，且并发 writer 拒绝；再通过完整补丁在同一事务内校验原触发器、临时移除、提交前原样恢复，自动审批接受。正常执行触发器定义未改，fixture 验证成功后普通 owner 更新仍拒绝，核心审计失败同时回滚 owner 与触发器。

`.dsh-tmp/m4-t32-apply-guard-core.log` 的 `unresolved_claims` 经唯一失败用例内来源分类断言定位为全局 `knowledge_feedback_retention`、`memory_reliability_metadata` 被误归私有来源；诊断日志 `.dsh-tmp/m4-t32-apply-project-diagnosis.log`。只排除这两个已核对配置表的个人认领，表级计数/摘要仍保留。后续 `.dsh-tmp/m4-t32-apply-core-fixed.log` 到达 Session 读取，暴露 fixture 缺必填 authorization_root；补齐真实绝对目录，并据此修正独立备份扫描的目录读取路径，没有放宽 Session 必填或根边界。

`.dsh-tmp/m4-t32-apply-and-claims-core.log` exit 0：两个直接受影响用例通过，4.36 秒，关联编译 45.73 秒。自审补齐全部备份表摘要和释放屏障前普通开放门核对后，`.dsh-tmp/m4-t32-apply-final-core.log` exit 0：**2 passed / 0 failed，5.74 秒**，关联编译 44.99 秒。覆盖真实双库、第一条 access 写入后失败仍不可下载、核心审计失败回滚、重入及再次幂等运行、原 ID/Task 输入/字节/项目共享关系、审批终态与 grant 撤销；另一用例覆盖确认前 apply 拒绝、本人确认后应用及他人仍不可读。T3.1 和其他历史目标未重跑。

`cargo check -p zen-agent-service --bin zen-agent-service --no-default-features -j1 --locked --offline` exit 0，1m34s，`.dsh-tmp/m4-t32-apply-cli-check.log`，新 Scan 参数及 Apply CLI 关联检查通过。原 no-default-features 警告保留；未链接完整服务、未重跑维护 HTTP 用例、未运行默认 features/workspace 回归。

主代理自审还补出确认后权威身份映射变化的反例，`.dsh-tmp/m4-t32-claim-binding-red.log`：旧确认仍可应用，1 failed，2.49 秒。在未完成集合的 apply 事务中添加与原报告一致的完整身份表摘要核对，映射变化拒绝沿用旧确认；自动证明核对保持。最终 `.dsh-tmp/m4-t32-identity-bound-core.log` exit 0：**2 passed / 0 failed，6.93 秒**，关联编译 1m07s。仅复验这两个直接受影响用例，没有扩展矩阵。该修正只改 adapters 私有实现和原用例，公开 CLI 接口及装配不变，已有 CLI 编译结果继续作为对应接口证据，不额外重复服务构建。

最终 `node --check bins/zen-agent-service/assets/team/app.js` 与改动空白检查通过。自审已核对身份变更拒绝、当前目标 enabled、完整备份表/文件、事务触发器恢复、失败屏障、每库进度和正常开放门；未使用子代理。构建前移除已结束维护路由测试的单个服务 PDB（642953216 字节），确认无构建进程且路径位于本仓库 target/debug/deps，沿用此前清理授权；本轮未递归清理缓存或业务目录。

**截至功能提交 `f40b2c41` 的限制：T3.2 整体仍未完成。** 未知/冲突或未覆盖索引、知识、后台运行状态/仓库恢复等继续使整个升级副本关闭，尚未实现完整隔离后的局部开放。现有配额内容保持，不等同实际账实对账；未取得真实存量清单、备份、独立根完整恢复或“无需真实迁移”结论。T3.3–T3.5 依赖真实环境/既有出口，未启动 Docker、飞书、Git 写入或团队试点，`release_ready=false`。

## 当前范围收口与 T3.3 交接（2026-11-15，运行验收后置）

在功能提交 `f40b2c41` 后，用户明确“按建议后置，继续推进计划”：细粒度隔离后局部开放等真实盘点后再按必要范围补齐，当前未知/冲突继续整副本关闭。随后用户说明飞书尚未准备好，并要求团队部署验收配置后置。此前 T3.2 因局部开放未实现而保留的编码阻塞，据此调整为当前最小范围编码/核心完成；真实迁移/配额账实/完整恢复及旧阶段出口仍未通过，不修改前面历史日志结论，不添加忽略开放门的能力。

本轮只读核对本机环境：Docker context 为 `default` 和 `desktop-linux`，均为 Windows named pipe；这不能证明已有资源充足的外部 Linux 验收节点。E 盘余量约 1.3GiB，物理内存约 15.2GiB、空闲约 6.0GiB；未以此启动全量构建、Docker 或负载测试。普通文件枚举未发现团队配置，补查 ignored 文件后找到个人 `.zen-agent/service.json`，仅投影非秘密字段确认无团队 auth、飞书及 Session 容器配置，未输出秘密、未改该 profile，未将其当作团队部署清单。

按最新安排整理 [部署说明](m4-deployment-runbook.md) 和 [当前开发交接记录](m4-acceptance-report.md)：将可复用证据、后置事项和恢复顺序映射到 TP01–TP07。M2 的真实无 Git 文件/容器闭环及 T4 组合证据直接引用；M2 T5 固定候选 push/冲突/中断对账未验项、M3 实际计量/停止/完整恢复、飞书/浏览器真实认证继续保留。只完成文档交接，不把报告草稿计为 T3.5 试点或最终验收完成。

此次不改功能代码、不运行 Cargo、不重复已有核心测试；没有建立假团队配置、伪造 token、启动静态替代服务或新增验证框架。待实际配置/节点就绪，再执行真实清单、独立备份/恢复和各运行缺项；T3.4 默认 features/all-targets 检查及唯一一次工作区回归、T3.5 团队试点仍按原门槛等待，`release_ready=false`。

仅对六份交接文档执行本地引用检查，43 个引用目标均存在；改动空白检查通过。当前文档自审确认：用户指定的后置项与必须补齐的运行出口分开记录，未勾选真实验收通过，不因飞书未准备而阻止未来已具备环境的独立恢复项。
