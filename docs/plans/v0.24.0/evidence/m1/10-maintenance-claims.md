# M1-T5.1：maintenance 领取、租约与恢复

起点 `00b38dbff4c547ce52765bae434724298f0c8fc3`，2026-11-19。在master主工作区顺序执行，无子代理/worktree；核心测试、仅本地提交，不推送远端。沿用未发布新项目的当前开发基线，不建立历史发布兼容层。

## RED 与核心验证

[t51-baseline-red01](logs/t51-baseline-red01.json) **0 PASS / 3 FAIL**，运行的是原接口和原helper：两个独立SQLite连接按原helper的list→raw update序列领取后，旧快照仍能覆盖完成；无租约RUNNING重开后仍滞留；`{malformed`解析错误中断整批。它证明缺少原子领取/隔离和恢复，不冒充外部重复副作用证据，也没有用新API未定义的编译错误代替RED。

| 命令记录（完整参数、UTC、exit code及源码SHA） | 实际结果 | 核心范围 |
|---|---|---|
| [t51-store-core01](logs/t51-store-core01.json) | 5 PASS | 双连接争抢/旧token/续租/精确过期；有效backfill与未知效果恢复；malformed/unsupported继续批次；continuation入队故障回滚；当前fenced基线DDL/备份/重开/保全副本 |
| [t51-domain-core01](logs/t51-domain-core01.json) | 1 PASS | 生命周期、Claim和Failure序列化往返 |
| [t51-legacy-r05-01](logs/t51-legacy-r05-01.json) | 1 PASS | 原R05形态：畸形payload、无租约RUNNING明确FAILED，不重排 |
| [t51-backfill-contract-01](logs/t51-backfill-contract-01.json) | 2 PASS | 既有真实FTS完成与分段回填；强化未ready时成功数0、CONTINUED、ready=false |
| [t51-lifecycle-contract-01](logs/t51-lifecycle-contract-01.json) | 1 PASS | 既有maintenance独立于Task/Session的领域契约 |
| [t51-format-01](logs/t51-format-01.json) | exit 0 | 5个leaf Rust文件；lib/mod/schema及原大型测试只作必要窄改 |

共**10 PASS / 0 FAIL / 0 ignored**。首轮实现后5项存储和1项领域用例全部通过。随后仅追加一项旧R05状态用例，并执行直接相关旧契约；原5项及公共夹具字节未改，不整组重跑。未执行app/service/workspace全量回归、容量压测或已通过的T4进程用例；原有fetch_update弃用警告保留。

## 存储协议与消费者

新增MaintenanceClaim、MaintenanceSuccess、MaintenanceFailure/Code、MaintenanceRecoverySummary及claim/renew/finish/recover Port。原无条件update接口移除，当前全部消费者同步；create只接受新PENDING记录，不能借创建入口覆盖既有任务或伪造RUNNING。原helper公共入口保留，内部改走领取和带租约校验的完成协议；未新增生产worker。

领取前使用BEGIN IMMEDIATE取得SQLite写者保留，再在同一事务内查到期记录并写入holder、expiry和递增token。测试使用两个独立连接池，证明同ID只有一个owner。完成/续租同时匹配ID、holder、token、RUNNING及数据库中尚有效的租约；到期瞬间不能续活或完成，重排再领后旧token不能覆盖。未知ID、错误状态、旧fence有明确MutationOutcome。

续租单调延长数据库租约，同holder/token的Claim副本在续租后仍可完成，不要求副本中旧expiry等于数据库新expiry。新租约统一UTC固定9位小数；当前基线due_at经SQLite粗筛再按Rust精确时间判断，避免RFC3339变长小数的字符串次序导致越过到期边界。claim批次1..100、正TTL，holder有界。

只有memory_fts.backfill按当前全局维护范围查重：PENDING、RUNNING、RECOVERY_REQUIRED均阻止自动再造同类任务；创建与返回实际canonical记录在事务内完成。其他未来类型没有盲目按job_type合并。分段终态与显式下一段插入同一事务，真实SQLite触发器注入入队失败后，原任务保持RUNNING、下一段不存在；解除故障后只提交一次。

| 结果 | 生命周期/后续 | 成功计数 |
|---|---|---|
| 真实FTS ready=true | SUCCEEDED，无continuation | 1 |
| 当前分段完成但索引未ready | CONTINUED，原子插入下一PENDING段 | 0 |
| InvalidInput / Unsupported | FAILED，保留明确原因，继续批次 | 0 |
| 明确可安全重试的依赖失败 | PENDING，30秒后再领、新token；释放旧领取 | 0 |
| OutcomeUnknown | RECOVERY_REQUIRED，不自动重放 | 0 |

**计划裁决：** 在RecoveryRequired之外增加终态Continued。原计划既要求“终态与下一段入队原子提交”，又要求“索引未ready不能标成功”；Continued同时表达这两点。不是将部分回填标成SUCCEEDED。领域状态及SQLite映射已同步，T5.2消费者须分别统计成功/续段/失败，不能把processed当success。

恢复只处理过期或当前基线无领取信息的RUNNING：合法memory_fts.backfill属于已验证幂等白名单，重排为PENDING；畸形backfill明确FAILED；其他未知效果保留RECOVERY_REQUIRED。有效租约不抢跑，显式RECOVERY_REQUIRED不自动转回队列。payload必须是对象，batch_size缺省100、显式值1..10000；非法值不能静默改成成功参数。存储异常直接报错，保留领取供后续受控恢复，不伪装业务成功。

## 当前基线迁移与保全副本

maintenance_jobs增加claimed_by TEXT、lease_expires_at TEXT、fencing_token INTEGER NOT NULL DEFAULT 0及两个查询索引。各字段安装可重复重开；没有合并background_jobs、删除队列/FTS表、变更依赖版本或引入M3通用框架。

`v024_t51_schema_restart_and_preserved_recovery_copy`在自有临时目录中创建实际fenced库，将maintenance表设为任务起点的当前DDL形态，保存无租约RUNNING事实并VACUUM INTO不可变前置副本。模拟已提交第一列claimed_by后的中断，再走真实fenced connect补齐其余列和索引；重复重开仍能读取原事实。

升级后新增另一任务并保留其OutcomeUnknown，通过当前数据再创建保全副本。只读副本integrity_check=ok，两个RECOVERY_REQUIRED事实及升级后last_error内容保留，原备份SHA在全程前后一致。没有拿旧备份覆盖当前库，未知效果保持不可领取。

这是受影响maintenance数据的实际SQLite备份、部分DDL中断、重开及只读保全副本验证；未执行OS断电/kill，也未把单个数据库副本声称为可直接激活的全域恢复目录或旧binary兼容副本。M0批准的保留新增写入/撤销及禁止重放未知效果规约保持，不重复全域权限/工件演练。

[完整性审计](logs/t51-audit.txt)核对7份命令记录、53份不可变快照SHA。产品、领域、Port输入自首轮GREEN后未改；两份早期通过记录中的测试文件只追加原R05用例，原测试/夹具全部字节前缀一致，追加用例另行通过。后续命令与最终源码一致。按用户禁止子代理要求，由执行者审查整个范围，未派发独立审查代理；未发现本包阻塞问题。

T5.1完成，M1工作包**11/16**、父任务**2/5**、全版**5/21**。下一包T5.2注入生产依赖并接入scheduler生命周期；本包手动helper通过不等于生产维护已启动。T1.2质量矩阵、T4.4 Linux/Team现场继续待验，implementation_complete=false、release_ready=false。仅本地提交，不推送远端。
