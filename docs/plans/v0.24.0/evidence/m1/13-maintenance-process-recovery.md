# M1-T5.4：实际进程中断与当前基线保全恢复

基线 `82a1da3d6f83a26474e1d3fd4e1fc256fc40a691`，Windows x64 / Rust 1.99.1，默认 feature，master 主工作区顺序执行，无子代理。用户要求持续推进 M1、只做核心测试、只本地提交不推送。本包只增加测试/精确基线 SQL 夹具与文档，未修改产品源码、DDL、依赖或配置默认值。

**T5.4 Windows 核心验收通过，M1-T5 出口通过。** 两个实际核心用例通过，合计 9 个 service 子进程、3 个真实升级写进程；不重复 T5.1–T5.3 已通过的 app/adapter/后台回归。原全量回归及 workspace all-targets 配方按用户约束不执行，不宣称全仓库通过。

## 实际 service 进程

[进程报告](logs/t54-service-report04.json)记录实际 Cargo 构建的 `zen-agent-service` 路径、SHA256、PID、退出码、租约/fencing、schema 与 epoch 摘要。两个独立场景各启动三次 service，未使用已安装旧 binary、手调 handler 或取消观察程序冒充 service 生命周期。

| 切点 | 真实持久状态与中断 | 重启/重复启动结果 |
|---|---|---|
| claim 后、回填事务提交前 | worker 已提交 RUNNING/holder/token；测试专用 metadata 触发器中止回填事务，并中止终态提交；FTS=0、output=None。强制终止第一个自有 service，非零退出 | 第二个 service 在原 lease 未过期时保留原 owner/token；实际过期后领取更高 token，真实 FTS=4、ready=true、SUCCEEDED |
| 回填完成、终态事务提交前 | 实际 FTS=4 已提交；测试触发器仅拒绝终态事务，job 仍 RUNNING/output=None。强制终止第一个自有 service，非零退出 | 原活租约不被抢占；过期后幂等回填并提交成功。旧 holder 的终态写入被现有契约明确拒绝，完整已完成记录不变 |

触发器只存在于自有测试数据库，产品没有新增 failpoint 或暂停接口。第一种场景是回填事务失败后、完成持久化前的领取状态，并非声称在 handler 第一条语句前暂停。第二、第三个 service 均经 Windows **私有隐藏控制台原生 Ctrl+C、exit 0** 正常退出；第三次启动后队列仍只有原两条，schema/epoch 不变、integrity_check=ok。

两个场景都预置过期的未知效果 RUNNING 记录。实际 startup recovery 将其置 RecoveryRequired，不重新领取、不产生 output；原 token 不增加、runnable API 排除它。只有已知幂等 FTS 恢复，不重放未知效果。

Windows helper 将 PID 与原生 creation-time 绑定，拥有专用进程 handle；Ctrl+C 发送前确认控制台仅包含目标 service 和发送器，信号不会到达用户终端。失败清理只终止自有进程。Unix 分支使用自有 PID 的 SIGINT，但本次未执行，不能记为 Linux 证据。

## 当前开发基线升级与恢复

[恢复报告](logs/t54-restore-report02.json)记录 3 个自有 writer 切点、3 个实际 service PID、备份 manifest、schema/epoch 摘要及保全结果。夹具 SQL 从用户确认的 `5c72a0ec9e6f54302b139c78f4a7cc63bb047133` 的 schema.rs 精确提取；核对该文件至本包基线只有 maintenance 三列和两索引的变化。在当前 fenced 合成库重建该受影响表的精确 11 列结构，保留原 epoch，不宣称历史发布 binary 升级兼容。

