# M0-T3.4 出口审查与后续交接

审查范围从 `fa72497c` 起，原审查至 `5c72a0ec`，本次增加用户新项目范围决定与[当前格式恢复演练12](12-new-project-recovery.md)，2026-11-18（本地时区）；Windows/debug，主工作区master顺序执行，无子代理、无worktree。产品源码、既有测试、Cargo.toml/Cargo.lock均未修改。

**M0基线阶段出口通过：父任务3/3，全版3/21，11/11工作包完成。** 用户已明确未发布新项目、无历史兼容需求，以 `5c72a0ec9e6f54302b139c78f4a7cc63bb047133` 为当前数据与配套客户端开发起点；已批准保留新增写入/撤销、未知效果不重放的回退规则，12的实际恢复演练已通过。M1–M3未启动，产品失败和环境缺口仍归后续任务，implementation_complete=false、release_ready=false。

## 父任务与硬出口

| 检查 | 结论 | 证据与实限 |
|---|---|---|
| M0-T1：实际源码/环境/feature/消费者、依赖/调用链/Port、性能基线 | 基线交付完成 | [01](01-environment.md)–[04](04-performance.md)；20包、31占位逐文件、normal/all Windows/Linux图。空target构建1150.841s、无变更1.740s，CLI/SQL/SQLx/history样本；Linux编译、release、增量重编译、峰值堆内存及服务就绪仍未验证，不作收益承诺 |
| M0-T2：既有结果、历史失败、跨包契约及关键假设 | 基线交付完成 | [05](05-regression.md)–[07](07-reproductions.md)；首批200/23/1ignored、契约374/29/1ignored、关键目标108/1/0ignored，均为各批数，跨批可能重叠，不当唯一测试总数。workspace all-targets check通过；所有失败归属/未知原因保留 |
| M0-T3：支持、最低版本、迁移/回退、入口与责任 | 完成 | [08](08-support.md)–[10](10-http-platform.md)与[12](12-new-project-recovery.md)；S01–S10/D01–D10/H01–H07边界保留；当前commit起步，无历史发布数据/客户端窗口。用户决策、Codex执行；正式部署角色部署前指派。新装/中断/一致备份/恢复/新增数据和撤销保全、未知效果拒绝重放有实际证据 |
| 关键假设有复现或明确缺口 | 已分类；不是产品全通过 | R01受控预算约束丢失；R02 Tool无正文但最终System有正文；R04实进程无接线；R05错误RUNNING重开不恢复。R03/R06/R07上层及真实模型/Docker/身份工具链路仍未验证，均有维护角色/解锁任务 |
| 活跃保护对象及入口职责明确 | 已登记，继续保留 | broker C07、migration C08、fail-closed C09、daemon C10、maintenance C11、旧HTTP C12；契约C01–C35与消费者C01–C12为两套命名空间，引用时分清来源 |
| 支持撤回、数据下限、恢复安全决定齐全 | 通过当前新项目范围 | 不撤回daemon/maintenance；B01/B02由用户明确当前基线起点关闭，B03由保留策略和12演练关闭；无历史二进制义务为N/A。未来schema或首次发布兼容承诺必须重新验收 |
| 可以启动M1 | 前置阶段门槛已满足 | 本轮只收口M0；五项M1仍需各自新增保护、产品修复与验收，不能从M0通过推断实现完成 |

## 11包状态与范围

| 包 | 证据交付状态 | 结论边界 |
|---|---|---|
| T1.1 | 完成 | 环境/配方固定，Docker不可用明确 |
| T1.2 | 完成 | 消费者/候选闭合，零删除 |
| T1.3 | 完成 | normal/all及Port矩阵，Linux编译未跑 |
| T1.4 | 完成 | 可复跑样本与测量缺口，未承诺收益 |
| T2.1 | 完成 | 基线失败逐项复现，未修复 |
| T2.2 | 完成 | 404函数/1926词法assert位置映射，42历史早退不计行为保护；C07 worker closure仍失败 |
| T2.3 | 完成 | 七场景有反例/反证/缺口；R02按所有消息角色收窄结论 |
| T3.1 | 完成 | 目标支持保留，默认修复已承诺接线 |
| T3.2 | 完成 | 当前commit新项目边界已确认；12完成对应新装/中断/恢复与保留新增写入演练，历史版本/二进制兼容N/A |
| T3.3 | 完成 | 新Rust13/Node10通过，最初错误feature编译失败保留；五栈平台矩阵仍有缺口 |
| T3.4 | 完成审查交付 | 本文及同步状态；M0基线出口通过，产品实现和发布仍未完成 |

## M1交接：共同前置为M0硬出口

