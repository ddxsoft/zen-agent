# zen-agent v0.24 Linux 小团队部署评审

评审基线为 `b53868a8`。目标场景为 10–20 人团队在内网 Linux 单机自托管，使用 TLS 反代、SQLite WAL 和 Docker Session 执行容器。试点先验证团队 Web 的主要工作流，以及故障发生后管理员能否恢复服务。 [项目定位](../../README.md) · [Team 部署指南](../../packaging/team/README.md)

## 结论

继续完善现有 Docker 执行后端。优先解决可重复部署、实际工作区执行、磁盘隔离、故障恢复和账号撤权。Linux CI、Release 镜像构建配方和 Team 部署预检已经入库。Linux 补验通过了真实 `channeld` 进程、持久化入口和受限镜像启动。完整 Team 实机工作区和目标团队容量仍待验收。 [CI 门禁](../operations/ci-gates.md) · [Linux 补验记录](../plans/v0.24.0/evidence/2026-11-22-linux-follow-up.md)

本轮按源码和既有证据审查，Team Web 的 10 项本地行为回归通过。Ubuntu WSL 启动超时，本轮未重新执行 Linux 实机验收。以下建议和验收条件为试点推进依据，发布状态以 v0.24 台账为准。 [v0.24 开发台账](../plans/v0.24.0/README.md)

## P0 · 试点前

### 1. 修复镜像构建输入，提供可重复安装

