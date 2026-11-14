# v0.23 M3 实施记录

分支：`v0.23-m3`；起点：`9e45f422`。主工作区顺序执行，不使用子代理。当前改动尚未提交。

## T1.1 风险策略（编码及必要核心验证完成）

2026-11-14 已写入：

- `ToolRiskClass`、`ToolApprovalMode` 及可选策略事实；未知注册风险拒绝，保留原 sandbox 能力风险类型。
- 严格 TOML 五级决策、64KiB 上限、内容 SHA-256 revision；覆盖只允许拒绝或 R3→R4，不支持热更新。
- 内建及 Skill/Plugin/MCP 的可信风险元数据，后端最低等级；远端 MCP 不能因 readOnly 降为 R0，原 mutation grant 校验保留。
- 团队服务固定读取 profile 目录 `risk-policy.toml`，团队评估优先于旧特判；本地单用户保留静态策略。
- 团队 R1 保存直接执行，但先走现有 `freeze_workspace_approval` / `freeze_save_input`，保留 CAS、鉴权和固定字节校验。
- 策略事实纳入原有审批 binding、摘要与事件，批准和消费时拒绝旧 revision；沿用原子 Once 账本。
- 两个表驱动核心用例；已有保存 fixture 改为检查无弹窗及字节保留；已有审批用例补版本变化拒绝断言。相关团队 fixture 显式传入模板路径。
- 自审发现动态 MCP/Session 工具在启动包装器后合并，已通过同一 `PolicyEvaluatorPort::registered_risk_class` 投影最终目录，保留后端下限、R4 覆盖及 MCP grant 的风险升级。单用户默认投影不改原有元数据，不加载第二份策略。

T1.1 阶段边界：当时 R2 仍由既有 Once 路径执行；Session grant 的后续实现见下方 T1.2。T2.1 完成前 R4 明确拒绝，不能走本人批准。

## 验证记录

- 曾启动 `cargo test -p zen-agent-adapters --test team_risk_policy -q -j1 --locked --offline -- --test-threads=1`，仍在依赖编译阶段，随后系统断电、会话不可恢复；未取得测试结果。
- 随后的定向 `cargo check -p zen-agent-adapters --test team_risk_policy -q -j1 --locked --offline` 在启动 tokio 的 rustc 子进程时返回 Windows 错误 19（介质受写入保护，never executed），退出码 1。这是环境错误，不能当作新用例已正确验证缺失行为，也不能记为通过。
- 用户报告两次突然黑屏断电；当时 E 盘查询仅约 1.89GiB 可用。根因尚未锁定，曾暂停 Cargo/Docker，仅继续编码。
- 2026-11-14 用户明确表示“可以编译和测试验证了”，恢复 T1.1 定向核心验证。仍保持单 Cargo、`-j1`、`--test-threads=1`，M2 验证后置，不自动启动 Docker/live 验收。
- 已对新增评估器和核心用例运行独立 `rustfmt`，退出码 0；只证明解析和格式化成功，不代表类型检查或功能通过。

本轮只运行 T1.1 受影响用例：`team_risk_policy`、已有 `team_workspace_files::deliver_save_and_publish_preserve_fixed_bytes` 及扩充的审批版本检查用例；生产装配再做必要包级检查。不启动 M2 live 验收，不提前执行全量回归。

### 本轮实际结果

1. `cargo test -p zen-agent-adapters --test team_risk_policy -j1 --locked --offline -- --test-threads=1`：**退出码 0，2 passed / 0 failed**，构建耗时 14m05s，测试耗时 0.01s。包含 domain、ports、core、adapters 的实际依赖编译，不能扩大为 app/service 已编译。两个用例为 `table_driven_r0_r4_decisions`、`unknown_missing_downgrade_and_bad_toml_rejected`。仅报告已有 `verify_root` 死代码及 session worker `pid` 未使用警告，未顺带修改。
2. `cargo test -p zen-agent-app --test team_workspace_files deliver_save_and_publish_preserve_fixed_bytes -j1 --locked --offline -- --exact --test-threads=1`：**人为停止，退出码 1，未取得测试结果**。启动时 E 盘仅余 457777152 字节（约 437MiB），停止后为 359018496 字节（约 342MiB）；尚在依赖编译阶段。按资源异常约束停止本次 Cargo 及其编译器，不将此记为代码失败或用例通过，不自动重试。
3. 截至上轮暂停时，扩充的审批版本检查用例、app/service 包级检查尚未启动；此时不能将 T1.1 标为完成。恢复后的真实结果见第 7–10 项。
4. 兼容 CRLF 的 `git diff --check` 退出码 0。只读统计现有 `target/debug`：deps 约 2.79GiB、incremental 约 1.26GiB、build 约 0.14GiB；未清理或移动缓存，未修改全局 Cargo 配置。后续先确定构建空间，已通过且未受修改影响的策略用例不重跑。
5. Cargo 停止后，对尚未编译的 20 个 app/service 改动 Rust 文件逐一执行 `rustfmt --edition 2021 --emit stdout --config skip_children=true`（输出丢弃、不改文件），全部退出码 0。此结果只证明语法解析成功，不代替类型检查和功能验证。
6. 用户授权清理 E 盘缓存后，仅清理旧 `.dsh-target/debug`，实际释放 18112045056 字节（约 16.9GiB），剩余 18471059456 字节（约 17.2GiB）；当前 `target/debug` 保留。清理前后 Git 状态、已跟踪差异与新增代码/文档哈希一致，报告位于 `.dsh-tmp/e-drive-cache-cleanup-20261114.json`。随后收到“继续”，恢复第 2 项剩余验证；第 1 项未受修改影响，不重跑。
7. 恢复第 2 项同一命令：**退出码 0，1 passed / 0 failed**，编译 4m54s、测试 2.27s。只运行 `deliver_save_and_publish_preserve_fixed_bytes`，其余 6 个用例过滤；R1 无审批、固定字节、CAS 和 R3 Once 正/反路径通过。本地 fixture 未启动 Docker。
8. `cargo test -p zen-agent-app --lib m0_review_distinct_model_calls_have_independent_requests -j1 --locked --offline -- --test-threads=1`：**退出码 0，1 passed / 0 failed**，其余 263 个用例过滤。包含旧 revision 的批准/消费拒绝，未运行整套 lib 回归。完整日志：`.dsh-tmp/m3-t11-policy-revision-test.log`。
9. 目录一致性反例 `merged_catalog_uses_the_admission_policy_risk`：修复前 **退出码 101，1 failed**，实际目录为 `ReadWorkspace`、预期为 `SensitiveShared`；修复后同一过滤命令 **退出码 0，1 passed / 0 failed**，其余 264 个用例过滤。覆盖合并目录与 Session 目录同准入策略等级一致。日志：`.dsh-tmp/m3-t11-catalog-{red,green}.log`。
10. `cargo check -p zen-agent-service --no-default-features -j1 --locked --offline`：**退出码 0**，耗时 4m00s，包含 app/http/proto/service 实际装配。未启用本次未改动的 local-embeddings 扩展，不代表默认 features、发布链接或真实运行验收通过；M1/M2 后置项保持原状态。日志：`.dsh-tmp/m3-t11-service-check.log`。
11. 按用户要求自审，不使用子代理；`git diff --check` 通过。未提交、未推送、未部署。已有未使用导入/方法警告不在本轮顺带清理。

## T1.2 R2 Session 授权（编码及必要核心验证完成）

2026-11-14 已写入：

- 复用现有 scoped requests、grants 和密封输入，不增加表。新增明确的 `session_container_program` 配置身份，不冒充已退役的 one-shot 快照。
- 配置摘要绑定 owner、Workspace、Session、当前策略 revision、工具族/可信安装描述、镜像和完整容器配置、固定挂载/网络/env/资源合同及 stdio 配置/trust。stdio 按服务器配置成族，其他程序保持各自注册描述。
- R2 提供 Once/Session、默认 Session，grant 上限 28800 秒；R3 保持 Once，团队仍不开放 ExactRule 或旧 remembered decisions。
- 独立的 `consume_session_program_request` 在同一 SQLite 事务重查 owner/用户资格、Session 状态、breaker、配置覆盖与原 grant TTL，记录本次 Approved/Consumed。每次调用均有独立请求和密封参数，只有成功消费返回执行输入；通用 Once 消费未放宽。
- 执行边界重算配置摘要；重启可读取有效持久 grant，但不重放已消费调用。新请求不会刷新原 grant 的有效期。
- ACP 仅对服务端 R2 标记提供 Session 选项，显式传递所选 scope 并核对返回 scope；CLI 既有 `--scope session` 可直接使用。TUI 采用服务端 Session 默认值，显示固定执行范围；原 Shell Once 的命令审阅要求保留，后续元数据加载不覆盖用户的拒绝选择。

