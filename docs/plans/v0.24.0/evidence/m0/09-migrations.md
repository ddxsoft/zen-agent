# M0-T3.2 数据版本、迁移窗口与恢复

历史采样源码 `d36ce4ea83d37da170e9364c57e6adb312a1e184`，Windows/debug、默认配方、独立合成数据。**用户已确认新项目、未发布且无历史兼容需求，以 `5c72a0ec9e6f54302b139c78f4a7cc63bb047133` 为当前数据与配套客户端开发起点。** B01/B02已按此明确边界关闭；保留新增写入/撤销事实、不重放未知效果的回退规约和当前格式演练见[补充证据12](12-new-project-recovery.md)，B03已关闭。Cargo的 `0.20.0-alpha.1` 仍不是已发布版本号。[支持义务](08-support.md)继续生效。

下表schema/历史fixture信息是现实现与既有实验的证据，不构成历史发布支持承诺；表中原采集时尚未确定的“发布版本下限”统一由上述当前commit起点替代，历史数据/旧客户端兼容窗为N/A。将来首次发布、引入schema变更或承诺旧客户端时，重新建立对应窗口与恢复验收，不允许从“新项目”推导可永久跳过迁移。

## 数据与读写者矩阵

| ID / 域 | schema与可追溯证据 / 支持下限 | 旧/新读写者与权威、映射 | 窗口、切换/退役条件及恢复处置 |
|---|---|---|---|
| D01 审批/ownership | v0192-approval-store.sql 引入 `0cef566ff26b0f2de6ac05c1e58c5bb3889c2010`；v0200 fence: runtime-v0200.sqlite3 + epoch-v0200.json；内置authority表。**当前基线起步，历史发布支持N/A** | 旧remembered/PENDING/APPROVED全部失活，保留审计；新scoped requests/grants/intents与audit breaker为权威，不从runtime_events重建授权。个人先显式local ownership保留workspace；Team无可信owner拒绝，nil sentinel不能登录 | 禁止删迁移/fence/旧audit。停所有写者，备份整个layout及相邻migration artifacts；重复启动须epoch稳定。回退只能独立去授权副本+匹配二进制，不能直接打开fenced目录或恢复旧权限。安全/存储角色在M2-T7及任何schema写入前确认下限/窗口 |
| D02 memory reliability/deposition | memory_reliability_metadata.schema_revision=1；duplicate_key_version/source_digest/run.session_id等；当前合成legacy recipe见 `8ffbd1618bc1d905f032aa8e5e84b8c82cbbbbad` 的v0201_memory_migration_smoke；**不是发布旧库证明** | 旧memory/deposition→当前store；启动前VACUUM INTO一致备份，事务升级/去重键转换；拒绝unsupported revision及readonly升级 | 保留旧读写结构直到批准数据下限、历史数据验证及回退。备份在authority fence外，校验权限/hash/integrity。旧二进制不可直接降级；M1-T2/M2-T4前由存储/检索确认 |
| D03 FTS v1/v2 | memory_fts_metadata、memory_fts_v2_metadata.lexical_revision=2；ready_on检查覆盖/去重/孤儿；当前基线起步，历史发布支持N/A | memories为正文权威，memory_store::sync_memory_fts_row同时更新两索引，backfill两者；v2未ready可走v1/词法后备，maintenance memory_fts.backfill关联 | 当前双写保留；仅在所有读者迁移、真实backfill/rebuild/授权召回/性能及恢复通过后退役v1。M1-T5补worker/RUNNING恢复先于M2-T4索引清理；snapshot恢复须正文+索引同一恢复点，新写入不得只丢索引对应正文 |
| D04 semantic/vector | team_semantic_owner_schema；partition_key、generation STAGING/ACTIVE/PREVIOUS/OBSOLETE；每partition唯一ACTIVE、identity/source_revision/digest/lease；当前基线起步，历史发布支持N/A | owner namespace迁移把旧global generations置OBSOLETE，不能把全局USER重新共享；memory正文权威、向量为派生缓存；Team for_owner写/查与运维必须一致 | 保留词法降级；重建用新generation+检查identity/watermark再CAS发布，旧generation按lease退役。M1-T3前完成分区决策；恢复正文后重新校验identity，不能盲复活旧global index |
| D05 background/scheduler | background_jobs.lifecycle_state与execution_state分列；lease/fencing_token/attempt_count；无统一发布schema版本号。T2.3 app recovery6及SQLite2 PASS；当前基线起步，历史发布支持N/A | 旧RUNNING且无lease/token→RECOVERY_REQUIRED，完成/失败/取消映射各状态；CLAIMED过期可回收；EXECUTING结果未知不可自动重放。作业记录/claim/CAS为权威，不以task事件替代事务 | M1-T5/M3-T3前给每job_type业务结果及幂等/补偿契约；未知副作用人工核对并审计后决定，保留队列，不通过合表解除状态不确定性。备份须所有任务/scheduler数据一致，新写入重放仅限被证明幂等类型 |
| D06 maintenance | maintenance_jobs独立状态PENDING/RUNNING/SUCCEEDED/FAILED；无发布版本标记；R05 RUNNING不可恢复已复现，当前基线起步，历史发布支持N/A | helper只查PENDING，解析/存储错误可在RUNNING逃出；未知类型明确FAILED。FTS backfill可幂等性验证，不推广到所有后台任务 | 维持独立队列，不在M0合并background表。M1-T5定义claim/recovery/业务结果，再决定兼容旧RUNNING如何审计恢复；已入队payload不得静默清空 |
| D07 stewardship/其他调度记录 | stewardship_goals、scheduler_recovery_previews、scheduler_operator_audit_events等由schema.rs幂等建表/ensure_column，当前基线起步，历史发布支持N/A | goal/计划/恢复preview与operator审计具有各自身份/事务边界；不能因聚合Port就假设一事务或迁到runtime_events | 保留schema/读写者；M2-T2/M3-T3先用当前/批准旧fixture对goal、job、preview/audit跨表摘要与未知执行恢复验证；无证明不合表、不删除 |
| D08 Mobile/access/output | PRAGMA user_version 0新装→1access→2outputs→3exports→4Team ownership；其他值unsupported_access_schema。0004来源 `93b8038cdb8c55d928afb02a9cfc2be498e4de01`；**本轮以当前commit新建格式起步，1..4仅为实现识别范围** | 独立access库：owner(issuer/sub/instance)绑定；session唯一、(owner,session,client_message_id)幂等、每session单execution_blocked；user_id新增列旧NULL保持不可访问，不猜owner。ready document/frozen context保留，generating/validating重开中断且blocked | 保留与runtime分库，合库收益/事务收益未证实，M0不合并。M3-T5前确认旧客户端与身份映射、user_version fixture全矩阵；备份runtime+access+文档目录同一停机点；禁止把中断output当新执行 |
| D09 Team身份/token/workspace | team_users/identities/provider external_id、projects/members、workspaces与唯一默认workspace、team_api_tokens hash/expires/revoked；当前基线起步，历史发布支持N/A | Team可信user/project/workspace，与Mobile owner不是同一身份；token过期/撤销/禁用仍拒绝；旧owner不补猜，迁移gate保持拒绝 | 不合并Mobile token/owner表；M3-T5前确认人员/客户端版本与离线token处置。恢复备份不能使已撤销token复活；恢复后先吊销/轮换与核对外部身份，再开放写入（操作协议尚待安全负责人确认） |
| D10 外部客户端/RPC/Wire | 当前CLI/TUI/ACP/Team Web及Mobile使用不同入口；现有Wire optional/unknown值回归通过，未提供发布客户端fixture或最低版本清单 | 同URL不代表同资源；Team未迁移RPC继续team.migration_required，不能开放旧调用绕鉴权；客户端重试保持原client id/digest | 用户明确无发布/历史客户端义务，以5c72a0ec配套构建起步；弃用窗口N/A。未来首次发布及M3入口变更前仍需验证当前客户端/身份/回退；此范围来自明确决定 |

