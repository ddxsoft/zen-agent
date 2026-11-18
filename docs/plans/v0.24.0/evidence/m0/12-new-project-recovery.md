# M0新项目范围确认与补充恢复演练

用户已确认：项目尚未上线、没有发布、没有需保留的历史数据或历史兼容需求；以当前开发基线为起点；回退按保留新增写入、未知执行不重放的建议执行。该明确决定替代09/11中B01–B03的待确认状态，**不把既有失败或未验证平台改写为通过**。

开发起点固定为 `5c72a0ec9e6f54302b139c78f4a7cc63bb047133`（20个Cargo包仍为0.20.0-alpha.1，非已发布版本号）。个人/Team当前源码产生的数据格式为唯一开发基线；CLI/TUI/ACP/Web/Mobile使用同一源码基线配套构建。无历史发布支持窗口、旧客户端或外部RPC兼容义务；历史二进制启动为N/A。今后首次形成发布/数据兼容承诺时另行建立版本矩阵，不能永久以“新项目”跳过迁移。

回退默认不丢弃任何恢复点后写入；先停全部写者、导出一致的最新数据及撤销事实到独立保全副本，再恢复到全新路径。仅经过明确验证的纯数据导入允许恢复，授权/grant及副作用未知作业不能自动重放；有未核对项时不开放写入。这里没有清空任何用户目录或删除旧迁移模块的授权。

## 执行清单

- [x] 当前基线新建fenced runtime及access库、重复打开，记录schema/epoch和可执行文件/依赖指纹。
- [x] 创建合成会话、memory、后台执行未知状态、access receipt、Team token及输出/checkpoint文件；停自有写者后SQLite一致备份，manifest覆盖数据库、epoch、产物、checkpoint及校验摘要。
- [x] 在自有子进程中打开当前库并持有未提交事务，确认写入阶段后中断该child；重开验证未提交数据不出现、已提交数据完整。不声称这是service Unix信号或未来迁移所有阶段测试。
- [x] 在快照后新增纯数据/产物，撤销token；创建最新一致保全副本和显式导出清单。恢复快照到新路径，模拟错误恢复未重施撤销/未导入新增数据时验收拒绝；补齐纯数据及撤销后通过。
- [x] 对恢复库调用真实后台recover API：EXECUTING超时转RECOVERY_REQUIRED，runnable不包含该作业，不执行未知效果；审批权威/grants不导入活授权。仍有未知效果时演练验收要求不开放写入。
- [x] 使用当前编译库重开和实际service只读gate命令校验恢复副本，核对摘要/hash/身份隔离，所有原库/快照/最新保全副本保持独立。
- [x] 审核证据后同步09/11及版本状态；平台/真实Docker/模型、原有红测保持下游义务，M0基线通过不代表产品或发布完成。

执行人Codex，决策人用户；正式部署前由用户指派存储/安全/运行时维护角色，尚无正式运维交接。仅本地Windows、真实SQLite/编译库及自有进程；不连接外部用户服务。

## 实际结果与证据

[范围决定](logs/t32-new-project-decision.json)、[探针](probes/current-baseline-recovery.rs)、[最终r02数据](logs/t32-current-recovery-r02-data.json)、[快照后导出清单](logs/t32-current-recovery-r02-export.json)。两轮都使用同一产品源码；r01编译/运行exit0（4.923s/11.616s），有一个观察程序未用import警告；r02去掉该import并补正文精确值、receipt全字段相等检查，编译/运行exit0（3.701s/11.264s），编译无警告。两轮源码快照/依赖绑定分别保留，未覆盖原结果。

| 场景 | 实际断言 / 结果 |
|---|---|
| 首次安装/重复打开 | fresh_kind=FreshInstall；重复AlreadyFenced，epoch文件hash不变。Team owner/workspace和当前schema按现实现新建，access user_version由当前connect生成 |
| 一致备份 | 停自有写者后checkpoint busy=0、runtime/access分别VACUUM INTO；manifest列5个文件的相对路径/字节数/SHA256（两库、epoch、artifact、channel checkpoint），副本互不覆盖 |
| 中断写入 | 自有child在真实SQLite事务UPDATE后写barrier、尚未commit时被中断，exit1；重开原正文COMMITTED_BEFORE_BACKUP保留，UNCOMMITTED_M0_SENTINEL未落库，integrity_check=ok |
| 不完整恢复反例 | 初次恢复点中无快照后memory、旧token又可用；演练验收明确拒绝这种恢复结果。该反例说明必须核对最新撤销与新写入，不是修改产品鉴权以求通过 |
| 保留新写入 | 保存完整最新一致副本和独立导出；只重导入显式列出的纯数据：新memory、新session、原id/全字段一致的不可变receipt；artifact及checkpoint采用保全版本。恢复后2个session/2条memory、两条receipt及最新文件都保留，外owner读取receipt仍拒绝 |
| 授权/未知效果 | 当前API重施token撤销；active grants=0，不重放审批权限。真实recover_expired_background_jobs将EXECUTING转RecoveryRequired，runnable排除该job，演练没有执行该副作用；因为效果仍未知，保守验收结论为不开放写入 |
| 当前真实binary读取 | `zen-agent-service check-team-open-gate --database-url sqlite://<新恢复目录/authority>` exit0，data_ready=true；binary SHA记于数据。只读所有权gate成功不等于未知效果已解决或可以放开写入 |
| 原副本保护 | 两个manifest的所有文件在恢复后重新核hash一致；当前源库、原备份、最新保全与恢复副本均位于专用target下的独立路径，不触碰用户库 |

这里的“验收闸门”是演练的操作规约与断言，**不是已实现通用产品恢复命令或自动写入开关**。receipt导入仅为已知合成fixture的显式allowlist配方；未来真实部署须逐数据域验证，不推广为任意库的通用恢复工具。未测试未来schema升级、历史二进制、service完整serve/shutdown、Unix、真实Docker/Feishu/模型；这些缺口保留原后续任务归属。未发布新项目不要求已发布历史版本升级，原有legacy红测保留用于将来相关代码修复/清理的判断。

B01/B02由用户明确新项目边界关闭；B03由用户批准的保留策略和本包当前格式演练关闭。M0可以重新验收为3/3，M1–M3、implementation_complete及release_ready不因此变为完成。将来任何首次发布承诺或schema变更，都要重新定义受影响数据/客户端范围并补相应恢复验证。