### 核心验证及资源记录

1. 新增集中用例 `team_governance::r2_session_grant_reuses_only_the_same_owner_session_and_configuration`。最小实现前 **退出码 101，1 failed**，失败点为缺少 Session 合法范围；补齐实现后 **退出码 0，1 passed / 0 failed**。随后加入重启、并发消费和策略 revision 变化检查，同一用例仍 **退出码 0，1 passed / 0 failed**，测试耗时 2.35s。使用 SQLite 与有界容器替身，未启动 Docker；这次通过早于最终客户端摘要调整，最终复验另行记录。日志：`.dsh-tmp/m3-t12-session-grant-{red,green,core}.log`。
2. ACP 首次定向测试因开发依赖启用服务默认 local-embeddings，构建期间 E 盘降至约 1.6GiB，**主动停止、退出码 1，未取得测试结果**。未发生本轮已知断电，不将磁盘不足推断为历史断电原因。日志：`.dsh-tmp/m3-t12-acp-core.log`。
3. 确认无 Cargo/rustc/link 占用、缓存路径在工作区内、无 reparse point 和已跟踪文件后，沿用用户的缓存清理授权，仅删除 `target/debug/incremental`。实际释放 **9736335360 字节（约 9.1GiB）**，可用空间恢复至 **11404627968 字节（约 10.6GiB）**；未删除 `target/debug/deps` 或源码/数据。
4. 调整 ACP/TUI 的服务开发依赖为 `default-features = false`，避免审批用例带入无关 local-embeddings；仅本轮 Cargo 进程设置 `CARGO_INCREMENTAL=0`，不修改全局配置。资源条件调整后重新安排定向验证。
5. `cargo test -p zen-agent-acp --test permission_mapping_smoke -j1 --locked --offline -- --test-threads=1`：**退出码 0，6 passed / 0 failed**，构建 5m30s。服务作为开发依赖完成实际编译，未再重复执行服务包级 check；此结果不代表默认 local-embeddings 功能或服务真实运行通过。日志：`.dsh-tmp/m3-t12-acp-bounded.log`。
6. 自审对照本地 ACP 协议定义：`AllowAlways` 表示客户端记住选择，因此 Session 选项改用 `AllowOnce` 确认这次 grant 创建，Session/TTL 仍由服务端约束。新增断言第一次编译因测试引用未带 `schema::v1` 而报 E0433，修正引用后同一目标 **退出码 0，6 passed / 0 failed**，构建 14.74s。日志：`.dsh-tmp/m3-t12-acp-final{,-fixed}.log`；最终结果以 `-fixed` 为准。
7. `cargo test -p zen-agent-tui-app --test approval_reducer_smoke session_program_approval_defaults_to_session_without_relaxing_shell_once_review -j1 --locked --offline -- --exact --test-threads=1`：**退出码 0，1 passed / 0 failed，19 filtered out**，构建 6m17s。随后只运行受影响的 `--lib approval_safety_tests`：**退出码 0，3 passed / 0 failed，6 filtered out**，构建 11.85s；包含真实 typed 投影、非本地 R2 有界例外、未知/ExactRule 拒绝及原 Shell Once 命令审阅限制。日志：`.dsh-tmp/m3-t12-tui-{reducer,safety}.log`。
8. 最终后端复验（含新增错误工具族反例）首次 **退出码 101，1 failed**，错误为 `exact approval presentation does not match execution binding`。根因是新增客户端执行范围摘要时遗漏 `execution_plan_digest`；已补回该字段，保留原精确绑定校验，不降低消费边界。修复后 `cargo test -p zen-agent-app --test team_governance -j1 --locked --offline -- --test-threads=1` **退出码 0，1 passed / 0 failed**，构建 1m22s、测试 1.56s。覆盖同配置复用、独立消费、重启不重放、跨用户/Session/工具族拒绝、配置/revision 变化、显式 Once 及并发一次取权。日志：`.dsh-tmp/m3-t12-session-grant-final{,-fixed}.log`；最终结果以 `-fixed` 为准。
9. 上项构建后 E 盘约余 2.3GiB。确认无编译进程、`target/debug` 为工作区内真实目录后，使用 `cargo clean -p zen-agent-app --profile dev --target-dir E:\taiyi-soft\zen-agent\target --locked --offline`，仅清理应用包可再生调试产物（Cargo 报告 76 个文件），实际释放 **5299863552 字节（约 4.9GiB）**，可用 **7805472768 字节（约 7.3GiB）**。保留基础依赖缓存、release 与业务数据；随后只重跑上项受修复影响的核心用例。
10. `cargo test -p zen-agent-app --test team_workspace_files deliver_save_and_publish_preserve_fixed_bytes -j1 --locked --offline -- --exact --test-threads=1`：**退出码 0，1 passed / 0 failed，6 filtered out**，构建 6.18s、测试 1.46s。本次审批范围分支有修改，因此定向复验其 R3 Once、拒绝 Session 与固定字节路径；未重跑无关策略/目录用例。日志：`.dsh-tmp/m3-t12-once-regression.log`。
11. T1.2 最终定向结果合计 **12 passed / 0 failed**（后端核心 1、R3 回归 1、ACP 6、TUI 4）。CLI 沿用已有显式 Once 默认及 `--scope session`，未改动也未重复测试。服务已在第 5 项编译；后续只补 app 摘要字段，未变更服务接口/投影，因此不重复服务检查或客户端用例。主工作区自审及兼容 CRLF 的 `git diff --check` 通过，未提交/推送/部署；Docker/live、默认 local-embeddings、M2 后置项和 M3 阶段出口均不据此标为完成。

## T2.1 R4 项目路由与统一决定接口（编码及必要核心验证完成）

- 沿用同一 scoped request，幂等增加 `approver_route`、`target_project_id`；目标从服务端密封的文档/仓库发布对象提取，不借用私有 Task 的项目归属。路由与目标写入同一性比较及不可变约束。
- 决定者按目标项目当前 enabled Maintainer 鉴权且不得是 owner；消费阶段重查原 owner 及批准者。续跑恢复 owner 身份，保留原 Task/Session 私有读取边界；批准者只收到决定状态。
- 增加单条脱敏审批摘要 RPC 与公共客户端调用，取消 RespondApproval 的 owner Task 读取前置检查，改由统一审批决定入口鉴权。添加维护者及精确 provider 身份查询，供 T2.2 使用。
- R4 核心反例最初因准入层直接拒绝发布而失败（退出码 101），日志 `.dsh-tmp/m3-t21-route-red.log`。实现后的第一次核心验证编译通过，但 INSERT 新字段附近多出右括号，SQLite 报 `near "?": syntax error`（退出码 101）；已修正。日志 `.dsh-tmp/m3-t21-route-core.log`。新增核心权限反例后的结果另记，不把编译通过视为验收通过。

### 核心验证记录

