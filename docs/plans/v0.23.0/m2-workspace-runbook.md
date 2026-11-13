# v0.23.0 M2 Workspace 运维记录

**当前开发模式（2026-11-14）：本机资源受限，先完成 T5/T7 最小编码，所有编译、测试、镜像构建和 Docker 验收统一后置。下文命令仅为操作说明，不在当前阶段执行；恢复验证时只补缺项，不重复已有有效结果。代码完成不等于 M2 验收完成。**

T1/T2/T3/T6/T4 已完成，M2a 无 Git 闭环和可选 HTTPS 独立 clone 已验。T5/T7 编码已收口；固定 SHA 推送及 T7 最终装配仍待验，不启动真实生产切换，不能声明 M2 全部完成。

本机开发采用低资源顺序执行：Windows/WSL 编译、镜像构建、Docker live 验收同一时间只运行一项，Cargo 使用 `-j1`。已有二进制和镜像优先复用；中断后只补缺失结果，不重复未受影响的通过项，不自动停止其他项目容器。

T4 开发验收支持 `ZEN_AGENT_REPOSITORY_LIVE_SCOPE=failures`，只补获取失败保输入、解绑和精确清理；默认 `all` 包含双 clone 与私有提交隔离。本轮默认范围已产生 clone/隔离/Git 查询成功的分项证据，但系统重启导致最终结果缺失。恢复数据与控制配置采用 Linux 用户私有持久目录；`ZEN_AGENT_REPOSITORY_LIVE_CA` 仅供测试指定 fixture CA。若 WSL 连 `/bin/true` 都返回 `HCS_E_CONNECTION_TIMEOUT`，应先恢复 WSL 连接，不能把未启动的 Cargo 当作编译失败，也不以全量重跑替代恢复。

## T1 文件入口

沿用 `team_enforced`、M1 开放门及 HTTPS/Zen bearer token，不启用旧 OIDC。`ZEN_AGENT_WORKSPACE_ROOT` 为平台持有的可信存储根；`file-bytes` 保存按服务端 UUID 定位的不可变字节，不接受客户端宿主路径。

可选额度环境变量（单位 byte）：

| 变量 | 默认 |
| --- | ---: |
| `ZEN_AGENT_WORKSPACE_FILE_BYTES` | 104857600（100MiB，上限） |
| `ZEN_AGENT_WORKSPACE_PRIVATE_BYTES` | 10737418240（10GiB） |
| `ZEN_AGENT_WORKSPACE_PROJECT_BYTES` | 21474836480（20GiB，项目文档在 T6 接入） |

单文件限额必须大于 0，用户/项目额度不能小于单文件限额。历史版本、软删保留版本、私有产物及上传预留均计入私有额度；Session/仓库暂存计费随对应阶段接入。

服务启动在接收请求前恢复文件存储：清除中断上传的预留和无可见记录的 UUID 暂存；超过 30 天且无固定引用的软删文件才可回收。有引用的文件保留其版本。不要在服务运行中手工调用启动恢复，也不要按文件名删除持久目录。

HTTP 接口使用当前用户自己的 Workspace ID，每次请求均提供 `Authorization: Bearer <Zen token>`：

- `POST /api/v1/workspaces/:id/files?logical_path=reports/input.bin`：原始字节 body，提供 Content-Length；创建路径不带 expected_version。
- 更新同一路径时在 query 增加 `expected_version=1`。冲突返回 409，须让用户选择固定版本后重试，不自动取最新版本覆盖。
- `GET /api/v1/workspaces/:id/files`：当前未删除文件列表。
- `GET /api/v1/workspaces/:id/files/:file_id`：当前元数据；不返回 blob 位置。
- `GET /api/v1/workspaces/:id/files/:file_id/versions/:version/content`：认证下载固定版本，不在链接中放 token。
- `DELETE /api/v1/workspaces/:id/files/:file_id`：软删除，固定版本引用保留。

无 token 返回 401，跨 owner（包括 Admin 读取他人私有数据）返回 404；非法逻辑路径/长度返回 400，文件或额度超限返回 413。物理路径、数据库错误和凭据不放进 HTTP 错误正文。

## 旧文件迁移