源文件：`crates/zen-agent-adapters/src/sqlite/{approval_migration,local_session_ownership,memory_migration,memory_store,memory_fts_v2,semantic_memory_schema,schema,background_job_store,maintenance_job_store,team_schema}.rs`，`src/mobile_access/sqlite.rs`及`migrations/0001..0004`；具体调用/保护映射沿用02/03/06。表中的恢复方式是所需操作协议，不是全部已演练结果。

## 实际运行与限度

| 命令记录 | 实际结果 | 可支持的结论 / 不能支持的结论 |
|---|---|---|
| [t32-approval-unit](logs/t32-approval-unit.json)，cargo test -p zen-agent-adapters --lib approval_migration -- --nocapture --test-threads=1 | exit101；harness2 PASS/2 FAIL，85filtered | pending backup hash mismatch拒绝PASS；symlink测试因Windows缺特权打印SKIP后返回ok，**不是链接覆盖PASS**。十故障点循环在首轮resume遇team.migration_required，不能记10点通过；temporary marker测试因阶段未建立报os2 |
| [t32-memory](logs/t32-memory.json)，--test v0201_memory_migration_smoke | exit0；4 PASS | legacy_upgrade_repeat_and_independent_backup_restore；fenced_authority_migrates_actual_database_and_repeats；invalid_history_and_interrupted_transaction_preserve_legacy_schema；readonly_legacy_connection_refuses_upgrade。事务abort为故障注入，不是OS崩溃/未来v024迁移 |
| [t32-mobile](logs/t32-mobile.json)，--test mobile_output_restart --test mobile_restart_smoke | exit0；output1 PASS，process restart **0 tests** | output真实SQLite close/reopen保留Ready/document/frozen/generation，未完成转Interrupted且execution_blocked；restart受cfg(unix)限制，Windows零发现为NOT_RUN，不能计PASS |
| T2.1 migration、staging、document_restart | 沿用 [05](05-regression.md) 的同产品源码证据，不重复跑 | 3/3、2/0/1ignored、0/2；document restart在authority初始化失败，真实产物重启仍未验证 |