1. 新增反例后第一次编译遇到两处测试引用错误：Task 的项目归属存于 SQLite、不是 `TaskRecord` 字段；消费端口实际名称为 `consume_policy_tool_request`。已按现有接口修正，未修改生产接口迎合测试。日志 `.dsh-tmp/m3-t21-route-core-fixed.log`（退出码 101）。
2. `cargo test -p zen-agent-app --test team_governance -j1 --locked --offline -- --test-threads=1`：R2 核心 **1 passed**；R4 为 **1 failed**，原因是测试把文档路径当作读取接口要求的 document ID。日志 `.dsh-tmp/m3-t21-route-core-final.log`（退出码 101）。后续只复验失败的 R4，不重复 R2。
3. R4 改为读取 owner 工具结果中的真实文档 ID 后，已走通发布；随后取消分支与刻意保留的撤权待批请求共用 Session，得到 `prompt.turn_busy`（退出码 101）。将取消分支放入另一个有界 Session，保留原 turn 互斥规则，不为测试放宽生产行为。日志 `.dsh-tmp/m3-t21-route-core-green.log`。
4. `cargo test -p zen-agent-app --test team_governance r4_publication_requires_another_target_maintainer_and_executes_as_owner -j1 --locked --offline -- --exact --test-threads=1`：**退出码 0，1 passed / 0 failed，1 filtered out**，构建 7.81s、测试 1.23s。覆盖密封目标与私有 Task 项目不同、脱敏摘要、owner 自批/错误项目 Admin/停用/无其他维护者/Session scope 拒绝、合法维护者批准、owner 固定字节发布、私有 Artifact 仍不可读、精确 provider 查询、消费前维护者撤权及 owner 取消。日志 `.dsh-tmp/m3-t21-route-core-green-fixed.log`。
5. `cargo test -p zen-agent-app --test team_approval_authorization team_execution_requires_current_owner_through_once_and_resume -j1 --locked --offline -- --exact --test-threads=1`：**退出码 0，1 passed / 0 failed**，构建 5.17s、测试 1.55s。原 owner/跨用户/Admin/Once/当前资格与恢复边界保持。日志 `.dsh-tmp/m3-t21-owner-once-regression.log`。
6. `cargo check -p zen-agent-service -p zen-agent-cli --no-default-features -j1 --locked --offline`：**退出码 0**，首次 2m14s，包含新 RPC、公共客户端、TUI 依赖及服务实际装配；补入 CLI `zen ops approval inspect <request_id>` 后，同一范围最终 **退出码 0**，4.04s，仅重新检查 CLI。日志 `.dsh-tmp/m3-t21-service-client{,-final}-check.log`。
7. CLI 单包检查发现已有 `workspace_storage` 模块未受 `full` feature 门控，精简客户端编译因缺少 `tokio/uuid/sandbox` 失败（退出码 101，`.dsh-tmp/m3-t21-cli-inspect-check.log`）。HEAD 中该模块本已无门控；本轮仅补一行 `#[cfg(feature = "full")]`，不额外启用运行时依赖。full 服务的模块内容不变，未因此重复后端测试。
8. 修正后 `cargo check -p zen-agent-cli --no-default-features -j1 --locked --offline`：**退出码 0**，18.71s，包含最终 inspect 入口、公共客户端与 TUI 依赖的独立装配。日志 `.dsh-tmp/m3-t21-cli-inspect-final-check.log`。
9. 本单元去重为 **3 个核心用例 passed / 0 failed**（R2、R4、原 owner 权限各 1）；主工作区顺序自审、兼容 CRLF 的 `git diff --check` 通过。E 盘约余 5.2GiB，未启动 Docker、飞书、M2 后置验证或全量回归，未提交/推送/部署。既有 adapters/app 警告未顺带清理，默认 local-embeddings 和真实运行仍未验收。

后续 T2.2、T3.1 的编码及核心验证结果见各节；M3 整体和真实运行验收未完成。部署说明见 [M3 runbook](m3-governance-runbook.md)。


## T2.2 飞书审批卡片（编码及核心验证完成）

- 增加仅发送/更新的 `ImApprovalCardPort`、同一 Feishu profile/密钥/tenant token 的 JSON 2.0 传输，以及 SQLite 卡片关联。关联表另外保留不可变的初次发卡请求版本 `request_updated_at`，避免终态补更新覆盖动作版本；legal scopes 和 expires_at 用于生成明确的批准按钮。
- `card.action.trigger` 归一化为独立审批动作，校验 schema、令牌、应用/租户、加密签名三个必需头及微秒时间窗。兼容官方根级 `context.open_message_id` 与原计划的嵌套位置；同时存在时必须一致，仍须匹配落库消息 ID、nonce 和原请求版本。
- 点击身份只来自验签后的精确 `(app_id, tenant_key, operator.open_id)`。R2/R3 收件人为 owner，R4 为目标项目当前其他 enabled Maintainer；其他应用/租户身份不作为收件路由。缺少/歧义身份记投递失败。
- 回调只做有界预检并返回 toast；后台调用已有统一审批入口，携带原请求版本。CLI 与卡片竞争同一原子消费权，续跑保持原 owner。原子决定后才写回执，终态重复点击不再次进入模型；回执写入的并发唯一键冲突通过重查收敛。
- 复用审批到期维护循环发卡/补更新。发送前预留关联；结果不确定及重启遗留的无消息 ID 预留不自动重发。已知消息 PATCH 失败仅记投递错误，下一轮补更新，不撤销决定或重做外部副作用。

### 验证过程（仅本单元定向用例）

1. 反例 `feishu_approval_action_is_verified_without_becoming_chat_ingress` 在旧行为下 **1 failed / 退出码 101**，有效加密卡片进入跳过分支。日志 `.dsh-tmp/m3-t22-callback-red.log`。
2. 首次实现编译发现摘要类型没有 `validate()`；改用已有 `RedactedApprovalSummary::new` 校验其受限字段，不新增重复接口。日志 `.dsh-tmp/m3-t22-callback-green.log`（退出码 101）。修正后的协议用例 **1 passed / 退出码 0**，覆盖签名/头、token、app、tenant、微秒时间、scope、两种 context 及 challenge。日志 `.dsh-tmp/m3-t22-callback-green-fixed.log`，构建 2m16s、测试 0.01s。
3. 新卡片/CLI 核心用例首次由于夹具创建第三个并行 Session 触发 `session.container_capacity`；按既有 API 关闭每轮 Session 容器，不放宽生产容量。日志 `.dsh-tmp/m3-t22-cards-core.log`（退出码 101）。修正后 **1 passed / 退出码 0**，测试 2.29s；包含卡片与 CLI 并发、卡片单独决定、重复/转发/nonce 拒绝、发送不确定不重发、更新失败保留已消费决定及补更新。日志 `.dsh-tmp/m3-t22-cards-core-fixed.log`。随后补入其他应用身份不能收卡、仍可用 CLI 拒绝的断言，最终结果另记。
4. R4 用例增加当前维护者发卡、多收件人和撤权点击；首次因新增精确 Feishu 身份与旧裸 open_id 夹具重复，旧身份数量断言失败。已保留精确身份并用它核验 provider 查询，不改变生产身份规则。日志 `.dsh-tmp/m3-t22-r4-routing-core.log`（退出码 101）。
5. 真实传输合同用例首次为新夹具 ID `String`/`&str` 类型错误，日志 `.dsh-tmp/m3-t22-card-wire.log`（退出码 101）。修正后 `cargo test -p zen-agent-adapters --lib channels::feishu_approval_card::tests::approval_cards_use_json2_callback_buttons_and_same_app_patch -j1 --locked --offline -- --exact --test-threads=1`：**1 passed / 退出码 0**，构建 29.17s、测试 <0.01s。核验 POST open_id/interactive/content 字符串、schema 2.0、update_multi、Once/Session callback 按钮、摘要转义，以及同应用/token 的 PATCH 终态无按钮。日志 `.dsh-tmp/m3-t22-card-wire-fixed.log`。