| 任务 / 风险 | 消费者/契约与当前基线 | 配方/支持/迁移前置 | 必须新增的永久回归 |
|---|---|---|---|
| M1-T1 / R01信息丢失 | Frontier/session request、07实际default/bounded反例，legacy/shadow拒绝；T21 compression1失败；T23 frontier类通过只保子契约 | Windows默认app、6000受控预算对照默认预算；S10、D02/D04，真实模型配置后单列QA | 默认/阈值前后/Shadow/Planned/semantic关闭及失败/保护后缀/重开：真实请求早期约束与工具P314、问答、原历史与预算同时满足；不得用无界历史降级 |
| M1-T2 / R02授权正文 | 07 Tool引用无正文、第二System有正文；T21 memory_context44通过；semantic2 fixture失败仍在；Team隔离单测PASS | 可信actor/session，S10、D02/D03/D09、H01/H02；operator metadata-only保持 | 授权本轮未注入正文与引用；全角色检查；无session/异owner/workspace、撤权/删除拒绝；denied不吞没；Unicode总预算；semantic只重排/截断一次。先证实不可见真实场景，不能把当前反证改写为缺陷 |
| M1-T3 / R03分区/降级 | Team retrieval1通过为手工向量；operator inspect/rebuild/delete整链路未知 | S10、D04/D09；mock embedding与真实模型分离 | 同一for_owner partition贯穿构建、单scope预检、检索、运维/删除；identity/generation/隐私/预算不足词法降级，无全局USER泄漏 |
| M1-T4 / R04渠道空壳 | 消费者C10；07 daemon实际child反例、client源字符串1失败；email部分失败重送有子契约 | S03默认修复、H04/H05、D10；Windows本地协议→Linux真实Docker/Feishu独立验收 | 实进程启动→认证接收/投递持久化、header、mail poll、部分失败checkpoint/幂等、实际时间、断线重连/health/shutdown；旧命令配置保留 |
| M1-T5 / R05作业结果 | 消费者C11；07 malformed RUNNING重开不恢复，未知类型FAILED；app recovery6/runtime17、SQLite2通过 | S04/S05、D03/D05/D06/D07；未决旧RUNNING恢复协议先定 | 真启动注入maintenance、周期执行真实结果、进程中断/RUNNING恢复；rescore/summary等逐handler业务结果；EXECUTING未知效果拒绝重放；不丢旧队列 |

复跑命令从相应 `logs/t21-*.json`、`t23-*.json` 读取完整参数、target-dir及feature；Rust观察从 `probes/run-rust-observation.ps1` 加各源码，以新Id避免覆盖证据。T1.4性能命令同04，history须local-embeddings与独立输出变量。真实模型/现场环境没有当前凭据或授权时保留未验证，不自行接外部生产端点。

## M2/M3后续任务输入约束

下表只交接，不启动实现；还需各自原计划前置阶段出口。

| 任务 | 风险/消费者/可复跑基线 | 支持/迁移决策与新增保护 |
|---|---|---|
| M2-T1 | 06契约C01–C35、259测试导出候选；t22 app/adapters/CLI/TUI/service参数；52个T21/T22批次失败并不等于52个不同产品bug | S06–S09；固定数量/布局与行为/依赖/权限分别替代；先补新保护再迁旧断言，42早退不可借为绿覆盖 |
| M2-T2 | 03 Windows/Linux normal/all及adapters穿透；消费者C01–C06；t13最终图 | S01/S02、D07/D10；逐client/CLI/TUI/ACP默认及测试feature构建、Profile/secret/打包，保留依赖方向 |
| M2-T3 | 03真实session→runtime boundary→engine→scheduler调用链与Port矩阵 | D01/D05/D07；逐域授权/事务/回调/取消/shutdown等价，不从类型数量推收益 |
| M2-T4 | 03 Builder/Port与04查询；R03、S10 | D02/D03/D04、可替换语义store、原子性/替身注入；依赖组优化不隐式合库 |
| M2-T5 | R07、Wire9/semantic fault4、breakers子契约；t23 domain/app/adapters | S10、D04/D10；provider×model×workspace真实故障隔离、ID/脱敏/未知值/总预算/legacy reconciliation |
| M2-T6 | R06、05authority19/3及迁移3/3；t32当前恢复 | S06/S07、D01；可信完整绑定、TTL/revoke/CAS/rebind/intent/fencing/epoch、文档及审批重启，拒绝放宽authorizing主体 |
| M2-T7 | 消费者C01–C12、06契约C07 worker闭环FAIL；t22-closure-r01 | S06–S09、D01/D10、H05/H06；固定document worker进程入口需安全边界审查，不直接加allowlist；所有活职责迁消费者再局部删除 |
| M3-T1 | 04堆内存NOT_RUN，缓存读取时授权/TTL/提交可见性/Tracker | 原计划RD08；先建立真实capacity/并发/撤权/过期/大容量堆预算与反馈断言，再评估公共算法；不能承诺合状态 |
| M3-T2 | 04 1k/10k/100k SQLx N+1，ready_on全扫描；t14-memory-runtime最终绑定 | S04/S10、D02/D03/D04；SQL次数/延迟/召回质量与新写入/回填/回退共同验收，FTS旧读者未退出不删 |
| M3-T3 | R05、t23 recovery，t32现有中断 | S04/S05、D05–D07；lease/fencing/副作用未知、人工确认与停机恢复；新schema另建全阶段中断证据 |
| M3-T4 | Wire9及06 DTO/API映射契约 | D10；只处理纯复制，Option/未知枚举/投影/脱敏/大小与旧载荷不变 |
| M3-T5 | 10 H01–H07，t33-service/web/identity及t21 team_auth；mobile stop失败/Unix0发现 | S01–S03、D08–D10、B01–B03；router共享/合库/模式共存分别决策；旧客户端、拒绝、token撤销、浏览器行为及恢复 |
| M3-T6 | 10五处栈与04真实CLI105进程；Windows release/Linux NOT_RUN | S01/S02；五处逐个Windows/Linux×debug/release，help/长命令/补全/坏配置/serve shutdown/实际工具循环与默认栈A/B；失败保留16MiB |