| 场景 | 实际结果 |
|---|---|
| 升级前 writer 中断 | 实际 child 到达 barrier 后被终止，旧表 11 列、正文和 epoch 保留 |
| 未提交事务内中断 | child 在真实 SQLite 事务中 ALTER 并写 sentinel，强制终止后两者回滚；11 列、原正文、integrity 均正确 |
| 部分 DDL 已提交 | claimed_by 已提交，后续 lease DDL 和 sentinel 未提交时中断；重开恰为 12 列，未提交数据不出现 |
| 实际 service 升级/重复启动 | 禁用调度的实际 serve 子进程补齐 14 列/索引，RPC 各 worker 零 tick；两次均原生 Ctrl+C exit 0，schema/epoch 摘要相同 |
| 原快照与最新保全 | 停全部自有写者、checkpoint busy=0、VACUUM INTO 与 epoch 精确复制；两个独立 manifest 均有路径/字节数/SHA。不覆盖源库或旧快照 |
| 不完整恢复反例 | 恢复原快照到独立拒绝路径，新增 memory 丢失、已撤销 token 重新有效；演练断言明确拒绝此结果 |
| 正确保全恢复 | 最新一致副本恢复到另一全新路径；原正文、新 memory 的原 ID/owner/正文、token 撤销均保留；旧/新增未知效果记录仍 RecoveryRequired，不自动执行，active grants=0 |
| 实际恢复库启动 | 新 profile 明确指向新恢复目录、禁用 scheduler；实际 serve/RPC 成功，原生 Ctrl+C exit 0；再次核对撤销、未知记录、epoch 及两个不可变快照 |

这里的 schema writer 是实际自有写进程，验证与生产相同的增量 DDL/事务重开契约；**不声称在生产 migration 函数内部命中暂停点**。恢复采用完整最新一致状态，不做任意跨库导入、授权重放或未知作业重放。`live_writes_permitted=false` 是演练操作规约与断言，**不是新增通用产品恢复/写入开关**；未知效果仍须人工处置。

所有数据、备份、epoch、拒绝副本、恢复副本、导出与进程日志保留在报告列出的专用 `target/v024-m1/.../process-drills/t54-*` 目录，不触碰用户库，不清空 target。复核四个原/最新快照文件 SHA 不变。

## 命令与纠错证据

| 记录 | 实际结果 | 归因 |
|---|---|---|
| [core01](logs/t54-process-core01.json) | 0 PASS / 2 FAIL | 夹具 canonicalize 产生 Windows `\\?\` URL，初始化即失败，没有实际 child；不算产品行为 RED |
| [core02](logs/t54-process-core02.json) | 1 PASS / 1 FAIL | 升级/保全恢复全程通过；进程用例初始化备份路径 256 字符、加 journal 为 264，SQLite 打不开。仅缩短该场景目录，不重跑已通过恢复用例 |
| [core03](logs/t54-process-core03.json) | 0 PASS / 1 FAIL | 已到达实际 crash/restart/SUCCEEDED。测试误将终态旧 holder 拒绝期待为 StaleFence；现有 rejected() 对终态定义 InvalidState，对 RUNNING token 不符才 StaleFence |
| [core04](logs/t54-process-core04.json) | 1 PASS / 0 FAIL | 精确断言终态 InvalidState，并增加完整已完成记录不变断言；两个进程切点均通过；另 3 项过滤 |
| [叶文件格式](logs/t54-leaf-format01.json) | exit 0 | 新增两个 Rust 测试文件 rustfmt check |

首次自审核对并修正了夹具授权查询为真实 `approval_grants_v1.grant_state`。未修改产品来迎合测试，不降低 lease、数据保全、原生退出或未知效果的断言。5 份命令记录中 15 份输入快照 SHA 全部核对正确，最终三个输入与最后快照一致；core02 已通过的恢复用例/公共 helper 与最终源码逐字一致，后续仅改另一用例。SQL 夹具与 git 中 5c72 的 DDL 精确一致。构建保留既有弃用警告，未测试 Windows verbatim/超长路径兼容。

## M1 阶段审查与下一步

| 父任务 | 本次审查结论 |
|---|---|
| M1-T1 | T1.1 完成；T1.2 本地模式/重开/故障已验证，真实模型固定事实 QA 与完整生产语义交叉证据仍待补 |
| M1-T2 | 已完成，授权读取与 operator 投影证据保留，本包未重跑 |
| M1-T3 | 已完成核心验收，真实 ONNX 策略/质量证据保留，容量压测按用户约束未运行 |
| M1-T4 | T4.1–T4.3 完成，T4.4 Windows 核心通过；Linux 信号、Team Docker/真实渠道现场仍待补 |
| M1-T5 | T5.1–T5.4 当前 Windows 核心出口通过：真实 FTS、真实受限 summary、rescore 明确 unsupported/FAILED、租约恢复与数据保全；不宣称实现 rescore 算法或 Linux 实测 |

M1 工作包 **14/16**、父任务 **3/5**，全版 **6/21**；`implementation_complete=false`、`release_ready=false`。M1 未通过，不进入 M2。按用户持续执行要求继续 T1.2 与 T4.4，不能用环境缺失或文档存在替代验收。
