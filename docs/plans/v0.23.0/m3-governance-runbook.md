# v0.23 M3 治理运行说明（随实现补充）

当前记录 T1.1 配置、T1.2 Session 授权、T2.1 维护者审批及 T2.2 卡片的使用边界，M3 尚未验收；此文不授权部署、重启或开放试点。

## 团队风险策略安装

首次部署时，将仓库 `packaging/policies/team-risk-policy.toml` 复制为服务当前 profile 目录下的 `risk-policy.toml`。使用现有服务配置实际解析出的 `profile_dir`，不要复制到工作区或 Session 容器中。已有策略先保留并核对，不直接以模板覆盖。

文件由管理员维护，服务账户只需可读。缺失、未知键/风险、重复表项、未知工具覆盖及风险降级均会使团队启动失败；不得通过切换单用户模式绕过错误。

默认 R0/R1 为 Allow，R2 要求限定配置的 Session 审批，R3 为 Once，R4 为目标项目维护者审批。R4 路由已实现并通过后端核心验证；模板中的 R4 覆盖示例保持注释，本次未自动启用或部署。

若明确要求 `workspace.publish_document` 由维护者批准，可在部署审查及真实运行验收后启用模板中的对应覆盖。其他覆盖只允许 `decision = "deny"`，或将已注册 R3 升级为 R4；不支持通配符或降低固定审批要求。R4 当前仅接受能从服务端密封输入确定目标项目的文档/仓库发布；其他目标继续拒绝，不回退本人审批。

策略只在启动加载，revision 为原文件字节的 `sha256:` 摘要。修改后需要在正常发布窗口重启服务才生效；即使只改注释，摘要也会变化。旧 revision 未消费的审批不能继续批准/消费，应取消并重新发起请求，不回填或复活旧授权；已消费调用不重放。

## R4 维护者决定

审批者必须是目标项目当前启用的 Maintainer 且不是发起人；Admin 只有同时满足这两个条件才可批准。目标取自密封的发布目标，即使原 Task/Session 没有项目也不会改用其归属。发起人可拒绝自己的待批请求，不能自批。

T2.2 补充维护者卡片投递；没有精确收件身份或投递失败时，已取得 request ID 的合格维护者仍可使用现有团队登录身份，通过以下命令读取单条脱敏摘要，再作决定：

```text
zen ops approval inspect <request_id>
zen ops approval approve <request_id> --scope once
zen ops approval deny <request_id>
```

摘要包含请求状态、路由、目标项目、固定发布摘要和版本/到期时间；不提供 owner 的 Task、Session、事件或私人文件。公共客户端也提供 `get_approval_decision_summary`，TUI/ACP 复用同一 RPC 与 `RespondApproval` 决定入口。维护者的决定返回仅含审批状态，不返回 owner 的执行结果；续跑仍使用原 owner，消费前重新核对 owner 与批准者当前资格。撤销维护者角色或停用后，旧批准不能继续消费。R4 始终为 Once。

## 飞书审批卡片

复用服务现有 `feishu` profile 的精确 app_id/tenant_key 和 app secret、Verification Token、Encrypt Key 引用；密钥仍由原解析器从环境提供，不写入卡片、日志或审批参数。启用加密后，Webhook 必须保留 `x-lark-request-timestamp`、`x-lark-request-nonce`、`x-lark-signature` 三个头和原始请求体。channeld→service 仍需独立 bridge credential，不能用用户 bearer 或卡片 nonce 替代。