6. HTTP 核心用例先走通合法卡片批准和终态重复点击，随后新增的“根级正确 token 不能替代错误 header.token”反例 **失败（200/400，退出码 101）**。构建 6m24s、测试 1.04s；日志 `.dsh-tmp/m3-t22-http-bridge.log`。定位为通用消息 token helper 优先根级字段；仅卡片分支改为严格匹配 `header.token`，消息/challenge 原语义不变。
7. `cargo test -p zen-agent-service --no-default-features --test feishu_callback_http_smoke encrypted_card_http_bridge_decides_once_and_rejects_missing_signature_headers -j1 --locked --offline -- --exact --test-threads=1`：**1 passed / 退出码 0**，构建 4m40s、测试 1.69s。使用真实本地 HTTP listener、channeld Webhook router、原 bridge 授权/转发函数、AES/签名 verifier 与 SQLite 审批账本：合法点击生成决定并消费、重投返回终态、缺签名头/冲突 token 拒绝，响应均脱敏且合法点击 <3s。provider 发送使用真实卡片 transport + scripted HTTP；桥接 forwarder 夹具直接调用原函数，未启动 gRPC socket 或真实飞书。该命令同时编译了 service/CLI/channeld/TUI 实际依赖，不再重复 cargo check。
8. 首次服务测试补齐开发依赖后 E 盘降至约 0.65GiB，命令已结束；核验工作区绝对路径、扩展名及无占用进程后，沿用此前缓存清理授权，仅删除 12 个已完成旧测试 exe/pdb（含本轮已记录通过的临时测试可执行产物），释放约 **1.65GiB**，恢复至约 2.3GiB。源码、数据库、日志、依赖 rlib 与当前服务测试产物保留；未修改全局 Cargo 配置。后续仍单 Cargo、`-j1`、进程内 `CARGO_INCREMENTAL=0`。

9. `cargo test -p zen-agent-app --test team_governance -j1 --locked --offline -- --skip r2_session_grant_reuses_only_the_same_owner_session_and_configuration --test-threads=1`：**3 passed / 0 failed / 退出码 0**，构建 2m28s、测试 4.80s，跳过未修改的 T1.2 R2 回归。最终版本包含卡片/CLI 并发及一次执行、卡片 Session 按钮、缺少本应用身份仍可 CLI、过期卡片不可执行、更新失败保留决定与补更新，以及 R4 多收件人、当前成员撤权拒绝、合法卡片批准后按 owner 固定字节发布及脱敏 toast。日志 `.dsh-tmp/m3-t22-governance-final.log`。

本单元去重为 **5 个定向核心用例 passed / 0 failed**（应用层 3、卡片传输 1、HTTP→bridge 1）；服务相关编译由上述 HTTP 命令覆盖，不另做重复 cargo check。主工作区顺序自审，未使用子代理。重启遗留无消息 ID 的恢复路径已编码，完整强杀/恢复验证属于 T4.2，未做故障矩阵扩展。

T2.2 收口时 T3.1–T4.2 未开始；后续 T3.1 实施见下节。真实飞书、Docker/live、默认 local-embeddings、M2 后置验证及全量回归未验收，M3 整体未完成；未提交/推送/部署。

最终命令退出后，仅移除这两个已通过测试的 PDB 调试符号（保留 exe、日志、依赖及数据），再回收约 0.97GiB，E 盘恢复至约 2.76GiB；无运行中的 Cargo/rustc。兼容 CRLF 的 `git diff --check` 通过。


## T3.1 完整关联审计与权限导出（编码及必要核心验证完成）

2026-11-14，主工作区 `v0.23-m3` 顺序实施、自审，未使用子代理：

- 新增 domain/ports 的有界审计事件、分页查询和 CSV 编码；SQLite 只追加账本、actor/project 时间索引与原事务追加 helper。更新、删除及 REPLACE 均不能覆盖已有记录，重复 dedup_key 保留首次事件；不迁移补造历史。
- 现有策略事件、ToolCall/Task 状态、审批安全事件与 grant、文件版本/Artifact/项目文档、绑定/凭据版本、发布候选、容器状态与保护、身份/成员/Workspace 变化通过白名单触发器随原业务事务提交或回滚。原 approval_audit_events_v1 保留；批准者另有同事务、精确来源的安全决定事件，原 owner 的私人 Session/Task 标识不进入维护者本人投影。
- 文件读取/保存/发布、容器操作及仓库外部动作在现有服务中记录 intent/outcome；审批决策与消费拒绝在明确 COMMIT/ROLLBACK 后独立追加，按稳定键去重。维护标 system，不把受影响 owner 伪作操作者；5 秒无变更维护轮询不追加批量空事件，实际停容器及清理才记录。
- 仅保存允许的元数据、规范调用摘要和固定 SHA/Artifact。未注册工具名统一 unregistered，既有原始输入、错误、文件内容、路径、URL、凭据引用及 token 不复制到团队审计。文档发布关联原 Artifact，文件/文档 ID 不冒充 Artifact ID。未授权 Workspace 参数不会原样记为路径/URL。
- 静态 GET /api/v1/team/audit 与 /api/v1/team/audit/export 使用原认证，先于 catch-all 注册。SQL 每页重查当前 enabled/org_role；成员范围为 actor/on_behalf_of 本人，组织 Admin 才能查组织审计，客户端不能声明 actor_scope。默认 7 天、最长 31 天、每页最多 500 条，追加序列/high-water mark 分页；导出固定窗口、分批流式输出 CSV/JSONL 并记录导出事件，CSV 引号转义及公式中和。
- CLI 新增 team audit export --format csv|jsonl --output ...，复用 WorkspaceClient 的登录、禁重定向、限量流式写文件和 create_new 规范。兼容根命令 --output json；团队范围渲染参数用 --output-mode。SQLite helper 按 full feature 导出，最小客户端不引入 SQLite 依赖。

必要验证（均 `CARGO_INCREMENTAL=0`、单 Cargo、`-j1 --locked --offline`，测试加 `--test-threads=1`）：

1. RED：新增运行时审计 schema 用例因缺少 team_audit_events 按预期失败，日志 `.dsh-tmp/m3-t31-red.log`。
2. `cargo test -p zen-agent-adapters --test team_audit -j1 --locked --offline -- --test-threads=1`：最终 **2 passed / 0 failed / 退出码 0**，构建 1m07s、测试 0.31s。覆盖真实事务提交/回滚与拒绝独立追加、重入去重及只追加防护、本人/当前 Admin 范围、角色降级与停用分页失效、high-water mark、未知工具名不泄漏、CSV 转义和公式中和。日志 `.dsh-tmp/m3-t31-store-final.log`。
3. `cargo test -p zen-agent-app --test team_governance r4_publication_requires_another_target_maintainer_and_executes_as_owner -j1 --locked --offline -- --test-threads=1`：最终 **1 passed / 0 failed / 退出码 0**，构建 2m28s、测试 2.52s，另 3 个未受本项影响用例被筛除。复用真实 SQLite 审批/发布流程及既有容器夹具，断言批准/消费/执行与原 Artifact 关联、owner 可追溯及维护者安全投影。日志 `.dsh-tmp/m3-t31-r4-lineage-fixed.log`。
4. 该 R4 用例首次暴露新增审计 async 包装造成的进程栈溢出（0xc00000fd），日志 `.dsh-tmp/m3-t31-r4-lineage.log`；命令已停止，随后将审计操作及批准续执行 future 装箱降低嵌套栈帧。同一用例在默认线程栈下通过，未提高线程栈/并发、未自动重复旧套件。
5. `cargo test -p zen-agent-service --no-default-features --test team_governance -j1 --locked --offline -- --test-threads=1`：最终 **2 passed / 0 failed / 退出码 0**，构建 4m44s、测试 0.30s。真实 router/认证中间件的内存 HTTP 请求验证静态路由命中、本人/组织导出、伪造 scope 拒绝、逐页 JSONL、CSV 公式/换行转义、导出事件及停用失效；另验证 CLI --output 路径与全局渲染参数兼容。编译覆盖 service/CLI/channeld/TUI 实际依赖；没有启动 HTTP socket 或真实飞书/Docker。日志 `.dsh-tmp/m3-t31-http-final.log`。
6. `cargo check -p zen-agent-client --lib -j1 --locked --offline`：**退出码 0**，42.41s，独立验证客户端最小 protected-secrets feature 与新增下载方法，避免组合编译掩盖 feature 导出错误。日志 `.dsh-tmp/m3-t31-client-minimal.log`。已有 app 等编译警告保留，未扩大修复范围。

最终去重为 **5 个定向核心用例通过**；仅因本项实际修正重跑相关目标，未执行 R2/飞书旧套件、全量回归、Docker/live、默认 local-embeddings 或 M2 后置验收。本轮沿用缓存清理授权，两次仅删除已验证通过的测试 PDB，分别暂时回收 668.4MiB 和 600.7MiB；保留 exe、源码、依赖、数据和日志，未修改全局 Cargo 配置。