## 范围、容量与估算

可确认的范围：M1有5项核心修复，M2有7项结构任务，M3有6项专项；已发现跨包测试fixture、安全closure及runtime health超时等需修复/归因，不能作为简单删代码容量估算。当前只有一台4核8线程Windows开发机；冷构建约19分钟、workspace检查约22分钟，feature组合会再编译。这些是机器开销样本，不是人员工期。

M1每项至少覆盖正常/拒绝/故障/重启，M1-T4还需真实渠道/部署；M2需404个源码函数门禁逐项承接及259个helper候选消费者审查，词法统计不是工作量单位；M3六项分别需要容量/数据/客户端/平台证据。Windows/Linux×debug/release栈矩阵为4个环境格×5处配置，不能由一格外推。

**日历与人日区间待估**：兼容边界现已缩至未发布当前基线，不再计历史版本/旧客户端迁移容量；仍未提供角色人数/可投入时间及Linux+Docker/模型可用性，给数值区间会虚构精度。按独立修复/回归/未来数据演进/运维容量重新估算，不沿用旧8–10周承诺。没有依据的百分比收益、删除量或最终包数均不写入验收。

## 审查与裁定

依据verification-before-completion及code-reviewer检查点，对全范围作作者自审；遵从用户“不用子代理”，**没有独立第二审查者**。检查输入类包括feature/条件编译/测试消费者、零发现与内部SKIP、所有模型消息角色、WAL一致性与旧授权、模式互斥/同URL身份、未知执行副作用与文档进程边界。审查不触发产品修复，发现的基线缺陷继续交所属任务。

已修正的证据问题：R02不能由Tool无正文推断最终模型请求无正文；源码快照设为Git -text保留SHA原始字节；symlink内部SKIP和Mobile Unix零发现单列；Feishu初次feature不足编译失败保留并用明确测试配方补验。结果审计不等于产品通过。原审查首次t34核对发现细分计划漏写当时的全版2/21，补齐后[r02](logs/t34-verification-r02.json)通过；失败记录保留。[原t34审计](logs/t34-results-audit.json)仅记录当时2/3阶段状态，不是本次最终出口结论。

当前范围决定和补充演练后的最终核对使用 `verify-exit.cjs --new-project`：18份文档、本地链接、命令日志、9份源码SHA、原批次计数、用户范围决定、导出SHA和恢复断言均检查，见[当前出口审计](logs/t34-new-project-results-audit.json)。原始命令记录以 `t34-new-project-verification-*` 保留；产品零修改、implementation_complete=false、release_ready=false单列验证。审查者仍为作者自身，无独立第二审查者。

执行裁定完整记录于[索引](../../2026-11-17-v0.24.0-execution-evidence.md)：当前master顺序执行不隔离/不委派；手工按包ID提brief；M0仅观察不制造文档RED/GREEN；性能history补必要feature/env；多target加no-fail-fast；R02收窄；未知支持下限/新写入丢弃不擅自决定。代价分别为缺独立审查、人工台账、保留产品红测、组合配方需精确重放、批次失败仍需逐项归因、需另建R02关键场景、M0硬出口保持阻塞。无以“Minor”为由省略的未报告文档问题。

B01/B02/B03已由用户明确答复并按12完成对应演练，重新审查M0-T3和硬出口通过。历史二进制/旧客户端兼容N/A有用户范围依据；不是用合成fixture冒充已发布版本兼容。最终复核另存 `logs/t34-new-project-results-audit.json`，原先未通过审查的t34记录保留为历史证据。本轮不实施M1产品改动、不删除任何原库/兼容保护；正式部署与未来迁移各自补验。