保留原 access.sqlite3。仅由已有 Session.owner_id 证明的 UserId 回填归属，不按 OwnerKey hash 猜身份。`artifacts`/`outputs` 的非文件结构化结果保留在原元数据表；实际 PDF/PNG 字节迁移到 runtime 的私有 Artifact 记录和新不可变字节目录。

每个旧库保存稳定的 migration source ID，以旧库 ID、export_id、kind、page 为唯一映射键。每项先复核旧 manifest/散列，安装字节后事务发布映射；重复运行复核已迁移项。中途失败可重启继续，不能重复计费或猜测成功。

旧 `/api/v1/team/document_exports/:id/pdf` 和 pages 下载 ID 保留，配置新文件服务后转读新存储。未知归属继续不可见，留待 M4 按可信证据认领；本阶段不删除旧库或自行认领历史数据。

## 待补全与未验

团队模式强制使用 Session 容器：配置已有 sandbox.enabled=true、sandbox.docker.enabled=true、固定 CLI、本地 endpoint、镜像身份 manifest 和 profile_dir/sandbox-runtime 私有控制目录。`ZEN_AGENT_SESSION_CONTAINERS` 过渡开关已移除，设为 0 不会退回旧执行链。固定 worker 为 `65532:65532`；Linux 控制面账户须能将副本组设为 GID 65532（同组或具备受控部署权限），不能改成 world-writable。缺配置、身份校验失败或 Docker 不可用时准备失败，不生成 Ready。缺 Docker 配置时团队启动返回 session.container_not_configured；执行时 Docker 不可用返回容器错误，保留输入和未保存内容。无 Git 任务不需要仓库白名单、绑定或 token。

所选输入冻结后，重复准备不再复制；副本保存在 M1 授权根的 workspace/files，输出目录为 workspace/outputs。空闲维护复用服务已有 tick；30 分钟无运行任务/待审批后停止。7 天后仅清理已准备且内容仍等于固定输入、没有未交付输出的副本；未知内容保留，标 needs_attention。固定输入、保留版本与上传预留同时计入私有额度。持久文件目录不随 Session 副本清理。

空闲容器停止/恢复已通过 T2/T3 live。T6 无 Git 闭环及 T4 独立 clone 已验；Once 推送和最终生产装配仍待补缺失结果，以实施证据为准。

## T6 文件交付与客户端

## 文件与 Session

Linux 团队服务使用已校验的 Docker profile 和固定 Session 镜像，无须设置容器启用开关。镜像构建及内置扩展见 [Session image](../../../packaging/session/v0.23/README.md)。没有 Docker 或容器身份不符时拒绝执行，不切回宿主。

升级配置时移除旧 `sandbox.readonly_git` 字段；专用 bundle/worker 摘要不再装配，保留该字段会被封闭配置校验拒绝。旧 `brokered.output.apply` 批准不能续跑回写；需要写入时通过新的显式保存或发布流程创建 Once，不改库重放旧请求。

先通过现有 `zen --endpoint <服务地址> auth login` 登录。同一服务地址的 CLI/TUI/ACP 共用受保护 Zen token；HTTP 下载链接也必须携带该 token。链接不包含 token，也不赋予读取权限。

```text
zen --endpoint <服务地址> session files <workspace-id> upload ./report.txt --logical-path reports/report.txt
zen --endpoint <服务地址> session files <workspace-id> list
zen --endpoint <服务地址> session create-with-inputs <workspace-id> --input '{"kind":"workspace_file","file_id":"<file-id>","version":1,"target_path":"report.txt"}'
zen --endpoint <服务地址> session files <workspace-id> download <file-id> 1 ./download.txt
zen --endpoint <服务地址> session files <workspace-id> download-artifact <artifact-id> ./result.pdf
```

下载目标必须不存在；下载中断时可能保留新建的部分文件，由用户处理后重试，客户端不按路径自动删除可能被其他程序替换的本地文件。上传更新携带 `--expected-version <当前版本>`；省略版本仅可创建新路径。输入必须显式选择固定版本；还支持 `artifact`（artifact_id）和 `project_document`（project_id/document_id/version），均需 target_path。服务端解析散列，调用方不提供物理路径。准备失败的 Session 不执行工具；恢复同一个 Session 不重新复制输入。

## 交付、保存与项目文档

Agent 的文件、命令、文档 worker、内置 Skill/Plugin 和 stdio MCP 在同一 Session 容器内工作。文档引擎的 Session 调用见镜像说明。