T3.1 编码及必要核心验证完成；下一项为 T3.2 每日 Token 与实际存储配额，T4.1/T4.2 未开始。M3 整体及真实运行验收仍未完成；未提交、推送或部署。

收尾检查：兼容 CRLF 的 `git diff --check` 通过；无运行中的 Cargo/rustc，E 盘约 1.85GiB 可用。后续编译继续遵守单任务和资源监测约束。


## T3.2 进行中：调用点盘点与每日 Token 账本

2026-11-14，主工作区 `v0.23-m3` 顺序实施、自审，未使用子代理。此节只记录账本子项，不表示 T3.2 整体完成。

- [模型调用点清单](m3-model-call-inventory.md) 记录聊天流式/非流式、重试/回退、摘要压缩、语义折叠、后台对话、查询 embedding、既有本地索引维护、离线校准及 Provider 健康检查的归属。清单标出所有尚待接线的边界及缺少的实际用量证据。
- 复用 BudgetLedgerPort，保留既有 Session tool_units 接口，新增用户日账预留/结算/明确未发送释放/查询。旧实现的新增方法默认报 ledger_unavailable，不能把缺少实现当成功。
- SQLite 新增 team_user_daily_tokens 与 team_token_attempts。当前 enabled 用户与额度、日账、attempt 以及审计由 BEGIN IMMEDIATE 同事务裁决；相同用户跨 Session 共用日账，准入日取 UTC 并固定到 attempt。重复 attempt 返回 DuplicateAttempt，不能授权模型重放；跨用户或 invocation 冲突拒绝。
- 优先合法 total_tokens，否则合法 input+output；实际值允许超过估算并完整记账，额度缩减保留旧账、阻止新的超额准入。实际 provider 数值证据与结算同事务保存，重复结算不重扣，矛盾用量拒绝。缺失/非法 usage 进入 NEEDS_REVIEW 并保留预留，可凭后来恢复的合法证据结算；未知用量不能通过 release 清零。释放仅接受固定未发送原因，重复释放幂等。
- 审计失败回滚整笔业务预留；审计去重键使用 attempt ID 的固定长度 SHA-256，兼容 256 字节身份且不增加依赖。自审发现长 ID 与审计 256 字节上限冲突后修正，并补充边界断言。

必要验证：CARGO_INCREMENTAL=0，单 Cargo、-j1 --locked --offline，测试 --test-threads=1。

1. RED：初始 daily_token_ledger_is_installed 因两张账本表缺失按预期失败，日志 `.dsh-tmp/m3-t32-ledger-red.log`，退出码 101；未出现关机或资源异常。
2. 首轮账本核心验证 4 passed / 0 failed，日志 `.dsh-tmp/m3-t32-ledger.log`。自审修正去重键后仅复核同一受影响目标，未运行无关用例。
3. 最终 `cargo test -p zen-agent-adapters --test team_budget -j1 --locked --offline -- --test-threads=1`：**4 passed / 0 failed / 退出码 0**，构建 1m01s、测试 1.35s；日志 `.dsh-tmp/m3-t32-ledger-final.log`。覆盖 schema 安装、独立 SQLite 连接并发预留与审计回滚、重启/UTC 跨日/幂等和真实用量超估算、额度缩减、未知用量/安全释放、禁用用户及最长 attempt ID。

待继续：实际模型发送前的统一门禁及输出上限、各直接调用和真实 usage truth 的接线、Session 实际目录计量及所有存储/槽位准入、当前 Admin 配额 API 与 CLI。相应计划项保持未完成。当前生产模型请求还不能据此宣称已执行每日额度限制；T4.1/T4.2 尚未开始，M3 整体未完成。

未运行 Docker/live、真实飞书、默认 local-embeddings 或全量回归；M2 验证继续后置。没有提交/推送/部署。


## T3.2 进行中：模型发送门禁、输出上限及真实用量接线

2026-11-14 至 2026-11-15，主工作区 v0.23-m3 顺序实施、自审，未使用子代理。每日 Token 账本的四个既有用例未重复执行。

- 团队 Runtime 在组合依赖时安装 TeamBudgetChatModel，同一模型用于实际聊天流式/非流式、提交及工具循环摘要、语义折叠。ModelAttemptContext 增加仅由可信进程设置、不从请求反序列化的 token_owner；从现有 Session 记录补 owner，保留聊天/重试/回退及 semantic attempt 身份。摘要直接 complete 已改为带唯一 ModelAttemptIdentity 和 usage 的调用。无 owner、重复 attempt、未实现 bounded 协议和额度超限均不能发送 Provider 请求。
- 每个请求按已构造 messages/tools 的保守输入估计加配置最大输出预留，估算从不作为实际结算值。默认团队输出上限 4096，可通过 RuntimeBuilder.with_team_model_max_output_tokens 设置；服务兼容已存在的 ZEN_AGENT_MODEL_SINGLE_REQUEST_MAX_OUTPUT_TOKENS，保留该旧开关原有启动约束。Provider 上限不超过预留上限，服务默认值与实际传入上限一致。
- ChatModelPort 的 bounded 方法要求单次发送。Configured/Switchable/检索 fixture 完整委托；Taiyi 保留本地既有 driver，团队调用选择独立的单路由/单尝试 driver，不隐式重试/回退、不保留默认永久抑制。旧 OpenAI/Anthropic 请求体同样设置 max_tokens。任意 from_driver 不能证明单次发送时拒绝团队调用；确定性 Stub 没有模型推理，明确返回 0 用量。
- 预留后、发送前持久化 NEEDS_REVIEW，覆盖取消/强杀窗口。正常响应按 provider usage 与日账原子结算；不确定传输错误、未知 usage 或中断流保持预留。显式本地预检在预留前拒绝。流式读取到正常 EOF 才结算，保留 finish_reason 之后的 usage 尾块；最后 usage 全部未知时清除旧片段快照，不能据旧值当成已完整计费。主对话现有 usage truth 与账本使用同一 attempt_id 关联，账本自身也原子保存实际 usage 证据；启动恢复对账留在 T4.2，不重新请求模型。
- 团队 semantic index 使用同一账本，用户 Query 通过 embed_user_request 预留及结算；无计量协议的实现拒绝推理。LocalOnnxEmbedding 已补与 worker 相同 tokenizer、query/passage 前缀、特殊 token 和 Query 512 截断规则的计数；目前只通过端口夹具验证收费/拒绝行为，未编译默认 local-embeddings feature 或加载真实 ONNX 模型。既有本地索引重建、校准及管理 Provider 健康检查保持明确维护入口，不替用户发起新查询。
- 团队启动拒绝无预算协议的自定义 semantic renderer；默认 renderer 复用已保护模型。旧 execute_semantic_fold_for_test 签名保持兼容，无 owner 的旧入口不能绕过团队模型门禁。未引入新框架、依赖、管理界面或额外调度器。

必要验证均 CARGO_INCREMENTAL=0、单 Cargo、-j1 --locked --offline，测试加 --test-threads=1：

