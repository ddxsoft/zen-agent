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