```json
{"tool":"workspace.deliver_artifact","arguments":{"path":"report/report.pdf"}}
{"tool":"workspace.save_artifact","arguments":{"source_path":"/workspace/files/report.txt","logical_path":"reports/report.txt"}}
{"tool":"workspace.save_artifact","arguments":{"artifact_id":"<artifact-id>","logical_path":"reports/result.pdf"}}
{"tool":"workspace.publish_document","arguments":{"artifact_id":"<artifact-id>","project_id":"<project-id>","document_path":"reports/result.pdf"}}
```

deliver 的路径相对 `/workspace/outputs`，只接受单个普通文件。链接、硬链接、特殊文件、越界路径、超过配置大小或读取期间被替换的文件拒绝导出。产物复制为不可变字节后返回 artifact_id、sha256、size 和认证下载路径；修改 Session 输出不改变已经交付的产物。

save 的 artifact_id/source_path 恰选一个。保存和项目发布使用现有 Once 审批；审批前冻结产物及目标版本，批准后重查身份/当前项目成员资格及 CAS。更新输入来源可沿用该 Session 选定的 source_version，其他更新须明确 expected_version。冲突返回 `workspace.version_conflict` 和保留产物的下载路径，原文件不覆盖。

项目文档下载使用 `/api/v1/projects/<project-id>/documents/<document-id>/versions/<version>/content`，每次校验当前项目成员资格；私有产物链接仍只属于 owner。撤权后不能继续读取项目文档或消费旧发布审批。

默认单文件 100MiB、私有保留字节 10GiB、项目文档版本 20GiB，可通过 `ZEN_AGENT_WORKSPACE_FILE_BYTES`、`ZEN_AGENT_WORKSPACE_PRIVATE_BYTES`、`ZEN_AGENT_WORKSPACE_PROJECT_BYTES` 调低/配置（单文件不得超过 100MiB）。失败释放预留。软删文件不再列出，已引用固定版本继续保留。

## 恢复与验收状态

空闲 30 分钟停止容器，恢复继续使用原副本。7 天清理仅针对可证明没有任务/审批/改动/待保存内容的临时目录；无法证明时保留并标记 needs_attention。持久文件、产物和项目文档不随 Session 停止删除。

真实执行命令、镜像身份及通过/未验边界以 [实施证据](m2-implementation-evidence.md) 为准。可选 HTTPS Git 绑定和发布操作见下文；旧链路源码退役清单见 [T7 调用盘点](m2-retirement-inventory.md)。源码修改不代表真实部署已经切换。

## T4 可选 HTTPS 仓库

仅控制面主机操作员登记凭据。先用已有 team-admin 建立并启用 owner；项目范围凭据还要求 owner 当前属于该项目。`put` 从标准输入读取 token，命令参数只包含 ID，不把 token 放到 shell 历史、URL 或环境变量。命令格式：

```text
zen-agent-service repository-credential --database-url <团队数据库> put --owner-id <user-id> --credential-id <credential-id> [--project-id <project-id>]
zen-agent-service repository-credential --database-url <团队数据库> revoke --credential-id <credential-id>
```

秘密复用系统受保护后端，使用 `zen-agent.repository.v1:` 独立账户命名空间；普通 SQLite 仅存归属、版本和 secret_ref。轮换使用新 secret_ref，原版本仍保留；事务冲突则删除未引用的新秘密。撤销和轮换递增 credential_version，使旧获取/发布授权失效；不自动认领用户或凭据 ID。

操作员通过 `ZEN_AGENT_REPOSITORY_ORIGINS` 配置精确 HTTPS origin 白名单，例如 `[{"origin":"https://git.example.com","allow_private":false}]`。非默认端口须完整列入 origin；实际 DNS 解析地址必须全部符合地址策略，作业固定其中一个地址，不随 worker 重解析。内网/loopback 仅允许该 origin 明确设置 `allow_private=true`。企业 CA 可用 `ZEN_AGENT_REPOSITORY_CA_FILE` 指定受信任 PEM；不关闭 TLS 校验，不跟随重定向。留空白名单时无仓库文件流程照常使用。