1. RED：team_model_requires_owner_before_any_provider_send 在未接门禁的委托实现上按预期失败，日志 `.dsh-tmp/m3-t32-model-red.log`。初始测试夹具构造函数名称修正后才记录行为 RED。
2. `cargo test -p zen-agent-app --test team_token_model ...` 首轮 4 passed / 1 failed；失败项为真实 Runtime 用例通过辅助 pool 打开 fenced 数据库目录，SQLite code 526，不是产品额度门禁故障。日志 `.dsh-tmp/m3-t32-model.log`。夹具改用已迁移目录内 runtime-v0200.sqlite3 后，仅复核该用例：**1 passed / 0 failed / 退出码 0**，构建 5.87s、测试 1.73s，日志 `.dsh-tmp/m3-t32-model-runtime.log`。断言真实 Runtime 首次发送计费、额度降为 0 后不再出站且落 quota_exceeded 审计。
3. 流式自审按实际 SDK 协议补 finish_reason 后的 usage 尾块，并补最终全未知 usage；只复核受影响用例。最终 `cargo test -p zen-agent-app --test team_token_model streaming_usage_settles_final_total_and_drop_keeps_reservation -j1 --locked --offline -- --test-threads=1`：**1 passed / 0 failed / 退出码 0**，构建 1m19s、测试 0.22s，日志 `.dsh-tmp/m3-t32-model-stream-unknown.log`。先前尾块验证日志 `.dsh-tmp/m3-t32-model-stream-final.log` 保留，不累计为不同用例。
4. 应用层最终去重 **5 个核心用例 passed**：owner/原始 complete/stream 拒绝、attempt 幂等与未知发送保留、流式最终用量/取消/未知尾块、实际 Runtime 额度门禁、用户 embedding 计费与无计量拒绝。
5. 新增真实本地 HTTP 用例首先暴露 SDK 默认 ManualOnly 的永久路由抑制，日志 `.dsh-tmp/m3-t32-provider-bounded.log`；检查锁定依赖源码后为团队 driver 设置 AfterTtlMs(0) 及 0 抑制期限，保留外层重试裁决。仅复核同一用例：`cargo test -p zen-agent-llm-bridge --test single_request_limits team_bounded_attempt_uses_one_send_and_the_reserved_output_cap -j1 --locked --offline -- --test-threads=1`，**1 passed / 0 failed / 退出码 0**，构建 3.57s、测试 0.01s，日志 `.dsh-tmp/m3-t32-provider-bounded-fixed.log`。503 后仅 1 次真实请求/0 次 fallback，新 attempt 才有第 2 次请求，两次请求体上限均 17，并恢复真实 usage=12。
6. `cargo check -p zen-agent-service --no-default-features -j1 --locked --offline`：**退出码 0**，1m21s，日志 `.dsh-tmp/m3-t32-service-check.log`。覆盖变更后的 app/ports/adapters/llm-bridge/HTTP/service 组合；最后的未知尾块逻辑由第 3 项再次编译验证，服务接线未再修改。不扩大全量编译或重复无关测试。

本轮去重为 **6 个定向核心用例 passed**（应用 5、实际本地 Provider HTTP 1），已有警告保留。按既有缓存清理授权仅回收已通过测试的明确 target/debug/deps PDB，保留 exe、依赖、日志及数据库。未出现关机或资源异常；不进行压力测试。

待继续：Session worker 实际目录计量、所有存储与容器槽位准入的用户额度、当前 Admin 配额 API/CLI，之后 T4 撤权及恢复。ONNX/default feature、Docker/live/真实飞书、M2 后置及全量回归仍未验收；T3.2/M3 整体未完成，release_ready=false，未提交/推送/部署。


## T3.2 进行中：实时存储配额与容器槽位准入

2026-11-15，主工作区 `v0.23-m3` 顺序实施并自审，未使用子代理。本节完成存储准入子项，T3.2 仍在进行中。

- 文件预留、Session 输入快照、clone 准备及发布候选统一复用 SQLite `team_storage` 校验；在原 `BEGIN IMMEDIATE` 中读取 enabled 用户的当前 `max_storage_bytes`，有效值取用户配置与调用端平台限制较小者。当前所有保留文件版本、Artifact、未释放预留、输入快照、仓库和候选共用该用户额度；拒绝不落新预留行，不新增账本或调度器。
- 容器槽位实时读取 `max_concurrent_sessions`，保留全局 10 个上限；默认仍为每用户 2 个。缩额后既有槽位保持幂等，新增槽位受限；禁用用户不能再次准入，停止与清理不受新配额阻断。
- `team_projects.max_storage_bytes` 默认 20GiB，复用已有列迁移助手，已有项目保留、重复打开可重入。项目文档每次发布在原写事务读取当前项目额度，与平台上限取较小者。缩额不删已有文档或用户数据，授权读取/释放原预留继续可用。
- 本次沿用 M2 的输入/clone 预留计数，没有把它宣称为完整 Session 目录实际用量。目录 worker 计量、计量未知阻断、执行边界接线及 Admin 配额管理 API/CLI 仍待下一步实现；当前 bind mount 没有每用户磁盘硬限额。已经准入的等额预留转为持久记录不增加占用；缩额不回溯取消这类预留或终止已有容器。

核心验证（单 Cargo、`CARGO_INCREMENTAL=0`、`-j1 --locked --offline`，测试 `--test-threads=1`）：

- RED：`storage_reservations_share_current_quota_and_shrink_preserves_data` 在原实现失败：用户配置 100 字节，两笔并发 60 字节预留都成功（预期只成功一笔）。日志 `.dsh-tmp/m3-t32-storage-red.log`。
- GREEN：`cargo test -p zen-agent-adapters --test team_storage_quota -j1 --locked --offline -- --test-threads=1`，4 passed / 0 failed，构建约 1m01s、执行 1.46s；日志 `.dsh-tmp/m3-t32-storage-core.log`。覆盖两个独立 SQLite store 的竞争预留、跨文件/Session/仓库/候选共享额度、平台上限、配置缩减及读取/清理、槽位配置更新、旧项目表升级及重复打开。相关适配器和 Session worker 编译成功，保留既有 warning。
- 主工作区自审确认所有上述准入入口复用同一事务助手、项目插入显式列名不受加列影响；没有新协议或服务装配改动，无需重复此前 Token/模型/服务验证。未运行 Docker、live、M2 或全量回归；本节不是 V6 实际目录计量验收通过的声明。


## T3.2：目录实际计量与配额管理接线

2026-11-15，主工作区顺序实施、自审，无子代理。后续状态以本节及 T4 记录为准，前文的“目录计量/管理待实施”为当时状态。

- Session worker 固定 `--measure` 动作及 Docker 端口计量，不接受命令或路径输入；Linux walker 固定根、目录句柄相对 `openat(O_NOFOLLOW)`，100000 项/64 层/2 秒检查，不读取文件内容、不跟随用户链接；链接计其自身长度，硬链接按项保守计费，特殊文件/目录变化/不可读视为未知。停止后复用同一 Linux 函数，非 Linux 生产适配器拒绝计量；部署基线仍是 Linux，不增加 Windows 不安全的路径遍历降级。
- `session_storage_measurements` 保存最近真实字节、未知和准入状态。SQLite 原事务持久化实际值后才返回可否准入；超额数字不截断，未知保留上次计量并阻止该用户新增占用。计量替换已复制输入和已安装 clone，候选/持久 blob/真实暂存预留另计。clone 先证明 job 清理再标 Ready；未证明清理保留转移任务计费，避免漏计真实 job。
- prepare、程序/stdio 调用前后、停止后及既有维护接入计量；超额/未知停止后续程序，停止未证明不释放槽位。启动先计量，不能准入只停止/保留。仍为执行边界的逻辑字节计量，运行中进程可先超额，不提供宿主磁盘硬限额。
- 四个静态配额 GET/PATCH 路由沿用认证中间件；本人/当前项目成员可查询、当前 enabled Admin 可修改。存储层再次读取当前角色，不信任 Actor 快照；严格字段、非负与 SQLite 整数范围、空 PATCH 校验；更新与审计同事务，审计失败不改额度。CLI `team quota show/set user|project <id>` 复用现有客户端认证和 JSON 有界响应，无直接改库管理路径。

验证只覆盖本次变化，串行、离线、`CARGO_INCREMENTAL=0`：

