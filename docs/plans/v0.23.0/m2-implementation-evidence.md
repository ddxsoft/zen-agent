# v0.23.0 M2 实施证据

实际实施起点：`v0.23-m2`，`1cea2b21`（已审评的 M2 计划）；M1 离线收尾为 `c57c09b6`。当前主工作目录顺序执行，不使用子代理，不新建 worktree，不推送。Cargo 版本和 release_ready 保持原值。

T1 已提交：`c8cdacd1`（`feat: add owned workspace file versions and downloads`）。
T2 已提交：`603fc08d`（`feat: prepare isolated session inputs and containers`）。

## 任务进度

- [x] T1：私有文件版本、流式上传、CAS、软删除、认证下载、旧文件迁移和启动恢复/回收。
- [x] T2：固定输入、Session 容器与生命周期。
- [x] T3：统一容器工具路由，无宿主回退。
- [ ] T6：交付、显式保存、项目 Once 发布及客户端。
- [ ] T4：可选绑定、凭据与独立 clone。
- [ ] T5：固定候选与 Once 推送。
- [ ] T7：新链路切换、旧调用盘点/退役及出口证据。

## T1 定向验证

2026-11-13：先后确认缺少 upload/list/read、delete_file、upload_file_stream 和 TeamIngress.with_workspace_files 导致集中用例失败。初版上传版本、owner 隔离及重开库读取用例曾通过 1 个；增加流式长度、软删除及 HTTP 后须以最终输出为准，不能将初版结果作为 T1 完成。

流式/软删扩展后的 app 用例曾通过 1 个（0.46s）；初版 HTTP 认证用例曾通过 1 个（1.47s）。曾因异步状态内的栈上 64KiB 缓冲在 Windows 栈溢出，改为固定大小堆缓冲后同一用例通过。新增迁移/恢复/额度用例随后确认缺失接口导致失败。

最终组合验证 exit 0：app 3 passed（0.97s），service 1 passed（0.33s）。覆盖 owner 隔离、并发 CAS、固定旧版本、流式长度、保留字节额度、失败释放、引用保护、启动孤儿清理，以及旧 ID 转读新存储；迁移 fixture 覆盖未知归属拒绝、迁移中断后重入和旧源字节删除后仍可读取。受影响的既有 retained HTTP 身份入口定向复验 1 passed、4 filtered（0.75s）。现有 unused/deprecated 编译警告仍存在；`git -c core.safecrlf=false diff --check` 通过。

实施收敛：`workspace_artifacts` 随 T1 的真实旧文件迁移交付；`project_documents/project_document_versions` 随 T6 的首次项目文档发布落库，避免 T1 预建未使用的项目接口/表。任务顺序和验收条件保持不变。

命令使用现有 `.dsh-target`，`CARGO_PROFILE_DEV_DEBUG=0`、`CARGO_PROFILE_TEST_DEBUG=0`、`CARGO_INCREMENTAL=0`，TEMP/TMP 为仓库 `.dsh-tmp`；`--offline --locked -j1`。不运行全量测试。临时日志不提交。

```text
cargo test -p zen-agent-app -p zen-agent-service --no-default-features --test team_workspace_files --test workspace_files -q -j1 --offline --locked
cargo test -p zen-agent-service --no-default-features --test team_auth retained_http_requires_team_identity_even_for_valid_legacy_oidc -q -j1 --offline --locked
```

## 真实边界

已完成下述 T2 Session 容器 live；全部工具路由/导出 live、真实 HTTPS Git 推送、飞书登录和生产部署仍未验，不能据此声明 M2a 或 M2 出口全部通过。

## T2 定向验证

先运行扩展的 `team_workspace_files`，确认缺少 SessionInput/SessionContainerPort 等接口而失败。随后增加固定输入快照、按 Session 串行且可重入的准备、创建前原子槽位预留，以及 Preparing/Ready/Failed 状态。所选 Workspace 固定版本和私有 Artifact 可复制；项目文档读与发布随 T6 一起接入，在此之前明确拒绝该来源。

服务 gRPC start_session 和机器人创建会话共用 prepare_session；过渡配置 `ZEN_AGENT_SESSION_CONTAINERS=1` 才启用新准备模式。T3 尚未完成全部本地工具路由，不能将当前配置作为 M2a 生产切换证据。容量失败不会创建第三个容器；未知身份或无法证明停止的对象保留槽位。维护接入现有审批 expiry tick，无新调度服务。

当前组合命令 exit 0：app 5 passed（3.60s）、service 2 passed（1.40s），包含真实 tonic gRPC start_session 失败/重试。最初生命周期 fixture 使用未启用 M0 的旧库，缺 scoped_approval_requests_v1；改为真实 fenced 初始化后通过。固定输入副本重开服务后不覆盖修改；8 天未保存内容保留并标 needs_attention，无修改副本清理。

Linux Docker live 已通过（1 passed，119.61s，exit 0）。环境：WSL Ubuntu，rustc 1.97.1，Docker client/daemon 28.0.4，固定镜像 `sha256:66527c51ff2416d88ce5f71d57c97e63a99800197b2fb7e5293d0c122fb5ce31`。实际 inspect 复核固定 UID/GID 65532、network=none、只读 root、仅私有 /workspace bind、/tmp 512MiB、2 CPU/4GiB/pids256/cap-drop/NNP；容器写入 input 后停止/恢复保字节，缺 Docker 程序拒绝，创建同名但未知标签 fixture 后不接管/删除它。fixture 最后清理自己的容器。

