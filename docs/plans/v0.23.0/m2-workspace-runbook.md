# v0.23.0 M2 Workspace 运维记录

本记录随实施补全。当前仅记录 T1 文件接口；Session 容器、工具交付、客户端命令和 Git 发布未完成，不能用于声明 M2 出口已通过。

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

T2 过渡开发配置：`ZEN_AGENT_SESSION_CONTAINERS=1` 使用已有 sandbox.docker 的固定 CLI、本地 endpoint、镜像身份 manifest 和 profile_dir/sandbox-runtime 私有控制目录。固定 worker 为 `65532:65532`；Linux 控制面账户须能将副本组设为 GID 65532（同组或具备受控部署权限），不能改成 world-writable。缺配置、身份校验失败或 Docker 不可用时准备失败，不生成 Ready。该开关目前只用于 T2/T3 开发验收，全部工具接线与 M2a 出口完成前不作为生产切换。

所选输入冻结后，重复准备不再复制；副本保存在 M1 授权根的 workspace/files，输出目录为 workspace/outputs。空闲维护复用服务已有 tick；30 分钟无运行任务/待审批后停止。7 天后仅清理已准备且内容仍等于固定输入、没有未交付输出的副本；未知内容保留，标 needs_attention。固定输入、保留版本与上传预留同时计入私有额度。持久文件目录不随 Session 副本清理。

T2/T3/T6 的无 Git 上传→容器处理→交付→显式保存→新 Session 复用出口尚未验收。可选 Git 绑定/Once 发布、空闲容器恢复和生产切换也未完成；按实施证据逐项更新，不把文件 API 通过等同于 M2 完成。
