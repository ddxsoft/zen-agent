# Team 单机备份、升级与回退

适用于使用 Team systemd 单元、独立工作区卷、SQLite WAL 和可选 channeld 的节点。记录每次操作的时间、执行人、版本、数据库路径和恢复结果。队列、授权和仓库状态按现有治理流程核对。 [治理恢复流程](../../docs/plans/v0.23.0/m3-governance-runbook.md) · [当前数据格式演练](../../docs/plans/v0.24.0/evidence/m0/12-new-project-recovery.md)

## 管理员和设备恢复

停用账号的事务撤销其所有设备令牌，作废已确认但尚未领取令牌的设备登录。重新启用后从 Team 登录页发起新的飞书登录。停用成员保留历史数据归属，服务重启后仍按停用状态拒绝访问。最后一名启用管理员无法停用，HTTP 返回 `409 team.governance.last_enabled_admin`。

管理员设备丢失时，恢复飞书身份后重新登录。旧部署只有已停用的管理员时，主机运维人员可以在维护窗口用运行服务的账号列出用户，并启用已有的管理员。核对数据库 URL 取自生产 `service.json`。

```bash
DB_URL=sqlite:///var/lib/zen-agent/team/runtime-v0200.sqlite3
sudo -u zen-agent zen-agent-service team-admin --database-url "$DB_URL" list-users
sudo -u zen-agent zen-agent-service team-admin --database-url "$DB_URL" enable-user --user-id "$ADMIN_USER_ID"
```

管理员原飞书身份不可恢复时，用 `team-admin create-user --org-role admin` 建立已审查的新管理员，再用 `link-feishu-identity` 注册该飞书应用及租户中的新 `open_id`。验证新管理员登录和审计权限后停用应撤权的账号。

## 生成同一恢复点

1. 枚举运行库、独立访问库、profile 和 schema/epoch 文件、工作区卷、上传、产物、仓库暂存及启用的渠道检查点。记录固定 Release、Session 镜像摘要、服务 UID/GID、路径、TLS 配置和密钥引用。记录 keyring 等外部凭据恢复方式，并在受控密钥存储中备份密钥材料。
2. 让 Nginx 维护页停止接收新请求，停 channeld、Team 服务和独立写入进程。按部署标识核对并停止属于该节点的 Session 与仓库作业容器。等待全部写入停止。
3. 使用 SQLite backup API 逐库备份，包含最近提交的 WAL 写入，对每个副本执行 `PRAGMA integrity_check`。在同一停写窗口保存配置、fencing 元数据、已列出的工作区和产物以及渠道 checkpoint。保留权限、所有权和文件相对路径。SQLite 与文件副本来自同一停写窗口，可用清单核对文件大小、SHA-256 和数据库引用。 [SQLite 副本命令](../../docs/plans/v0.23.0/m3-governance-runbook.md#独立副本备份与恢复操作待真实演练禁止在生产库执行隔离-sql)
4. 把备份保存到有独立容量的受限目录或存储，校验清单。记录可恢复时间点后按正常顺序恢复宿主服务、渠道与入口。

## 升级、恢复与切换

- 升级前在全新的隔离目录恢复上述备份。为带绝对授权路径的 Session 使用独立节点或挂载命名空间，将恢复副本挂到它们预期的路径。隔离生产入口、生产 daemon、真实渠道回调和 Provider/Git 写入。核对恢复进程只访问副本。
- 给恢复副本运行候选版本，执行部署预检和 `check-team-open-gate`，检查 schema/epoch、拥有者、项目成员与停用状态，逐样核对上传和产物的摘要及跨用户拒绝。用同一副本验证首次启动、停止和重启。升级生产前再做一份最新一致备份，保留旧二进制、配置和镜像摘要。
- 回退前停写并保全最新一致数据、授权撤销和投递记录。将兼容的备份恢复到新位置，核对恢复点之后的写入。经过逐域验证的纯数据可以显式导入，无法确认兼容性的写入留在独立保全副本，记录待处理负责人和范围。
- 恢复副本开入口前，按治理手册的恢复隔离事务撤销旧设备令牌与可消费审批，核对恢复点之后的成员停用和权限收回。用户重新登录，旧设备令牌与旧 grant 保持失效。未知效果的任务、仓库发布和渠道投递保留原 ID 和待核对状态，逐项查证外部效果。只有明确确认状态后才允许新的独立执行。
- 留存完整性检查、权限与产物抽查、未知效果清单、启动与关闭日志，以及入口切换结果。恢复副本通过后再切换数据挂载和反代入口。保留原始数据根、最新保全副本和回退前备份。