- `.dsh-tmp/m3-t32-meter-red.log`：新计量用例先失败（默认 `workspace.meter_unavailable`）。随后 `cargo test -p zen-agent-adapters --test team_storage_quota -j1 --locked --offline -- --test-threads=1`：5 passed / 0 failed，1.75 秒；四个先前准入用例因共享汇总 SQL 改变而重验一次，新用例覆盖计量替换、缩额、未知保留及阻断。日志 `.dsh-tmp/m3-t32-meter-core.log`。
- `cargo test -p zen-agent-app --test team_storage_execution -j1 --locked --offline -- --test-threads=1`：1 passed / 0 failed，1.57 秒；真实 WorkspaceService + 受控容器替身验证超额停止、下一次禁止发送、未知阻断、停止及重新计量恢复。日志 `.dsh-tmp/m3-t32-meter-execution.log`。
- 现有安装的 `x86_64-unknown-linux-musl` 目标对生产计量模块轻量 `cargo check --lib -j1 --locked --offline` 通过（临时 harness 在 `.dsh-tmp/m3-meter-linux-check`，11.69 秒，未修改主 Cargo.lock）；日志 `.dsh-tmp/m3-meter-linux-check.log`。Linux walker 的运行/链接竞态和真实 Docker 仍未验，不能用 Windows 替身替代。
- 完整服务 integration-test 构建未进入测试：`zen_agent_service.pdb` 链接报 LNK1318 / LIMIT，E 盘曾降到约 0.33GiB，内存仍有约 6.56GiB；无法据此认定过去断电的原因。停止该构建路线、保留失败日志 `.dsh-tmp/m3-t32-quota-http-red.log`，仅清理已失败/过期 PDB。改为库内两个核心用例及本次命令的包级低调试配置，不更改仓库 profile，不重试完整服务可执行文件。
- `.dsh-tmp/m3-t32-quota-core-red.log`：CLI 解析通过，HTTP 本人查询在未实现端口时返回 503，预期 200，行为 RED 成立。
- `cargo test -p zen-agent-service --lib --no-default-features --config 'profile.test.package.zen-agent-service.debug=0' quota_ -j1 --locked --offline -- --test-threads=1`：2 passed / 0 failed，0.33 秒，相关服务/CLI 库编译通过。覆盖认证与静态路由、本人与成员 scope、实时 Admin 与降级后的旧 Actor、负数/溢出/未知字段/空 PATCH、同事务审计回滚、CLI 字段解析。日志 `.dsh-tmp/m3-t32-quota-core.log`。

Token 启动恢复/未结 truth 的重入对账仍按原计划随 T4.2；T3.2 接线不表示 M3 整体或真实运行验收完成，M2 验证继续后置。下一项 T4.1 已进入实施。

### T4.1：撤权事务及停止重试（实施中，2026-11-15）

权威变更复用现有 SQLite 同库事务：停用用户、移除项目成员、维护者降级、仓库绑定/凭据版本变更通过固定触发器使关联待消费审批 Stale、grant Revoked，并禁止旧候选新发布。Session 的 `governance_stop_required` / `governance_stop_attempted_at` 仅用于持久停止及有界重试；重新启用/加入不会清除标记或复活授权。新管理操作事务内再次确认当前 Admin，并写入真实操作者审计；既有内部存储写入口同样触发授权失效。

可信停止依据持久 owner/Session 构造 spec，先提交撤权，再取消原 turn、停止精确 Git job 和 Session 容器；不接收客户端容器 ID/宿主路径。未证明停止不释放槽位/字节；停止失败保留 needs_attention 和未知计量，现有维护循环重试。曾出现停止失败的旧 Session 保护不因重试成功自动清除。

已取得的核心证据：

- `.dsh-tmp/m3-t41-revocation-red.log`：真实 Runtime + SQLite 的 Session grant/待审批调用用例，默认管理端口 `team.governance.unavailable` 失败，符合未实现预期。
- `.dsh-tmp/m3-t41-revocation-core.log`：事务及停止路径已执行，但用例错误期待受保护旧 Session 自动恢复，得到 `approval.session_program.session_unavailable`。保留原保护语义，修正用例，未放宽生产准入。
- `.dsh-tmp/m3-t41-revocation-core-fixed.log`：唯一新增 Runtime 撤权用例 1 passed / 0 failed，1.35 秒。覆盖 Member 管理拒绝、Admin 停用、关联审批 Stale/真实 Session grant Revoked、重启用仍阻断、停止失败保留槽位/待停止、成功重试释放槽位、旧 Session 继续受保护及新 Session 重新审批。串行、离线、关闭增量编译；不重复无关 M2/模型用例。

管理路由、下载分批/设备 token 复核及受影响 R4 用例仍在本项验证中；真实 Docker 停止、Linux 运行计量和恢复运行证据尚未取得，不据上述替身结果宣称 V7 整体通过。

### T4.1 后台准入与 T4.2 预算恢复（2026-11-15，继续实施）

- `.dsh-tmp/m3-t41-governance-http.log`：`cargo test -p zen-agent-service --lib --no-default-features --config 'profile.test.package.zen-agent-service.debug=0' governance_routes_preserve -j1 --locked --offline -- --test-threads=1`，1 passed / 0 failed，0.47 秒；当前管理路由、严格请求体、实时 Admin、成员移除仅标记相关项目 Session、重新加入不清标记、审计失败回滚及 CLI 参数解析均通过。真实 HTTP Body 分批读取中注销一个设备 token，后续流报错终止，同用户另一设备仍可完整下载。事件流的每次发送前 token/Session 复核随库编译通过，未单独做网络流运行验收。
- `.dsh-tmp/m3-t41-r4-revocation.log`：仅重验受撤权合同直接影响的既有 R4 用例，1 passed / 0 failed，2.20 秒；目标维护者移除后，原 Approved 决定在同事务变为 Stale，不能消费；取消及精确停止收敛后新请求保持原路由要求。
- `.dsh-tmp/m3-t41-background-red.log`：既有后台权限用例改为“重新加入仍拒绝旧执行”后，实际返回 Applied，准确暴露独立后台启动 SQL 未检查待停止标记；已追加相同条件，定向验证进行中。
- `.dsh-tmp/m3-t42-usage-recovery-red.log`：真实结算审计失败，attempt 的真实 total_tokens 从预期 90 回滚为 NULL，恢复反例成立。
- `.dsh-tmp/m3-t42-usage-recovery-core.log`：首次编译误引用仅开发依赖 tracing，未运行测试；改为继续处理本批并向既有调用者返回固定恢复错误，没有新增依赖。
- `.dsh-tmp/m3-t42-usage-recovery-core-fixed.log`：原四个受共享结算变更影响的账本合同与唯一新增恢复用例，共 5 passed / 0 failed，1.84 秒。验证原 attempt 证据持久化、结算失败仍保留预留、失败记录不阻挡后续批次、SQLite 重开、跨日计入原 UTC 日期、未知转 NeedsReview、历史用户停用仍可记账、重复恢复不重复结算。随后新增“已知 usage 待结算时禁止该 owner 新 Provider 准入”和启动接线，仍待本次定向验证；不将前述结果扩称为整个 V8 已验。

T4.2 沿用原 attempt 的 usage 字段，仅增加证据存在及上次恢复尝试字段；先单独持久化不可变 Provider usage，再保持日计数/结算终态/结算审计原子提交。现有 Runtime 构建在任务恢复前尝试对账，现有维护循环继续有界重试；没有真实 usage 的记录不清零、不重放 Provider。运行备份/恢复、真实 Docker 和 M2 后置出口仍未完成。

### T4.2：启动权威恢复、清理保护及独立恢复隔离核心（2026-11-15）

- `.dsh-tmp/m3-t41-background-core.log`：仅复验受撤权影响的后台准入用例，1 passed / 0 failed，2.77 秒；重新加入项目仍不能启动原待停止 Session 的后台任务。
- `.dsh-tmp/m3-t42-usage-recovery-admission.log`：新增已知 usage 未结算时的准入保护后，仅复验新增恢复用例，1 passed / 0 failed，0.41 秒；不重复其余四个账本合同。
- `.dsh-tmp/m3-t42-authority-startup-red.log` / `m3-t42-authority-startup-core.log`：模拟旧写入者未留下撤权标记，重开前恢复为 0 条，预期 1 条；补充启动权威对账后 1 passed / 0 failed，0.41 秒。仅隔离仍有潜在活动/授权的关联 Session，未证明停止前保留槽位，不能重新准入；不自动启动旧任务。
- `.dsh-tmp/m3-t42-retention-red.log` / `m3-t42-retention-core.log`：未知计量反例原先在 7 天后错误进入 Cleaned；清理前重新读取当前保护状态及授权后 1 passed / 0 failed，1.54 秒，工作区内容保留。
- `.dsh-tmp/m3-t42-restore-quarantine-core.log`：扩展临时库用例最初因 fixture 默认容器槽位已占用而失败，尚未执行隔离 SQL；停止已完成 Session 以释放槽位，不修改生产容量约束。
- `.dsh-tmp/m3-t42-restore-quarantine-core-fixed.log`：在真实 Runtime 产生可复用 grant、Pending 请求和 Completed 历史后，仅对临时 fenced 数据库执行 runbook 原文隔离 SQL，1 passed / 0 failed，2.42 秒。旧 token 撤销、grant 不再 Active、请求 Stale、待执行 Task 取消，Completed 历史及工作区目录保留。不是生产恢复或独立副本散列验收。
- `.dsh-tmp/m3-t42-audit-recovery-red.log` / `m3-t42-audit-recovery-core.log`：102 条 intent 跨固定 100 条页界，缺失 outcome 的 101 条初始未恢复；补齐后 1 passed / 0 failed，2.24 秒。仅 fenced 控制面启动时追加原操作 ID 的 `needs_review` / `team.audit.outcome_unknown`，保留真实完成结果和原 intent，重复重开不增加事件，不调用外部操作。