Linux 离线缓存缺锁定 Git checkout 和 sparse index 项，已从本机 Windows 缓存复用相同 Cargo.lock 版本，不修改依赖版本、不联网升级。live profile 初始误填了旧 one-shot 不支持的 100MiB 输入/输出，且 /var/run 是指向 /run 的链接；修正 fixture 为既有 1MiB/16MiB 控制上限、规范 socket `unix:///run/docker.sock` 后通过，生产校验未放宽。

Linux 先以普通用户和现有缓存编译，再附加 GID 65532 执行同一个测试二进制，避免 Cargo 以不同身份读取依赖缓存：

```text
CARGO_TARGET_DIR=/home/ddxso/cargo-targets/zen-agent CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0 cargo test -p zen-agent-app --no-default-features --test session_container_live -q -j1 --offline --locked --no-run
setpriv --reuid=1000 --regid=1000 --groups=1000,1001,65532 env ZEN_AGENT_SESSION_DOCKER_PROFILE=/tmp/zen-agent-v023-m2-control/profile.json /home/ddxso/cargo-targets/zen-agent/debug/deps/session_container_live-fa06e3f9903ed1eb --ignored --nocapture
```

T2 最后一项执行门复验已通过。真实 prompt→native.fs.read 用例先观察到任务 Completed，证明只接 gRPC 准备仍存在工具旁路；在共用 authorize_execution_context 加入准备门后，容器不可用直接拒绝，未读取宿主哨兵文件。RuntimeBuilder、机器人与工具共用同一个 WorkspaceService，保留相同存储、根目录及配额配置。

最终组合命令 exit 0：app 6 passed（7.05s）、service 2 passed（2.05s）。T2 交付容器和输入基础；成功准备后的具体工具程序路由由 T3 完成，项目文档输入由 T6 与发布一起接入，不能提前勾选 M2a。

## T3 定向验证

真实 prompt→native.fs.read 最初返回 `fs.io_error`（1 failed，49.81s），确认旧执行器仍读取宿主根；改为固定镜像内 Session worker 后，同一 live 目标曾通过 1 个（149.64s）。随后扩展同一目标验证实际 Once 续跑、Shell、Skill、Plugin、文档 worker 和 stdio MCP，不以早期结果代替 T3 完整出口。

扩展用例已逐步通过 native 文件读写、未绑定 Git 返回 `repository.not_bound` 且不建仓库、Shell、Skill、Plugin 及 Session 内 PDF 渲染。第一次扩展运行遇到测试从宿主读取容器私有文件的权限错误，断言已改为容器内读取；第二次运行到 stdio 连接时被旧只读 dispatcher 的 backend 检查拒绝（1 failed，343.16s），完整目标仍未通过。修复限定为已登记、可用且只读的 Session stdio 工具，HTTP dispatcher 的传输限制保持原合同，正在重验。

上述工具运行使用 Linux Docker 固定镜像 `sha256:2775f94b960265f2b1006c872b529572b69641f21df28558cb97d7964131fed4`，扩展及 MCP 小程序随镜像内置，不挂载宿主代码。文件工具复用既有文件合同，Skill/Plugin 保留 `local_executable_tool_output`；进程输入/输出有界，Session 取消或限额失败必须确认容器已停止。

随后连接 Once 与同一 stdio 进程连续调用（count 1→2）均通过；运行在取消断言处失败（1 failed，509.00s），原因是用例误用了不支持 Executing 状态的 task 管理取消 API。已改用原有 `session.cancel_turn`，要求最终任务收敛为 Canceled，并继续断言容器停止、无延迟子进程写入。为避免反复渲染已通过的文档，唯一 live 目标支持 `ZEN_AGENT_SESSION_LIVE_SCOPE=stdio` 定向复验 stdio、取消、Docker 故障与原生命周期；默认 `all` 仍执行全部程序断言。当前完整 T3 仍未勾选。

本轮 Windows 集中复验 exit 0：app `team_workspace_files` 6 passed（7.38s），service `workspace_files` 2 passed（3.00s）。不运行全工作区测试。此结果不包含尚未完成的 stdio live、T6 文件交付或可选 Git 验收。

最终 stdio 定向复验 exit 0：1 passed（252.44s），使用同一固定镜像和 `ZEN_AGENT_SESSION_LIVE_SCOPE=stdio`。连接 Once、连续调用复用同一进程、turn 取消后任务 Canceled、容器已停止、无延迟子进程写入均通过；随后停止/恢复保留内容、Docker 缺失时实际工具调用不创建宿主哨兵、未知同名容器不接管也通过。其余本地程序及 PDF 在此前完整运行中已通过，未重复执行这些不受取消 API 修正影响的阶段。最新 Linux 测试目标重新编译 exit 0，包含旧 scoped continuation、brokered output 和旧文档入口在 Session 模式下拒绝的检查，防止互斥配置旁路。T3 已完成；T6/M2a 尚未完成。