**已确认缺陷。** `.dockerignore` 排除了 `examples/`，生产编译却通过 `include_str!` 嵌入 `examples/document-delivery/report.schema.json`。镜像的构建阶段从这一受限上下文复制源码。当前 CI 在完整检出目录中编译，缺少从实际 Docker 上下文构建和启动的检查。 [构建上下文](../../.dockerignore#L2) · [schema 引用](../../crates/zen-agent-app/src/document_delivery/projection.rs#L8) · [镜像配方](../../packaging/service/Dockerfile#L8) · [CI 工作流](../../.github/workflows/ci.yml#L83)

最小修复是将报告 schema 纳入 Docker 构建上下文。PR 只跑轻量的上下文完整性检查，验证生产编译中可静态解析的 `include_str!` 输入确实进入上下文。完整 Service 镜像的 Release 构建和启动检查安排在发布标签，仅作为该镜像的发布门禁。

Team 首发以宿主机 Release 二进制、systemd 和 Docker 执行容器作为标准部署路径。试点门禁覆盖固定服务账号、工作组 GID `65532`、持久目录、服务启动与停止，以及可选 `channeld` 的安装步骤。验收时从干净节点部署，再重启节点验证服务恢复。 [Team 初始化脚本](../../packaging/team/init-team-node.sh#L81) · [部署预检](../../packaging/team/README.md#L43)

### 2. 完成真实 Team 工作区和权限验收

**现场验收缺口。** 已有真实 Docker 中受限镜像启动证据。完整 Workspace 请求曾在启动 Docker CLI 前因服务账号无法设置目录 GID `65532` 返回 `503`。预检已经能检查实际账号、工作目录和镜像。目标节点仍需运行 Docker 验收，并单独签收 Nginx、浏览器、飞书登录和撤权。 [Linux 补验记录](../plans/v0.24.0/evidence/2026-11-22-linux-follow-up.md#L20) · [实机验收脚本](../../packaging/team/verify-live.sh#L36)

现有记录明确标注缺少可用试点。首要外部依赖是落实一台目标 Linux 节点，并让实际服务账号通过 GID `65532` 工作区写入预检。节点就绪后，以两名成员和一名审批人为最小验收组，跑通真实登录、上传文件、发起任务、审批、执行和下载产物。另一个成员尝试访问同一私有工作区或产物时应被拒绝。使用固定镜像摘要和实际反向代理完成测试。 [试点阻塞记录](../plans/v0.24.0/evidence/2026-11-22-linux-follow-up.md#L24)

### 3. 限制命令运行期间的工作区写入

**已确认隔离缺口。** Session 容器有限制 CPU、内存和进程数，`/workspace` 仍是宿主机可写挂载。应用在执行前后计量，单条命令运行期间可先耗尽宿主磁盘。若工作区与 SQLite 共盘，影响可能扩散到其他用户和服务写入。 [容器配置](../../crates/zen-agent-adapters/src/sandbox/session_container.rs#L251) · [执行边界](../../crates/zen-agent-app/src/workspace/command.rs#L144) · [存储计量](../../crates/zen-agent-app/src/workspace/storage.rs#L68)

在目标部署中执行工作区写入硬限制，并给数据库保留独立容量。验收时让受控任务达到工作区上限，确认限制即时生效、失败原因可识别，其他用户仍能登录、读取和审批。

### 4. 让运行状态可判断，限制恢复失败的影响

**已确认缺陷。** Team 的 `/health/ready` 即使 `data_ready=false` 也返回 HTTP 200 和 `ready:true`。启动恢复已分页处理持久化 Session，但部分单会话路径或容器停止错误会向上传播，可中止服务启动。 [就绪探针](../../bins/zen-agent-service/src/team_auth.rs#L558) · [启动恢复入口](../../bins/zen-agent-service/src/approval_expiry.rs#L25) · [Session 对账](../../crates/zen-agent-app/src/workspace/session.rs#L595)

分别报告进程存活、数据就绪和执行可用性。单会话对账失败时阻止该会话继续执行，并保留失败原因；健康会话继续提供服务。验收覆盖启动时存在异常 Session、运行时 Docker 暂时不可用、服务重启和后续对账恢复。

### 5. 完善设备撤销、管理员恢复和整机备份

**治理契约变更。** 禁用期间成员无法使用令牌。重新启用后，未撤销且未到期的旧设备令牌会重新有效，现有测试明确覆盖这一行为。拟采用的新契约是禁用时撤销设备令牌，重新启用后须重新登录。先更新验收契约和测试预期，再修改实现。另需在治理事务中防止停用最后一名启用的管理员，并为主机运维人员提供明确的账号恢复路径。 [成员状态事务](../../crates/zen-agent-adapters/src/sqlite/team_governance.rs#L128) · [令牌校验](../../crates/zen-agent-adapters/src/sqlite/team_login_store.rs#L113) · [现行行为测试](../../bins/zen-agent-service/tests/team_auth.rs#L911) · [主机管理员命令](../../bins/zen-agent-service/src/team_admin.rs#L15)

**运维交付缺口。** 已有当前数据格式的恢复演练。Team 节点还需要统一的备份、升级和回退手册，协调保存访问库、运行库、工作区、产物及启用的渠道检查点。恢复到独立目录后，核对授权和撤销状态、产物所有权、恢复点后的写入处置，以及效果未知的任务仍处于待核对状态。 [恢复演练](../plans/v0.24.0/evidence/m0/12-new-project-recovery.md) · [SQLite 备份文档](https://www.sqlite.org/backup.html)

## P1 · 试点中

### 6. 让容量拒绝可安全重试

**已确认缺陷。** 已有全局 10 个容器槽和个人配额。Team HTTP 先创建会话、冻结输入，再检查容量。满载时请求可能留下已持久化的准备记录，调用方只收到通用 `503`。补齐可重试错误、幂等重试和失败状态收敛。验收时填满槽位并重试，核对不会重复创建会话或积累无主准备记录。 [HTTP 会话创建](../../bins/zen-agent-service/src/workspace_files.rs#L120) · [输入冻结与准入](../../crates/zen-agent-app/src/workspace/session.rs#L262) · [槽位配额](../../crates/zen-agent-adapters/src/sqlite/session_workspace.rs#L131)

容量验收先做一次代表性混合负载测试，记录活跃容器数、失败原因和磁盘占用，并观察其他成员登录和审批能否继续。用结果调整当前全局 10 槽和每用户的 `max_concurrent_sessions`。满载时立即返回明确可重试的容量错误。只有试点持续出现可归因且影响日常使用的容量问题，才评估分阶段延迟埋点或排队机制。

### 7. 补齐 Team Web 的日常操作

**已确认功能缺口。** Team Web 缺直接取消入口。待审批列表最多返回 50 条且无分页，会话详情只读最近 200 条对话事件和 50 项任务。优先补任务取消、待办和历史分页，以及执行结果未知时的待核对状态。验收覆盖长会话历史、跨页审批、取消后资源回收和待核对状态提示。 [会话路由](../../bins/zen-agent-service/src/team_sessions.rs#L27) · [会话详情](../../bins/zen-agent-service/src/team_sessions.rs#L414) · [待审批接口](../../bins/zen-agent-service/src/team_sessions.rs#L472)

## 下一阶段验收

在同一台目标 Linux 节点记录提交、Release 产物、镜像摘要、账号与反代配置，并保存以下结果。

- 安装完成后可用实际服务账号通过预检，服务能启动、优雅停止并在节点重启后恢复。
- 真实成员完成登录、上传、审批、执行与交付；跨用户访问被拒绝；撤权和重新登录按明确契约生效。
- 磁盘达到限额、执行后端不可用、单会话恢复失败时，故障范围与状态可观察。恢复后未知效果不重放。
- 从备份在独立目录恢复服务，核对数据、产物和访问权限；用代表性混合负载记录并发上限。

## 原生后端立项条件

暂缓 `LinuxNative`。当目标环境禁止容器且无法提供独立执行节点，或试点实测显示容器开销是主要瓶颈且现有优化仍达不到目标，再立项验证。首版限定为一种受控的一次性任务，沿用审批、工作区隔离、资源限制、取消回收、产物交付和故障恢复契约。