```text
zen --endpoint <服务地址> session repository <workspace-id> get
zen --endpoint <服务地址> session repository <workspace-id> bind https://git.example.com/org/repo.git --credential-id <credential-id> --default-ref refs/heads/main [--publish-enabled] [--expected-version <当前版本>]
zen --endpoint <服务地址> session repository <workspace-id> unbind --expected-version <当前版本>
```

对应认证 API 是 `PUT/GET/DELETE /api/v1/workspaces/:id/repository`。绑定只接收 credential_id，修改/解绑使用 binding_version CAS；解绑也递增版本，重新绑定须使用解绑后的版本。绑定后只影响尚未准备的新 Session；已 Ready 的 Session 不自动 clone、刷新基线或覆盖改动。

首次准备以受控 worker 完整 clone，再将无凭据的独立仓库安装到 `/workspace/repo`。分支固定为 `zen/<user-id>/<session-id>`，原子登记实际 base_sha 和绑定版本；普通 Session 更新不能改这些快照。Session 本地 Git 仍 network=none。首版每次获取上限 100MiB、worker 最长 50 秒，全局同时最多两个传输；不建设种子缓存或队列。获取失败保留已复制输入，解绑后可新建无仓库 Session。

获取前预留私有额度，成功按保留字节结算；暂存、未知作业和已安装 repo 计入额度。服务启动只对账已登记的作业，确认 worker 停止并清理后才释放作业槽位；已安装但未完成快照的 clone 保留并标 needs_attention，不自动接管或覆盖。首版所有有仓库的 Session 均保守保留，包含脏文件、未跟踪文件、未推送提交；30 分钟空闲仍停容器，7 天自动清理不删除 repo。需要人工处理的记录不得直接改为成功或清空额度。

本节记录 T4 接口与实现限制，实际通过状态见实施证据。

## T5 固定提交与 Once 发布

先在 Session 容器内显式提交需要发布的内容；平台不自动 add/commit。绑定必须设置 publish_enabled，凭据必须具有远端对应分支的写入权限。

```json
{"tool":"repository.prepare_publish","arguments":{"commit_sha":"<完整提交 SHA>"}}
{"tool":"repository.publish_branch","arguments":{"candidate_id":"<prepare 返回的 ID>"}}
```

prepare 将指定提交及完整历史冻结成 bundle（首版最大 16MiB），在全新受控裸仓库内验证散列、对象和 base_sha→head_sha 的祖先关系，再保存到平台私有目录。它不修改 Session HEAD 或分支；准备后继续编辑、切换 HEAD 不改变候选。只发布服务端固定的 `refs/heads/zen/<user-id>/<session-id>`；Agent 不能提供 URL、目标 ref、脚本或删除操作。

publish 强制走现有 CLI/TUI Once。审批摘要显示去敏远端、完整分支、base/head SHA、变更摘要及是否新分支，执行绑定同时密封 binding_version、credential_version、bundle_hash、expected_remote_sha 和到期时间。消费时在 M0 原有事务中重新校验当前 owner/项目权限与版本并写入唯一发布意图；并发调用只能取得一次执行权。批准后修改绑定、轮换/撤销凭据、撤权或候选到期，均不能继续原授权。

受控 worker 从平台 bundle 重新验证完整内容、快进关系及远端租约，使用显式 expected_remote_sha 防止检查和写入之间被其他写入者覆盖。远端变化返回 `repository.remote_conflict`，须重新 prepare 并新建 Once；原批准不重试写入。返回 remote_url、branch、head_sha、publish_status；`NeedsAttention` 表示结果仍待核对，不能当作发布成功。

候选默认 30 分钟到期。Ready 阶段保留 116MiB 私有额度（bundle 与有界 worker 暂存），传输作业与 clone 共用全局两个槽位；已停止并清理 worker 后按实际保留 bundle 结算。到期且无在途发布时回收字节及额度。未知 worker 状态保留预留和槽位，不按失败猜测释放。

重启先停止已登记的确切作业，再只读查询远端固定 ref：与批准 SHA 一致补记 Published，否则 NeedsAttention。启动对账不调用 push；再次写入必须创建新候选和新 Once。已证明停止的作业在候选到期后可回收 bundle；NeedsAttention 元数据继续保留，字节回收不代表发布成功。操作员应查看远端目标和候选元数据；不要通过直接改库为 Ready/Publishing 来重放旧批准。真实验收状态与镜像身份见实施证据。