以上新Rust目标harness合计7 PASS/2 FAIL；其中1个PASS其实内部SKIP，故有效验证6 PASS、2 FAIL、1 SKIP；0发现目标单列。原始Cargo完整日志使用同名.log，不能用外层capture退出0覆盖命令失败。

### 组合演练：个人ownership → 迁移 → 回退/恢复

[approval-recovery.rs](probes/approval-recovery.rs)，[r01数据](logs/t32-approval-recovery-r01-data.json)，编译exit0/2.470s、运行exit0/5.733s。**使用仓库原有v0192合成fixture，未增删fixture表来规避错误。** 创建后checkpoint并关闭连接，复制迁移前原库并记录SHA256；Team prepare拒绝；显式local prepare更新1、重复0且保留fixture-workspace；再次关闭后复制prepared snapshot。

公共迁移API返回MigratedLegacy，内置backup hash等于prepared snapshot；remembered从2到0，inactive audit=2，grants=0，两个旧请求无活授权；1条历史task保持。再次启动AlreadyFenced、epoch文件字节不变。去授权rollback copy保留历史/拒绝旧权限，重复目标拒绝覆盖。将最初快照恢复到**全新路径**，校验hash后重新prepare+migrate，仍audit2/grants0/活授权0/历史task1。Team在迁移后仍拒绝nil owner。这里的历史断言是fixture task，不是runtime_events完整回放。

### 中断演练：自有迁移子进程

