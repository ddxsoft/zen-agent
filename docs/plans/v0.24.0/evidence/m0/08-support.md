# M0-T3.1 已承诺能力的支持处置

依据源码 `a6b16608`（产品源码与执行起点一致）、[部署承诺](../../../../../packaging/team/README.md)、[设计范围](../../../../architecture/v0.24/v0.24.0/2026-11-17-zen-agent-v0.24.0-architecture-convergence-design.md)、[消费者](02-consumers.md)及 [R01–R07 实测](07-reproductions.md)。执行人 Codex；下表责任为维护角色，具体人员尚未指派。目标支持不代表当前已验收通过。

| 决策 ID / 能力 | 当前承诺与实际情况 | 目标支持、限制及修复/兼容路径 | 责任角色 / 最迟解锁 / 状态 |
|---|---|---|---|
| S01 个人本地服务 | 设计§范围包含个人模式；服务个人分支先显式准备本地 ownership，再 fenced connect；并非直接打开旧库 | 保留个人路径与既有 CLI/Mobile；本地 nil owner 仅供 local_dev，不迁为 Team 身份；数据/客户端最低版本另由09确认 | 运行时/存储；写数据前；保留路径，当前起点已确认、历史窗口N/A |
| S02 10–20人团队单机 | packaging/team v0.23.1 明确 Linux+Docker+SQLite WAL；team_auth 使用模拟Docker身份通过；当前环境无活 Docker/Linux证据 | 保留 RBAC、配额、审计、宿主保护；loopback+TLS反代，Host含端口与Feishu redirect精确一致；按 verify-live.sh 在试点节点验收，不以 Windows mock替代 | 部署/安全；M2-T7及发布前；承诺保留、live验收阻塞 |
| S03 channel daemon | 部署明确：可选IM卡片/事件需公网HTTPS `/webhook/feishu` 且同时运行channeld；只用 `/team/` 无需公网Webhook。实进程启用配置后没有listener/poll/bridge连接 | **默认修复 M1-T4**；保留 serve/check-config/health-snapshot 与配置字段；真实listener、认证桥接、轮询、重连、时间戳、停止必须接线。游标保留、部分失败重送以稳定provider ID幂等，不丢邮件；不可只删包或以配置状态冒充健康 | 渠道/部署；M1-T4开工前沿用本决策，退出需实链路；修复方向确定，尚未实现 |
| S04 maintenance / FTS | 设计明确已有排队数据与memory_fts.backfill；helper仅测例消费者。解析错误导致RUNNING，重开不恢复；未知类型正确FAILED | **默认修复 M1-T5**，保留队列及FTS读写兼容，启动注入+周期执行+可验证结果；RUNNING按类型/副作用确定恢复。未知类型明确失败/待处理，不伪报成功；旧RUNNING逐条可审计处置 | 后台/存储；M1-T5及M2-T4写索引前；修复方向确定，恢复协议待09/实现验证 |
| S05 background handlers | 设计指出部分handler只改状态；background runtime17/recovery6与SQLite2通过仅证明相应子契约 | 保留调度与现有排队数据；M1-T5逐handler列真实输入/业务输出/错误，不能仅写SUCCEEDED。CLAIMED过期可回收，EXECUTING结果未知进入恢复/人工核对，不盲重放 | 后台维护；M1-T5、M3-T3；支持保留，逐handler业务覆盖未验证 |
| S06 文档交付/broker | 文档执行器、bundle读取、路径/链接/权限与启动恢复有活消费者；Windows bundle/staging子契约通过，restart fixture失败，worker closure失败 | broker继续保留；typed backend不可用时拒绝。M2-T6/T7补PDF/产物重启、链接/权限/故障与真实Docker证据，再考虑局部结构清理；排队文档与审批保持可读可审计 | 文档/安全；M2-T6/T7；保留，完整能力未验收 |
| S07 审批迁移/fencing | 真实安装、隔离旧授权、authority epoch、恢复消费者；旧fixture直接迁移受Team ownership检查拒绝 | 不删除迁移模块；个人ownership准备和Team禁止自动归属分别保持。旧授权不得恢复为活授权；备份/回退/版本窗口见09 | 存储/安全；任何审批schema改动前；保留，当前格式恢复已验证、未来改动另验 |
| S08 本地 Skill/Plugin | 活注册返回sandbox.backend_unavailable，防止宿主回退 | 保持错误及注册契约；支持“后端不可用时明确拒绝”，不承诺直接宿主执行；新后端须typed证据与沙箱验证 | 工具/安全；M2-T7；保留fail-closed |
| S09 旧HTTP callback listener | http.rs监听helper无生产调用，但有feishu_callback_http_smoke测试消费者；Team/channeld入口关系必须单独核对 | 不把helper退役当删除生产HTTP；T3.3确认替代身份/响应/回归，M2-T7仅在等价保护与消费者迁移后局部退役 | HTTP/渠道；T3.3→M2-T7；候选，未批准删除 |
| S10 语义/记忆与Frontier | 设计保留授权检索及确定性后备；R01有约束丢失，R02 Tool缺正文但第二次System有正文 | M1-T1/T2/T3按真实请求保护正文/引用/身份/预算与分区；operator保持metadata-only，semantic条件不足降词法；不能通过移除保护或静默关闭承诺来清理 | 检索/运行时/安全；M1三任务；修复方向确定，完整覆盖未验证 |

## 兼容路径与未决范围

不撤回 daemon、maintenance、handler、文档或个人/Team能力。当前命令/配置保持，已有排队数据不丢弃；后续实现必须报告 configured/connecting/running/degraded/stopped 等真实能力状态及最后错误，checkpoint须在批次确认后推进。它们是后续验收要求，不是本次新增实现。若未来提出撤回或改入口，必须先提供旧客户端/排队数据处置、替代入口、可观测状态及范围变更，由产品/维护者明确决定；现无此批准。

Session Docker部署继续要求真实镜像hash、服务账号所有且限制写的 `<profile>/sandbox-runtime/session-image.json`、规范Docker endpoint及所有者；不能使用假hash或可写符号链接解除阻塞。本机未启动/安装环境来冒充部署验收。

用户后续明确未发布新项目、无历史兼容需求；数据/客户端以 `5c72a0ec` 当前开发基线起步，配套客户端同步构建，无历史版本窗口。恢复点之后写入默认保留，撤销状态不得回活，未知副作用保持阻塞；[09](09-migrations.md)与[12](12-new-project-recovery.md)已记录决定和对应演练，原版本/回退决策阻塞解除。本阶段决策人为用户、执行人为Codex；正式部署角色最迟在部署前指派，不虚构日期。S03/S04默认修复是执行既有设计，没有新增支持撤回；候选结构优化不改变上述支持义务。

验证为承诺与源码/实测交叉核对，没有产品变更；本包文档完成不消除live环境、版本或恢复阻塞。
