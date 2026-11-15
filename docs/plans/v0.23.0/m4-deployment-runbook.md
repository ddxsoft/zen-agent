# v0.23 M4 部署与存量处理运行说明

当前仅处于开发与隔离核心验证阶段。真实部署、迁移、完整恢复和团队试点均未执行；`release_ready=false`。企业微信、钉钉不在本版本范围。

## 执行环境与开放前提

真实运行使用资源充足的 Linux/Docker 节点。当前资源受限 Windows 电脑只做逐项编码和必要定向验证，不链接完整服务程序，不执行全工作区回归，不以压力负载复现断电。最终默认 features/all-targets 检查及一次 workspace 回归在代码冻结后进行。

复用 [M2 运行说明](m2-workspace-runbook.md)、[M3 运行说明](m3-governance-runbook.md) 和 [M1 开放门说明](m1-open-gate-runbook.md)。配置/策略/镜像、HTTPS、受保护 Secret 后端、飞书应用/租户和已登记测试成员需在实际节点核对，不能用假 Token/替身结果替代真实出口。普通服务的团队数据开放门继续生效；不提供忽略归属问题的开关。

2026-11-15 用户确认：细粒度隔离后局部开放等待真实盘点，当前未知/冲突保持整副本关闭；飞书尚未准备好，团队部署验收配置也后置。当前不生成验收用 service.json、不改本机个人 profile，不启动服务、容器或迁移演练。此前“局部开放未实现”的编码阻塞已按最小范围后置，真实开放门及以下运行门槛仍保留。

恢复 T3.3 时仅需补齐实际节点信息：已授权 Linux/Docker 节点与构建 SHA、团队 profile/策略及镜像身份、互不重叠的原根/备份根/演练根、两名测试成员及必要维护者、HTTPS/Secret 引用、飞书应用与回调、已授权 Git 测试 origin/ref。秘密由原受保护后端提供，不发明明文占位配置。先无 Git 文件闭环，再按既有证据补 Git 未验分项；完整恢复及其他不依赖飞书的运行项可在节点及配置就绪后先做，飞书/浏览器真实登录待飞书就绪再补。

## 只读盘点（T3.1）

新增命令合同如下，完成状态见 [M4 证据](m4-implementation-evidence.md)：

```text
zen-agent-service team-data scan --config <实际 service.json 绝对路径> --output <受保护目录中新报告.json>
```

命令只读取显式配置及实际数据库/持久目录，不启动服务、模型、调度或容器，不执行 schema 安装、归属回填或本地模式升级。报告包含旧完整 OwnerKey、宿主路径和映射元数据，只供主机维护者访问，不提交仓库、不通过 Web/飞书传送。输出目标必须是新文件；不要将报告写入源数据或待扫描文件目录。扫描失败保留失败结论，不手工把缺表/缺源改为零行。

为避免盘点与显式配置不一致，执行进程不得保留 `ZEN_AGENT_DATABASE_URL`、`ZEN_AGENT_WORKSPACE_ROOT`、`ZEN_AGENT_PROFILE_DIR` 路径覆盖；应把实际路径核对到维护用配置，使用与正式服务一致的 CWD。核心 URL、workspace 路径沿正常服务的 CWD 语义，mobile access 相对 profile 目录。不会因读取配置而解析飞书/模型秘密或加载 Runtime。Unix 报告以 0600 新建；Windows 新建时即设置仅文件 owner 的受保护 DACL。写入失败留下的报告不能作为完成清单重用，应另选新目标。

完整旧证明为 `(issuer, subject, instance_id)`，旧 owner hash 必须按原 OwnerKey 规范序列化校验；`legacy_owner` 身份映射按完整三元组归一后唯一对应当前启用 UserId。相同 subject、显示名、邮箱、聊天 ID 或裸 hash 不构成证明。管理员提议也不等于目标用户确认。

盘点必须分别说明：当前归属有效、完整证明可映射、未知、冲突、缺失源/未知 schema；还需列出数据库、表/记录、关联 ID、逻辑/实际字节和文件散列。providers 是否共用核心库以实际连接代码/部署配置为准，不因变量名不同虚构另一数据库；如实际部署还有独立业务库，先列入维护清单并备份，未覆盖前不进入 apply/试点。

