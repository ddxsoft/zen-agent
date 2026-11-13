# v0.23.0 M2 实施证据

实际实施起点：`v0.23-m2`，`1cea2b21`（已审评的 M2 计划）；M1 离线收尾为 `c57c09b6`。当前主工作目录顺序执行，不使用子代理，不新建 worktree，不推送。Cargo 版本和 release_ready 保持原值。

T1 已提交：`c8cdacd1`（`feat: add owned workspace file versions and downloads`）。

## 任务进度

- [x] T1：私有文件版本、流式上传、CAS、软删除、认证下载、旧文件迁移和启动恢复/回收。
- [x] T2：固定输入、Session 容器与生命周期。
- [ ] T3（进行中）：统一容器工具路由，无宿主回退。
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