本节均为单 Cargo、关闭增量、`-j1 --locked --offline`、测试单线程。仅回收已结束目标的明确 PDB 文件，保留可执行文件、依赖、数据库与日志。仓库分页/失败记录推进及最新服务装配编译仍在本项收口中；V7/V8 真实运行出口未标记通过。

### T4.2 编码及定向核心验证收口（2026-11-15）

- `.dsh-tmp/m3-t42-repository-progress-red.log`：精确 job 清理成功后，首条状态审计失败使原循环提前返回，实际仅处理 1 条、预期 2 条，定位到逐条错误阻断后续记录。
- `.dsh-tmp/m3-t42-repository-progress-core.log`：新增唯一恢复用例 1 passed / 0 failed，0.32 秒。原两个待处理 job 均得到精确清理尝试，首条审计失败回滚保留 Fetching，第二条进入 Failed；整体仍返回固定待处理错误，不伪造首条成功。准备恢复、候选恢复和候选过期查询共用固定 100 条稳定主键分页，先推进游标再处理，单条失败不反复占用同次扫描。沿用现有只读 ref/SHA 探测，不调用 clone/push 或重放原工具。仅格式化后由最新服务库检查再次覆盖编译。
- `.dsh-tmp/m3-t41-repository-revocation-scope.log`：补充一个凭据/绑定范围核心用例，1 passed / 0 failed，1.22 秒。分别撤销凭据与移除绑定，只有引用旧版本的 Fetching 准备被排入停止队列并转 Uncertain，不能提交 Ready；同用户无 Git 的 Session 保持可访问。未证明停止前不清除保留状态。不运行真实远端 Git 或 M2 验收。
- `.dsh-tmp/m3-t42-service-wiring-check.log`：`CARGO_INCREMENTAL=0 cargo check -p zen-agent-service --lib --no-default-features -j1 --locked --offline`，exit 0，1m16s。覆盖最新 Runtime 启动前预算恢复、治理/审计适配器、仓库分页签名、工作区恢复及既有服务维护装配；保留既有 warning。未链接完整服务程序，没有重试曾失败的 PDB LIMIT 路线。

主工作区顺序自审确认：fenced schema 权威隔离及未配对审计先于 Runtime 建立，预算证据对账先于任务恢复；已消费工具沿用原有有界查询与失败终态收敛，不重放；卡片继续按原消息/决定记录维护。撤权停止先于容器启动对账，当前身份/待停止标记复核不因重启或重新加入而放宽。未知计量或保护标记在实际清理前重新读取，旧历史和文件保留。没有新增服务、调度器、依赖或通用恢复状态机。

T1.1–T4.2 编码及对应定向核心证据已分别登记，当前修改尚未提交。M3 阶段出口仍未完成：真实飞书、Docker 精确停止/实际目录计量、独立数据根完整备份恢复及散列/引用核对没有运行证据；默认 features 和一次最终工作区 all-targets 检查也未完成。E 盘约 1.2GiB，保留此前断电和完整服务 PDB LIMIT 的资源约束，当前不扩展为全量编译/压力验证。M2 原验收继续后置，`release_ready=false`，不开放种子试点，不合并、推送或发布。

### T4.2 最终自审补项：容器恢复/维护分页

自审发现原 `session_workspace_maintenance` 仍一次读取全部记录，不满足本计划的分页要求。只给原查询增加稳定 Session ID 游标和固定 100 条上限，启动与维护两个现有调用者逐页处理，先推进游标再执行原有 busy/锁/授权/保护跳过逻辑；没有新恢复状态或扫描表。

- `.dsh-tmp/m3-t42-container-page-red.log`：扩展原 `unknown_meter_keeps_workspace_after_retention_deadline`，102 条有界 Session fixture，原查询返回 102、预期每页 100，1 failed。
- `.dsh-tmp/m3-t42-container-page-core.log`：同一用例定向复验 1 passed / 0 failed，4.33 秒（编译 2m16s）。验证原查询返回 100+2，维护到达后页，原未知计量与内容保留断言继续成立。没有新增测试目标或重复其他已通过用例。测试后仅移除本次新增的未用导入，不改断言和行为。

先前服务检查早于此接口补项，最终装配结果单独记录，不能复用旧结果充当新检查。

`.dsh-tmp/m3-t42-service-final-check.log`：补齐容器分页接口后，唯一受影响的最终装配检查 `CARGO_INCREMENTAL=0 cargo check -p zen-agent-service --lib --no-default-features -j1 --locked --offline`，exit 0，57.04 秒。没有再次运行已通过的其他核心测试；完整服务链接/default features/workspace all-targets 仍未验。本轮源码自审与文档本地链接/CRLF 兼容的 diff 空白检查完成，分支仍为 `v0.23-m3`，无 Cargo/rustc/link 遗留进程。

### V1–V8 当前证据与未验边界

| 清单 | 当前核心证据 | 仍需运行/出口证据 |
| :--- | :--- | :--- |
| V1 | T1.1 策略表驱动/错误配置、真实保存流程及目录一致性定向用例已登记 | 不以此代替最终工作区编译 |
| V2 | T1.2 同配置 grant、策略/身份变化、重启及并发消费等定向用例已登记 | 无额外真实容器验收结论 |
| V3 | T2.1/T4.1 原 owner、目标维护者、防自批及角色撤销用例已登记 | 不表示实际部署权限已验收 |
| V4 | T2.2 内存 HTTP→原 bridge、签名/关联、竞争和发送失败用例已登记 | 真实飞书卡片决定、更新和一次续跑未验 |
| V5 | T3.1 真实事务关联审计、当前权限导出、脱敏与 CSV 用例已登记 | 不表示导出客户端已经收到全部字节 |
| V6 | T3.2 并发/跨日/未知预留、合法 usage 恢复、存储/配额及执行计量核心已登记 | Linux/Docker 实际目录计量未验；不承诺物理硬磁盘限额 |
| V7 | 管理权限/范围、授权失效、设备注销、Git 版本范围及失败停止保留等核心已登记 | Docker 运行中任务的精确停止未验；事件流未做独立 socket 验收 |
| V8 | 原 attempt/intent 收敛、SQLite 重开、失败记录推进、跨页保护及临时库隔离 SQL 已登记 | 独立根完整备份恢复、散列/引用和真实保留内容未验 |

表内“核心已登记”不等于 V1–V8 整体或 M3 阶段出口通过。既有 M1/M2 出口及最终 workspace all-targets/default features 仍按各原清单保留未验；不通过删减目标或重置数据取得通过结论。


### M3 基线提交范围（2026-11-15）

用户明确要求提交更改。T1.1–T4.2 的源码、策略模板、定向用例、设计/里程碑状态及 runbook/实施证据纳入同一次 M3 基线提交，具体提交 ID 以 `v0.23-m3` 的 Git 记录为准。此前各节“未提交”为当时验证状态；本次提交不代表阶段出口或运行验收通过。

提交前核对已取得的最终服务库检查、容器分页保护和仓库失败推进日志，只运行补丁/新增文件空白与文档链接检查，不重复已通过的编译/测试。`.dsh-tmp/` 的本地验证日志、缓存与临时文件不纳入提交，保留在本机；不执行合并、推送、部署或 M4 开发。真实 Docker/飞书/独立根恢复及默认 features、最终 workspace all-targets 检查仍按上表保留未验，M2 验收后置。