scan 的各库只读事务各自一致，不代表多 WAL 库与目录具有跨源原子快照。用于迁移、备份和恢复核对的正式报告，必须在同一停写窗口针对已核对的数据根生成。开发 fixture 的“无旧数据”不能替实际部署做“无需真实迁移”结论。

## 停写、备份与恢复

严格执行 [M3 独立副本备份与恢复步骤](m3-governance-runbook.md#独立副本备份与恢复操作待真实演练禁止在生产库执行隔离-sql)，不另造备份协议：

1. 先关闭入口/调度，确认服务、容器及后台作业停止。核对生产根、受保护备份根、全新恢复根三者绝对路径互不重叠；保留原根。
2. 对全部实际业务库使用 SQLite backup API，读取已提交 WAL；核心权威库在配置目录的 `runtime-v0200.sqlite3`，同时核对 access、实际独立库及版本/fencing 文件。不得用活动 `.db` 的裸复制替代 backup。
3. 在同一停写窗口备份文件 blob/版本/引用、Session 私有目录、固定仓库候选及其引用；核对报告中的数量、大小、SHA256 与数据库引用。秘密仍由原受保护后端单独备份，不放入普通数据包。
4. 在完整独立恢复根验证 DB integrity、版本/fencing、ID/owner/项目关系、文件散列与引用、审批/预算/候选状态。确认持久绝对路径不会指回生产根；保持模型/工具/远端写出与重放关闭，不做全库文本替换。
5. 备份完成、恢复验证通过、真实迁移适用与否分别登记。发生缺源、散列/引用不符、未知 schema、半完成跨库进度或无法证明归属时保持入口关闭，不删数据/清账本绕过。

## 后续维护与阶段出口

### 提议、本人确认与 apply（当前最小能力已实现，真实应用待验）

已实现的维护命令如下；当前仅有隔离核心证据，真实部署前仍需完成 T3.1–T3.3 的清单、备份、恢复及适用性核对：

```text
zen-agent-service team-data propose --config <升级副本 service.json> --report <该副本 scan.json> --mapping <mapping.json> --admin-token-ref env:ZEN_MIGRATION_ADMIN_TOKEN
zen-agent-service team-data serve-confirmations --config <同一升级副本 service.json>
```

mapping 只含 `items: [{source_item_id, target_user_id}]`。source_item_id 必须取自该副本新盘点，不接受 SQL、目标目录、确认用户或布尔确认字段。管理员 Token 使用原设备登录取得，秘密只放在维护进程环境，不放 argv/配置/文档/日志。提议前停止普通服务和维护监听；两个命令沿用 profile 的 `service-owner.lock`，不能同时占用。propose 重新盘点并核对源项、完整旧证明及文件摘要，拒绝旧报告和当前停用/非管理员凭据；不转移已经登记到其他用户（含停用用户）的数据。

维护确认模式只监听原 `auth.listen_address`（受保护 loopback），复用原 HTTPS 代理及 Host/Origin/登录/Token 校验；不启动 gRPC、Runtime、普通文件/管理/任务路由、通道、调度或容器。只解析飞书登录实际所需的 Secret，不解析模型或通道桥 Secret。维护页登录后只显示本人提议的摘要、记录数、有效期和确认按钮，不展示旧正文、OwnerKey 或宿主路径。提议有效 24 小时，更改目标或源摘要会使原确认失效。管理员不能替其他用户确认。

当前维护连接要求已有可识别的团队 IAM、登录和审计模式，缺少这些模式会明确拒绝，不对未知 pre-M1 schema 自动 bootstrap/猜测身份。提议、确认及其审计同事务；确认不是 apply。未完成的迁移源项始终阻断普通启动，`quarantined` 记录尚不代表可局部开放的完整隔离。此阶段不能通过改状态或删除问题表放行普通服务。

停止确认监听后，在已核对的独立升级副本执行 apply。明确提供备份配置和受保护报告，而非勾选“已有备份”：

```text
zen-agent-service team-data scan --config <backup-service.json> --backup-of-root <upgrade-root> --backup-root <backup-root> --output <new-backup-scan.json>
zen-agent-service team-data apply --config <upgrade-service.json> --report <upgrade-scan.json> --upgrade-root <upgrade-root> --backup-root <backup-root> --backup-config <backup-service.json> --backup-report <new-backup-scan.json>
```

两个根必须为完整、互不包含的独立目录，两个配置也必须位于各自根内。备份配置只用于定位备份库/目录，路径应明确指向备份根；备份库中的 Session 历史绝对路径保留原值，backup 扫描仅将其升级根前缀映射为备份根以读取对应文件，不改数据库内容、不读取原路径下的文件。路径越界、链接/重解析点、文件硬链接和备份缺项会拒绝。升级副本中的实际 Session 路径必须已核对在升级根内，不接受相对目录或指回原生产根，不做全库文本替换。

备份应对应升级报告的停写基线，且在 propose/确认之前取得，包含完整 IAM、配额及其他业务表。apply 重新只读盘点备份、检查 SQLite integrity、全部基线表的记录/摘要、私人源项及持久文件长度/散列。升级库的归属源行按原摘要或已提交进度摘要核对。SQLite/WAL/SHM/journal 的原始文件散列不作为行归属证明：提议/登录/审计可合法改变它们，VACUUM/backup 也不保证二进制布局相同；文件载荷和 fencing 文件仍逐一核对。

apply 同时取得升级/备份 profile 锁，不启动 Runtime/容器/模型。先持久化核心关闭标记，再启用 access 下载屏障；access 每源项与其结果摘要同事务，核心依赖集合与结果审计同事务。失败保留关闭标记和 needs_review，重跑沿用原升级报告/备份，不重建提议或手工清进度。所有集合完成、引用和普通开放门核对后才依次释放屏障；多个 WAL 库没有跨库原子提交。成功复跑只核对已完成结果。

未完成集合还在核心事务中核对原报告的身份映射表摘要；确认后新增/改绑身份也不能沿用旧报告应用。源项、身份或目标发生变化时须重新核对；若已经进入 applying/部分提交，不可直接重提议或删进度，应先按完整独立备份恢复流程回到一致基线，再生成新清单及本人确认。

目前自动处理限于已识别的 Session/Task、简单记忆/历史、Workspace 文件元数据、审批及 access 来源；已有项目文档保持原项目和发布者。未覆盖的索引/知识来源、运行中后台状态、仓库绑定或其他恢复需求明确拒绝，未知/冲突或未确认集合继续使整副本关闭，**尚无完整隔离后的局部开放**。Task 归属变更仅在排他写事务内临时移除已核对的原保护触发器，提交前原样恢复；失败回滚同时恢复数据和触发器，正常执行保护不变。旧审批置终态、grant 撤销，不继承旧授权，不重放 Task/Provider/Git。

现有配额账本及内容保持原样；完整字节/引用/配额对账与独立根完整恢复仍是 T3.3 待验出口，不能把这两个 SQL fixture 记作真实恢复或整个 T3.2 通过。

T3.2 的 propose/serve-confirmations/apply 及认领入口在对应编码/核心证据完成前不得用于真实数据。实际写入只对有完整备份的独立升级副本执行；管理员提议、目标本人确认、系统 apply 分别留审计。中断后核对并重入，整组完成前不能半开放。

T3.3 统一补齐 M1–M3 后置运行出口与 M4 浏览器闭环，复用已有有效证据，不重复历史拒绝路径矩阵。先无 Git 文件闭环，再使用已授权测试远端和受控 ref 做 M2 后置验收；远端结果不确定时只读探测，不重复 push。完整恢复单独留证据。

T3.4 的一次最终检查/回归与 T3.5 的 3–5→10–20 人试点均以真实门槛满足为前提。人数、5–8 活跃 Session 或容量没达到就记录未验，不制造压测负载、不伪造出口通过，不自动改版本或发布。