在飞书后台的回调配置订阅 `card.action.trigger`，复用消息事件的同一 Webhook 地址。卡片和回调均为 2.0，回调 `header.create_time` 使用微秒、`header.token` 必须匹配。点击者只取验签后的 operator.open_id，并与当前应用/租户组成精确身份注册关系；旧裸 open_id、其他应用/租户关联或 OAuth 登录状态均不能替代这份关系。发送与更新权限按官方 [卡片交互](https://open.feishu.cn/document/feishu-cards/configuring-card-interactions) 和消息 API 合同配置；本次未更改真实后台权限或发送真实消息。

部署并启用上述 profile 后，现有审批维护循环按小批量投递待批请求：R2/R3 私聊发起人，R4 私聊目标项目当前其他 enabled Maintainer，不向群广播。R2 卡片分别提供 Once 和当前 Session 固定配置批准，R3/R4 只提供 Once；卡片展示服务端固定摘要及到期时间。动作不能替换执行参数，转发卡片不赋予接收人审批权。

有效点击及时返回 HTTP 200/toast，决定和续跑在后台使用原审批入口；CLI 与卡片只共享一份原子决定/消费账本。重复或已消费请求返回已处理，不重进模型回合。续跑仍作为原 owner，R4 点击者不获得 owner Task/Session、文件或执行结果的访问权。卡片 nonce、原始请求版本和落库消息 ID 必须同时一致；兼容根级及 event 内的 context，两处同时存在时须一致。

`team_approval_cards` 仅保存投递关联，不是授权表：

| 状态/错误 | 含义与处理 |
| :--- | :--- |
| SENT | 已知消息 ID；请求有决定后维护循环补更新为无按钮终态，CLI 决定也适用 |
| FAILED / identity_missing、identity_ambiguous | 缺少当前 app/tenant 唯一身份；不扩大路由、不取消请求，使用合法 CLI 决策。修正身份不会盲目重发已有记录 |
| FAILED / send_failed | 发卡前明确失败；原请求和 CLI 保留，不自动重发 |
| NEEDS_REVIEW / send_uncertain | 已提交但响应不确定，或重启发现 PENDING 且无消息 ID 的遗留预留；先核对 provider 状态，禁止删除记录后重试发卡 |
| FAILED / update_failed | 已知消息更新失败；已落库决定不撤销，后续循环只补 PATCH，不重做执行 |

回调先落原子决定，再标记回执；中断后的重投通过请求现态收敛，不能把“已见 event_id”当成执行 claim。完整恢复与撤权验收仍在 T4.1/T4.2，不能据本单元推定 M3 整体验收完成。

## 当前验证限制

R2 的审批范围为 Once 或 Session，服务端默认 Session、最长 8 小时，并限制为同一 owner/Workspace/Session/工具族及固定执行配置。CLI 保留既有的显式 Once 默认行为，需要复用时使用 `--scope session`；ACP 仅对服务端确认的 R2 请求展示 Session 选项；TUI 采用服务端默认范围。选择 Once 不产生可复用 grant。R3/R4 不接受 Session，团队不支持 ExactRule。Shell Once 在 TUI 中仍须具备可审阅命令。

配置或策略 revision 变化时重新申请批准；策略即使只改注释，重启后也使旧 grant 失效。重启可以复用仍有效的持久 grant，但已消费调用不能再次执行。Session 授权不会开放网络、凭据或额外挂载。真实 Docker/飞书仍待独立运行验收。

2026-11-14 用户重新授权编译和测试，恢复 M3 定向核心验证，使用单 Cargo、`-j1`、`--test-threads=1`，不以重负载复现关机。历史两次断电及磁盘问题的根因仍未确认；发生资源异常时停止命令并保留日志，不自动重试。M2 后置项继续留在原清单，Docker/live 验收不自动启动。实际结果见 [M3 实施证据](m3-implementation-evidence.md)。

本轮策略测试 2/2 通过后，曾因 E 盘余量约 342MiB 停止应用层构建。随后用户授权清理缓存，已仅清理旧 `.dsh-target/debug`，实际释放约 16.9GiB，清理后可用约 17.2GiB；当前 `target/debug` 保留，源码与文档一致性核对通过。用户再次要求“继续”，现恢复剩余定向验证，不重复已通过且未受修改影响的策略用例，不修改全局 Cargo 配置。

T1.2 客户端测试曾因无关的 local-embeddings 开发依赖使余量再次降至约 1.6GiB，已主动停止并保留日志。确认无编译进程后，仅清理 `target/debug/incremental`，释放约 9.1GiB；ACP/TUI 的服务开发依赖改为不启用默认 features，本轮 Cargo 进程临时设置 `CARGO_INCREMENTAL=0`。保留依赖产物与业务数据，不自动重跑受资源异常影响的同一配置。

T2.2 离线核心验证去重 5 个用例通过，服务相关编译由定向 HTTP 测试覆盖。实际 HTTP 只走本地 channeld router 与原 bridge 函数；provider 为脚本响应，未做真实飞书、gRPC socket 或 Docker/live 验收。重启/强杀恢复的完整验证留在 T4.2。


## 团队审计与导出（T3.1）

T3.2 正在实施：每日 Token 账本及团队模型发送门禁已接入；Session 目录计量和配额管理 API/CLI 尚未完成。不能把这一进展视为全面生效的团队资源限制；边界及待验项见 [盘点清单](m3-model-call-inventory.md)。

复用当前团队登录，成员查询/导出自己的操作及代表自己执行的事件；组织 Admin 可查询脱敏组织审计。每页都从 SQLite 重查当前 enabled/org_role，不接受 actor_scope。项目 Maintainer 只能看到自己的决定事件，不能因此读取 owner 的 Task、Session 或私人内容日志。决定事件只含请求/目标项目/工具/决定等安全元数据；原 owner 的完整关联留在其本人和组织 Admin 可见的账本投影。

```text
GET /api/v1/team/audit?limit=100
GET /api/v1/team/audit/export?format=csv
GET /api/v1/team/audit/export?format=jsonl
zen team audit export --format csv --output team-audit.csv
zen team audit export --format jsonl --output team-audit.jsonl --from 2026-11-13T00:00:00Z --to 2026-11-14T00:00:00Z
```

可选筛选为 from/to、project_id、session_id；HTTP 查询另有 cursor/limit。默认最近 7 天、最长 31 天、每页最多 500 条。分页按不可变追加序列及首次 high-water mark，导出固定时间边界并分批读取。CSV 全字段引号转义并中和公式前缀；JSONL 每行一个事件。已存在输出文件不会覆盖；沿用下载 100MiB、120 秒界限，失败留下新建的不完整文件供手动处置，不能把它当成成功导出。团队命令下 --output 是导出文件；CLI 渲染格式可放根命令 --output json 或使用团队范围 --output-mode json。

账本只追加，同库状态由白名单字段触发器与原变更共同提交/回滚；新增治理事务可使用 append_team_audit_in_tx，在已有连接上追加。审批原安全账本继续保留，通过 approval_request_id、固定调用摘要关联。决策/消费拒绝在事务结束后独立记录并按稳定键去重；文件读取及容器/远端操作记录 intent 与实际 outcome。无用户上下文的维护/host-only 操作显式 system，受影响 owner 只放 on_behalf_of。

审计不包含输入 JSON、prompt、文件内容、路径、远端 URL、凭据引用或 token。只有注册目录的工具名可进入工具审计，未知名称记 unregistered；错误只记录固定原因代码。导出也记录 intent 与 stream_prepared/stream_failed：前者只表示数据已放入有界流，不证明客户端已落盘。进程强杀或取消可留下未配对 intent，不能据此推断外部动作成功；fenced 控制面启动时按原操作 ID 追加 needs_review / team.audit.outcome_unknown，不重放外部操作。T3.2/T4 后续增加的配额及撤权变更继续使用同一账本。


## 团队模型 Token 门禁（T3.2，存储与管理仍待实施）

- 团队默认每次输出上限 4096；RuntimeBuilder 可设置专用上限。服务使用已存在的 ZEN_AGENT_MODEL_SINGLE_REQUEST_MAX_OUTPUT_TOKENS 值（若设置），该开关原有的单请求启动检查保持生效。团队门禁自身不要求设置这个开关，正常外层重试/回退各走新 attempt 和新额度预留。
- 使用生产配置构建的 Taiyi 或已有 OpenAI/Anthropic 适配器。任意 from_driver、自定义未知模型或自定义团队 semantic renderer 不能证明单次发送/计量时会拒绝，不能降级为无预算发送。
- NEEDS_REVIEW 包含发送边界未能证明的中断请求，不代表已确认免费或已确认成功。缺少 usage、未知最终尾块和不确定网络错误均保留预留；禁止人工简单清零或重放模型来补账。合法证据可按原 attempt 幂等结算；启动在 Task 恢复前对账，既有维护循环继续每批最多 100 条并按上次尝试时间推进。已知 usage 尚未结算的 owner 禁止新增模型准入；未知证据继续保留预留。
- 用户 embedding 也受日账限制，无计量实现会拒绝推理并沿既有召回降级路径返回。ONNX 计量已编码，真实模型及默认 local-embeddings 编译验收继续后置。当前目录实际字节与配额管理入口还未完成，本节不能作为磁盘硬限额或 M3 整体验收证明。


## 存储与并发槽位准入（T3.2，目录计量和管理入口待接入）

- 用户已有 `max_storage_bytes` 现在约束文件预留、Session 输入准备、clone 和候选；每次新准入都读取 SQLite 当前配置，与平台容量限制取较小者。同用户跨 Workspace/Session 共用额度。容器槽位按当前 `max_concurrent_sessions` 裁决，默认 2、全局最多 10。
- 项目新增 `max_storage_bytes`，已有数据库启动时补列，默认 20GiB；项目文档发布遵循当前项目配置与平台容量上限。后续 Admin API/CLI 负责合法额度设置与变更审计，目前管理入口尚未交付，不提供直接改库作为管理流程。
- 缩额只阻止新增占用，不删除文件/文档、强制回收已占槽位或取消已准入的等额预留；授权读取、停止和清理继续可用。清理只有在实际回收已经证明后才释放对应计数。
- 当前仍沿用 M2 保留副本/预留计数，Session 内程序新写文件尚待目录 worker 计量及执行边界接线。bind mount 不具备每用户磁盘硬限额，不能用本次准入核心验证代替目录实际用量验收或宿主磁盘保护。


## 目录计量和配额管理（2026-11-15 更新）

本节替代上文“待接入”的当前状态：目录实际计量、配额 API/CLI 及 Token 原 attempt 恢复对账已接通。部署仍须 Linux；Docker/真实停止与目录计量运行证据未完成。

- 固定 worker 计量逻辑文件长度，限 100000 项、64 层、每次 2 秒检查；读取失败/变化/特殊文件/超出遍历限制均记未知。未知保留上次字节，不能通过提高配额绕过，需解决目录或容器身份问题后重新计量。保留内容和受保护引用，不用清空业务目录修复。
- worker 在运行容器中计量；停止后由 Linux 控制面使用同一 no-follow 实现计量。程序和 stdio 调用前后、停止及维护更新；超额停止后续程序。单个运行中进程可能先写超额，逻辑字节也不等于磁盘分配块；这不是文件系统硬配额，仍需运维保留宿主可用空间并沿用 M2 的输出/任务上限。
- 查询本人：`zen team quota show user <user-id>`；查询当前项目：`zen team quota show project <project-id>`。返回配置额度、有效存储上限及当前计数，用户还含 UTC 日 Token 结算/预留、槽位与存储待核对状态。
- 当前 Admin 设置：`zen team quota set user <user-id> --daily-token-quota 500000 --max-concurrent-sessions 2 --max-storage-bytes 10737418240`；项目：`zen team quota set project <project-id> --max-storage-bytes 21474836480`。只传要改的字段，允许 0，拒绝负数、溢出和未知字段。HTTP 对应 `/api/v1/team/users/:user_id/quotas` 与 `/api/v1/team/projects/:project_id/quotas` GET/PATCH。角色每次从当前团队表读取，改动与审计原子提交。
- 缩额不删除已有数据、强制回收已占槽位或取消已准入的等额预留；读取/停止/有证明的清理继续可用。持久文件版本、Artifact、目录、候选和真实暂存分别计费，目录替换同 Session 副本计数。计量不变不重复写空审计事件。
- 开发机仅跑库内必要核心测试；完整服务 PDB 链接失败不能记为通过。后续继续单 Cargo、`-j1`、测试单线程，不重复 Token/模型等未受影响用例，不自动启动 Docker 或默认 local-embeddings。

### 撤权管理及待停止（2026-11-15，编码及定向核心验证完成，真实停止待验）

受认证管理命令使用当前 Admin，复用现有登录凭据：

```text
zen team user disable <user_id>
zen team user enable <user_id>
zen team project member set <project_id> <user_id> maintainer
zen team project member set <project_id> <user_id> developer
zen team project member remove <project_id> <user_id>
```

HTTP 对应 `PATCH /api/v1/team/users/:user_id`（仅 `{ "enabled": false|true }`），`PUT /api/v1/team/projects/:project_id/members/:user_id`（仅 `{ "role": "maintainer"|"developer" }`）与该成员路径的 DELETE。返回 202 表示权威变更已经提交；`stops_pending=true` 表示仍有停止记录待处理，不能把它视作 Docker 已停止证明。审计写入失败则整个权威变更回滚。

停用/移除后先拒绝新执行及旧授权消费，再尽力停止精确运行对象。Docker 不可达时保留待停止标记、槽位、未知字节和 needs_attention，维护循环重试；不要手动清除标记或删工作区来腾额度。重新启用用户/加入项目不会恢复旧批准、grant 或候选，也不会跳过待停止确认。停止曾失败的旧 Session 仍保留内容保护；需要重新准入时可新建 Session，旧文件按原受控保存/核对流程处理。

停用账号在同一事务中撤销该用户所有设备 token，并作废已确认但未兑换的设备登录。重新启用须重新登录。治理事务拒绝停用最后一名启用的管理员，HTTP 返回 `409 team.governance.last_enabled_admin`。主机账号恢复和整机操作见 [Team 维护手册](../../../packaging/team/maintenance.md)。

单设备注销仅撤销该设备 token；已打开下载/事件流在下批发送前复核，同用户另一有效设备仍可访问。已经交付的字节和已发生的远端写入不能收回。真实容器停止、仓库只读对账与恢复验收仍单独记录，M2 验证继续后置。

启动只对账持久记录：先隔离旧权威及补记未知审计，再结算原 attempt 已有证据，随后执行现有任务/容器恢复。仓库准备、候选恢复/过期和容器维护使用固定 100 条稳定 ID 分页；跳过保护记录仍推进当前扫描，不会反复读同一页。仓库单条元数据/审计失败保留原状态并继续后续记录，最后返回固定 `repository.prepare_recovery_pending` / `repository.recovery_pending` / `repository.expiry_pending`；不要通过清空账本或重复 push 消除该状态。卡片继续按原请求/消息记录维护，消费后不确定工具仅收敛为失败或待核对，不自动重放。

### 独立副本备份与恢复操作（待真实演练，禁止在生产库执行隔离 SQL）

1. 在部署节点关闭反向代理/HTTP/gRPC/飞书回调等对外入口，停服务、scheduler/channeld 和该服务已核对身份的 Session/Git 作业容器。逐项确认停止；不能用 `docker stop $(docker ps -q)` 或批量删卷替代。停止未证明时先排查，不制作“可直接恢复”的备份结论。
2. 明确三个互不重叠的绝对目录：生产数据根、独立受保护备份根、全新恢复演练根。备份目录不可在生产数据根内部；恢复根不能指向生产目录。记录当前版本、profile/config 的非秘密配置、服务身份及策略 revision、文件/版本/blob/引用清单与散列。明文 token、环境文件、Secret 内容不复制到普通备份目录；受保护凭据由原 Secret 后端另行受控备份。
3. 服务和容器停止后，对每个业务 SQLite 用 SQLite backup API 生成一致副本，而不是只复制活动 `.db`。核心权威数据库为配置目录中的 `runtime-v0200.sqlite3`；同时列出实际部署使用的其他业务 SQLite，不能遗漏 provider/mobile-access 等独立数据库。Python 标准库示例（`SOURCE_DB` / `BACKUP_DB` 必须先由操作者替换为已核对的绝对路径，目标必须是新文件）：

```python
from pathlib import Path
import sqlite3
source = Path(SOURCE_DB).resolve(strict=True)
backup = Path(BACKUP_DB).resolve(strict=False)
assert source != backup and not backup.exists()
with sqlite3.connect(source.as_uri() + '?mode=ro', uri=True) as src:
    with sqlite3.connect(str(backup)) as dst:
        src.backup(dst)
        assert dst.execute('PRAGMA integrity_check').fetchone()[0] == 'ok'
```

4. 在同一次停写窗口复制 Workspace 持久文件、blob/版本、Session 私有目录、仓库固定候选及引用到独立备份根，并核对清单/大小/散列和数据库引用。SQLite backup 会读取已提交 WAL；不要随后用不一致的裸 `.db` 覆盖它。完成复制和清单核对后，原生产节点可按正常启动顺序恢复入口；备份完成不等于恢复验证通过。
5. 从备份生成全新演练副本，保持入口、自动调度及外部 Provider/Git 写出关闭。检查数据库完整性及当前版本 fencing/schema；先只读核对 owner/Workspace/项目成员、文件版本/散列/引用、审批/Token attempt/候选状态。确认恢复进程的数据根、blob 根和候选暂存根均指向演练副本。持久 Session 绝对路径如果仍指向生产根，保持其隔离，逐项核对新根下副本；不得通过全库文本替换或清除标记来绕过路径检查。
6. **只对已经确认的恢复副本**，在一个事务中撤销旧登录入口及可消费授权、隔离待执行工作，并写恢复审计。下列 SQL 要求副本已升级到当前 M3 schema，入口/调度仍关闭；失败时整个事务回滚，不能跳过审计单独提交。保留已完成/失败/消费/发布等历史终态，不调用 Provider、worker 或 push：

```sql
BEGIN IMMEDIATE;
UPDATE team_api_tokens SET revoked_at=COALESCE(revoked_at,unixepoch());
UPDATE team_login_requests SET expires_at=0;
INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at)
SELECT lower(hex(randomblob(16))),r.request_id,
 COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),
 'GRANT_REVOKED','{}',strftime('%Y-%m-%dT%H:%M:%fZ','now')
FROM scoped_approval_requests_v1 r JOIN approval_grants_v1 g ON g.source_request_id=r.request_id WHERE g.grant_state='ACTIVE';
UPDATE approval_grants_v1 SET grant_state='REVOKED',revoked_at=strftime('%Y-%m-%dT%H:%M:%fZ','now'),
 revocation_actor='team.restore',revocation_note='restore_quarantine',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE grant_state='ACTIVE';
INSERT INTO approval_audit_events_v1(audit_event_id,request_id,sequence_no,event_kind,redacted_payload_json,recorded_at)
SELECT lower(hex(randomblob(16))),r.request_id,
 COALESCE((SELECT MAX(a.sequence_no)+1 FROM approval_audit_events_v1 a WHERE a.request_id=r.request_id),0),
 'STALE','{}',strftime('%Y-%m-%dT%H:%M:%fZ','now') FROM scoped_approval_requests_v1 r WHERE r.lifecycle_state IN ('PENDING','APPROVED');
UPDATE scoped_approval_requests_v1 SET lifecycle_state='STALE',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now') WHERE lifecycle_state IN ('PENDING','APPROVED');
UPDATE sessions SET governance_stop_required=1,governance_stop_attempted_at=0
 WHERE owner_id!='00000000-0000-0000-0000-000000000000';
UPDATE background_jobs SET execution_state='RECOVERY_REQUIRED',next_attempt_at=NULL,
  claimed_by=NULL,lease_expires_at=NULL,last_heartbeat_at=NULL,execution_timeout_at=NULL,
  last_error_code='scheduler.execution.outcome_unknown', failure_class='OUTCOME_UNKNOWN',
  recovery_note=COALESCE(recovery_note,'scheduler.recovery.non_idempotent_outcome_unknown'),
  updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE execution_state IN ('EXECUTING','RECOVERY_REQUIRED')
    OR (lifecycle_state='RUNNING' AND execution_state NOT IN ('SUCCEEDED','DEAD_LETTERED','CANCELED'));
UPDATE background_jobs SET lifecycle_state='CANCELED',execution_state='CANCELED',next_attempt_at=NULL,
  claimed_by=NULL,lease_expires_at=NULL,last_heartbeat_at=NULL,execution_timeout_at=NULL,
  updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE lifecycle_state NOT IN ('SUCCEEDED','COMPLETED','FAILED','CANCELED')
   AND execution_state NOT IN ('RECOVERY_REQUIRED','SUCCEEDED','DEAD_LETTERED','CANCELED');
UPDATE tasks SET lifecycle_state='CANCELED',updated_at=strftime('%Y-%m-%dT%H:%M:%fZ','now')
 WHERE lifecycle_state NOT IN ('SUCCEEDED','COMPLETED','FAILED','CANCELED')
   AND NOT EXISTS(SELECT 1 FROM background_jobs j WHERE j.task_id=tasks.task_id AND j.execution_state='RECOVERY_REQUIRED');
UPDATE repository_publish_candidates SET state=CASE WHEN state='Ready' THEN 'NeedsAttention' ELSE 'Uncertain' END WHERE state IN ('Ready','Preparing','Publishing','InFlight');
UPDATE session_repository_preparations SET state='Uncertain' WHERE state='Fetching';
INSERT INTO team_audit_events(event_id,occurred_at,origin,reason_code,execution_status)
VALUES(lower(hex(randomblob(16))),strftime('%Y-%m-%dT%H:%M:%fZ','now'),'system','team.restore.quarantined','quarantined');
COMMIT;
```

7. 先在隔离副本收敛原记录：真实 usage 只按原 attempt/原 UTC 日结算，无证据保留预留；旧候选停止精确 job 后仅探测固定远端 ref，只有已等于固定 SHA 才补记 Published，其他结果 NeedsAttention，绝不再 push。未知 Docker 对象不接管，不对生产 daemon 试停旧标签对象。恢复的旧 token/批准/grant 必须保持失效，重新登录和新 Session 重新准入；保留未保存/未跟踪/未推送/未知数据。完成副本散列与引用核对、停止及只读对账证据后，另行审批切换入口，不覆盖生产根或把演练副本直接当作已通过发布。

本节目前只提供可检查的流程和 SQL，尚未执行真实备份/恢复演练；M1/M2 出口与 M3 运行验收未齐前，不开放 3–5 人试点。
