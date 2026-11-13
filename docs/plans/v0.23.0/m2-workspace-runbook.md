# v0.23.0 M2 Workspace 运维记录

T1/T2/T3/T6 已完成，M2a 无 Git 闭环已验。可选 Git 和生产切换尚未完成，不能声明 M2 全部完成。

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

M2 过渡开发配置：`ZEN_AGENT_SESSION_CONTAINERS=1` 使用已有 sandbox.docker 的固定 CLI、本地 endpoint、镜像身份 manifest 和 profile_dir/sandbox-runtime 私有控制目录。固定 worker 为 `65532:65532`；Linux 控制面账户须能将副本组设为 GID 65532（同组或具备受控部署权限），不能改成 world-writable。缺配置、身份校验失败或 Docker 不可用时准备失败，不生成 Ready。该开关目前用于 M2 开发验收，生产切换由 T7 收尾。

所选输入冻结后，重复准备不再复制；副本保存在 M1 授权根的 workspace/files，输出目录为 workspace/outputs。空闲维护复用服务已有 tick；30 分钟无运行任务/待审批后停止。7 天后仅清理已准备且内容仍等于固定输入、没有未交付输出的副本；未知内容保留，标 needs_attention。固定输入、保留版本与上传预留同时计入私有额度。持久文件目录不随 Session 副本清理。

空闲容器停止/恢复已通过 T2/T3 live。T6 的无 Git 闭环已通过真实 HTTP 与 Linux Docker；可选 Git、Once 推送和生产切换尚未完成，以实施证据为准。

## T6 文件交付与客户端

## 文件与 Session

Linux 服务使用已校验的 Docker profile、固定 Session 镜像和 `ZEN_AGENT_SESSION_CONTAINERS=1`。镜像构建及内置扩展见 [Session image](../../../packaging/session/v0.23/README.md)。没有 Docker 或容器身份不符时拒绝执行，不切回宿主。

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

真实执行命令、镜像身份及通过/未验边界以 [实施证据](m2-implementation-evidence.md) 为准。可选 HTTPS Git 绑定、发布和旧链路退役将在 T4/T5/T7 完成后补入本记录。