[approval-interruption.rs](probes/approval-interruption.rs)，[r01数据](logs/t32-approval-interruption-r01-data.json)，编译exit0/2.311s、运行exit0/3.608s。准备同一合成fixture及local ownership，一致关闭后留hash；启动自有迁移child，观察到持久marker `BACKUP_VERIFIED` 后kill，子进程退出1，退出后marker仍为该phase。重启公共迁移返回MigratedLegacy，再次AlreadyFenced；backup hash不变，旧活授权0/remembered0/audit2/历史task1。

这是 **Windows上当前迁移的一次真实进程中断**；采样到kill之间存在竞态，退出后phase已记录，不声称精确指令点。没有证明全部10个私有故障点、旧二进制兼容或任何尚未实现的v024 schema。探针只终止自身创建的临时child，不操作用户服务/数据；编译参数、绑定与源码快照保存于同名前缀记录。

## 停机、备份与回退配方

1. 决定被支持版本、模式、身份来源及迁移清单，停止service/channeld/CLI等所有写者；记录二进制commit/hash、schema/epoch、配置版本、DB路径及文件权限。拒绝混跑旧writer。
2. 使用SQLite一致备份（如VACUUM INTO）或checkpoint成功且所有连接关闭后复制；authority目录包含DB/epoch及实际sidecar，迁移中的相邻marker/pending/stage/backup也属于恢复清单；access库、产物及channel checkpoint纳入同一停机恢复点。验证hash、integrity及摘要，保留原副本，不能在线只拷.db。
3. 对**批准下限及各中间schema**副本逐个升级：注入每个持久阶段中断→重启→重复启动；比对schema/历史/owner/授权拒绝/epoch/job/output状态。未知执行结果仍blocked。新schema尚未实现时本项只能保留验收配方，证据归后续实现任务。
4. 保持停机，将备份恢复到新路径，用与备份匹配的当前基线二进制/编译库读取；先去授权并核对token/撤销状态，不覆盖现库。历史二进制启动在原采样时未执行，现因没有发布及历史兼容义务为N/A；未来跨版本恢复仍须与相应二进制验证。12已补当前service真实只读gate及编译库恢复。
5. 恢复点之后新写入先导出清单与审计（会话、作业、审批、access/output、产物），对已证明可安全恢复的纯数据制定重导入；授权及未知副作用不能自动重放。**用户已批准保留新增写入、不默认丢弃、未知效果保持阻塞**；12已验证完整最新保全副本、显式纯数据导入、撤销重施和RecoveryRequired。任意真实数据域尚无恢复配方时保持停机，不以本次合成配方替代通用产品功能。

## 原阻塞的决策与解锁状态

| 原阻塞 | 决策人/执行与条件 | 当前状态 |
|---|---|---|
| B01 最低数据版本 | 用户明确当前开发起点；Codex核对/演练 | 已关闭：未发布新项目，个人/Team当前commit格式起步，无历史必保数据，不要求历史升级 |
| B02 最低客户端与窗口 | 用户明确无发布；Codex同步边界 | 已关闭：CLI/TUI/ACP/Mobile/Web同一commit配套，历史客户端/外部已发布RPC窗口N/A；现有身份拒绝契约保留 |
| B03 安全回退与新写入 | 用户批准保留策略；Codex执行12 | 已关闭：当前格式新装/中断/恢复/新写入保全/撤销重施/未知效果拒绝重放有实际证据；未定义的未来变更另验 |
| B04 实机恢复覆盖 | 部署/安全角色在真实部署前指派 | 继续未验证：Linux/Docker、Unix进程重启、file symlink及完整文档后端；保留原M1–M3/发布前置，不阻止新项目M0基线交付 |

本包在用户明确范围决定和12的对应演练后完成，M0-T3可重新验收。历史测试失败仍为失败，不因无历史兼容需求自动改绿或授权删除迁移；正式部署/发布与未来schema迁移各自验证，M0通过不代表产品完成。
