# v0.23.0 M2 实施证据

实际实施起点：`v0.23-m2`，`1cea2b21`（已审评的 M2 计划）；M1 离线收尾为 `c57c09b6`。当前主工作目录顺序执行，不使用子代理，不新建 worktree，不推送。Cargo 版本和 release_ready 保持原值。

**当前执行模式（2026-11-14 用户调整）：先完成 T5/T7 最小编码，编译和测试统一后置。当前不再启动 Cargo build/check/test（含 --no-run）、镜像构建、Docker live 或其他运行验收。保留已有代码、测试源码和有效历史结果，只进行源码修改、调用盘点和主代理静态收口。代码完成与验收完成分别登记；待用户恢复验证后才补必要缺项。下文测试命令和串行记录均为历史证据，不是当前执行指令。**

本次调整时检查此前 T5 live 的确切进程身份，结果为 `T5_LIVE_ALREADY_EXITED`，未重启测试，也未启动新的构建或 Docker 验收。最近一次续接没有可用的最终通过结果，固定 SHA 推送、远端冲突、中断对账及原 Once 定向回归继续列为待验；不延长旧候选或旧授权来凑验收结果。

T1 已提交：`c8cdacd1`（`feat: add owned workspace file versions and downloads`）。
T2 已提交：`603fc08d`（`feat: prepare isolated session inputs and containers`）。
T3 已提交：`1117eea3`（`feat: route agent programs through session containers`）。
T6 已提交：`f2677303`（`feat: deliver and explicitly save workspace artifacts`）。
T4 已提交：`f8da8439`（`feat: add optional repository bindings and private session clones`）。
T5 编码已提交：`5503fe54`（`feat: publish fixed repository candidates with once approval`）；提交明确验证后置，不代表 T5 验收通过。

本机异常关机后按用户要求恢复为严格串行：Windows Cargo、WSL Cargo、镜像构建和 Docker live 同时只运行一项，Cargo `-j1`；不使用子代理，不停止其他项目容器，不重复无后续影响的已通过验证。

T4 离线 `team_repository` 已通过 1 个集中用例（1.96s），覆盖跨 owner 凭据拒绝、URL/白名单、轮换与撤销、项目当前成员、仓库快照一次冻结、普通更新不可变、全局两个传输槽位和失败保留字节。Linux Session worker、扩展 live 目标均已编译；此前服务目标编译及 HTTPS live 被异常关机打断，没有最终通过结果。此次复用既有镜像 `sha256:a7534e5eb137e3c3c75694c56c30c225844c21d7c1867a6edec030ef64d6c0fd` 和已编译二进制，仅补 HTTPS live，结果待补；不据此提前勾选 T4。

## 任务进度

本轮 Windows 服务增量编译已结束，`cargo test -p zen-agent-service --no-default-features --test workspace_files --no-run -q -j1 --offline --locked` exit 0；该命令只补编译接线，不重跑 T6 HTTP 用例。随后才启动 WSL live 目标增量编译，两项没有重叠。

WSL 启动阶段曾返回 `Wsl/Service/HCS_E_CONNECTION_TIMEOUT`，连独立 `/bin/true` 也连接超时；当时新增恢复范围的 Linux 编译实际未开始，没有生成日志或新二进制。WslService/vmcompute/hns 均显示 Running，但这不足以证明虚拟机可执行命令。用户随后明确授权重启 WSL，执行 `wsl.exe --shutdown` 后 Ubuntu `/bin/true` exit 0，连接恢复；再单独启动同一 live 目标的增量编译。T4 最后一项保留未完成，T5/T7 尚未开始，不把历史分项输出写成整项 passed。编译后仅运行 `failures` 范围，不重建镜像、不重跑已完成的两个 clone 和隔离检查。

T4 HTTPS 恢复运行已输出两个 Session clone 成功、A 私有提交在 B 的对象与 refs 中不存在、磁盘无测试凭据/helper、本地 native Git 查询成功。测试提交 `0f18f0439f48cd4c61d5129c0f6984e6bc429b47`。系统随后于 20:00:04 再次启动，原进程及临时数据库丢失，本次无最终 exit/passed，不能登记为整项通过。已有分项结果保留；同一 live 目标增加 `ZEN_AGENT_REPOSITORY_LIVE_SCOPE=failures`，仅补获取失败保输入、解绑和清理，不再 clone 或重做私有提交实验。后续 fixture 放在私有持久目录，避免重启丢失临时数据。

- [x] T1：私有文件版本、流式上传、CAS、软删除、认证下载、旧文件迁移和启动恢复/回收。
- [x] T2：固定输入、Session 容器与生命周期。
- [x] T3：统一容器工具路由，无宿主回退。
- [x] T6：交付、显式保存、项目 Once 发布及客户端；M2a 无 Git 闭环已验。
- [x] T4：可选绑定、凭据与独立 clone；双 clone/隔离分项与中断后缺失范围组合验收完成。
- [ ] T5 验收：编码已收口并提交；真实固定 SHA 推送/冲突/中断对账等缺项后置。
- [ ] T7 验收：新链路装配与旧专用代码退役已收口；最终编译/装配边界验收后置。

T5 已开始：新增 `team_repository::publish_uses_approved_candidate_once`，沿用真实 fenced SQLite、Task/Session 身份和现有 Once 决策/消费，先确认缺失候选与事务发布意图能力。保持同一集中目标，不新增审批账本或测试目标。

## T5 编码收口，验收后置

2026-11-14：主代理静态核对候选冻结、平台字节散列、工具注册/默认策略、M0 消费事务、唯一认领、传输/私有额度和只读恢复接线；补齐审批摘要的 binding_version/credential_version。T5 编码收口。未运行新的编译或测试；此前续接没有最终结果，运行未收敛原因尚未确认，不归因为已证实的代码问题。固定 SHA 推送、一次远端冲突、一次中断对账、原 Once 定向回归及最终工作区编译仍待用户恢复验证后补齐。

新增候选存储、平台 bundle 保管、受控 verify/publish/probe 模式及 repository.prepare_publish/publish_branch 工具。沿用 M0 Once 原消费事务原子写入唯一发布意图；不新增审批账本。候选到期、绑定/凭据版本和当前成员权限均在消费与执行前校验，启动仅只读对账，不重推。

最初 Windows RED 编译被主机重启打断，日志为空；随后 Linux 启动报 HCS_E_CONNECTION_TIMEOUT，没有真正运行 Cargo，不能算代码 RED。按既有授权重启 WSL 后补实现；源码已确认当时缺少候选类型及接口。Linux 存储集中用例首次 1 passed（1.74s）；扩展撤权与审批目标篡改后 1 passed（1.89s），exit 0，另覆盖真实 Once 并发消费/发布认领、跨 owner、到期和凭据轮换回滚。本轮没有重跑 T4 离线用例。

固定 worker 和唯一 session_container_live 目标已编译 exit 0。本地 Git 基础镜像离线构建 T5 镜像 `sha256:22f82a459a2670ee2dae51e06d0d261adf330021e6f559fe8171a4dc00e05cd8`。第一次 HTTPS 验收 1 failed（23.97s），尚未推送：持久 fixture 路径使 Unix socket 超出 SUN_LEN；修正为通过已打开的私有作业目录 fd 绑定同一个 socket，保留 /job/.transport.sock 和既有挂载/身份边界。只续跑尚无通过结果的 T5 live，不重复 T4/M2a。

socket 修复后真实 clone、固定 SHA bundle 导出、全新裸仓库验证、平台字节篡改拒绝及准备后改变 HEAD 均已通过。第二次用例 1 failed（162.13s）：实际工具入口返回 `policy rejected tool: repository.publish_branch`，尚未调用 push。根因是 StaticPersonalPolicyEvaluator 的精确分类表缺少两项新工具；已补 prepare=Read、publish=Once，保留通用 Deny 优先级。测试使用持久 fixture `/home/ddxso/.local/share/zen-agent-m2-fixtures/tmp/.tmpEJsTI3` 和候选 `4b1c1c74-5b3a-40c2-b02e-569c17bb6738` 续接，跳过已通过的 clone/提交/bundle/篡改检查，不延长候选期限、不轮换凭据版本。最终真实推送、冲突和中断对账仍待结果。

## T7 编码收口，验收后置

2026-11-14：在同一 v0.23-m2 主目录顺序完成，未使用子代理。团队 from_config 强制配置 Session 容器，移除 ZEN_AGENT_SESSION_CONTAINERS 过渡开关；非本地单用户 Session 缺少 Workspace 容器服务时工具直接拒绝。无 Git 配置仍合法，仓库白名单缺省为空。

静态调用盘点后删除 ReadonlyGitRuntime/admission、256MiB snapshot、旧 git-query workspace package/专用 live 及 runner；删除旧二次回写产品派发、续执行和专用产品用例。私有目录原语仍服务 document engine，保留历史目录前缀/所有权及路径检查；M0 authority 启动迁移/fencing、底层输出协议及历史审批到期/拒绝回收保留。旧 brokered.output.apply 的 approve 在决策前返回 approval.output.path_retired，不能恢复旧回写。

Cargo.toml/Cargo.lock 仅做静态依赖文本退役，移除旧 workspace package、gix 专用树及 adapters 的无调用依赖，没有运行 Cargo resolver、构建、测试、镜像或 Docker。锁文件在最终 --locked 编译中的一致性仍待验证。详见 [T7 调用盘点](m2-retirement-inventory.md) 与 [runbook](m2-workspace-runbook.md)。未推送、合并或启动服务；Cargo 版本与 release_ready 未改。编码已收口，M2 出口仍未验收。

## T4 验收收尾

用户授权后 `wsl.exe --shutdown` 与 Ubuntu `/bin/true` 组合 exit 0，WSL 恢复。Linux 同一 `session_container_live` 目标增量编译 exit 0，未重建镜像。仅执行 `ZEN_AGENT_REPOSITORY_LIVE_SCOPE=failures`，最终 1 passed、1 filtered、81.13s、exit 0，并输出 `M2_REPOSITORY_FAILURES_PASS redirect_denied=true failed_fetch_kept_inputs=true unbound_session=true`。本次两个 fixture Session 的容器经适配器确认停止/缺席后精确清理；HTTPS fixture 镜像复用 `sha256:b1a88695667859b7908ae1a0f1e6068e680e1f79dac2fb31c9aab70b72638f65`，服务端仍校验 TLS，未跟随重定向。

测试控制配置、证书及数据库位于 `/home/ddxso/.local/share/zen-agent-m2-fixtures` 的私有目录。此前双 clone/私有对象及 refs 隔离/无凭据 helper/本地 Git 查询已成功的分项未重跑；本次只补缺失结果，不能写成默认 `all` 范围整项重新通过。Windows `team_repository` 的 1.96s 通过记录及本轮 service compile-only exit 0 沿用。客户端仓库 CAS 冲突现在报告 `repository.binding_conflict`；服务 HTTP 用例未重复。T4 实现与必要边界组合验收完成，T5/T7 尚未完成。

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

T2/T3 Session 容器及程序路由、T6 导出与真实 HTTP 无 Git闭环已通过下述定向验收，M2a 已完成。可选 HTTPS Git、飞书登录和生产部署仍未验，不能声明 M2 全部完成。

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

## T6 定向验证

先运行 `deliver_save_and_publish_preserve_fixed_bytes`，因缺少交付/保存接口及类型失败。基础实现后该用例 1 passed（1.87s）。在同一目标内扩展实际 RuntimeBuilder→工具→M0 Once，不新增测试目标；保存审批期间修改输出，批准后仍保存审批前固定字节，重复批准拒绝。项目发布先撤权，旧批准不能完成；恢复成员资格后新请求/新 Once 可发布，重放拒绝。私有产物不随项目成员资格开放，固定项目文档按当前成员读取和复制。

组合命令 exit 0：app `team_workspace_files` 7 passed（9.73s），service `workspace_files` 2 passed（2.63s）。HTTP 用例包含上传→服务端解析固定输入→创建/准备 Session→交付→认证下载。随后仅扩展并运行该 HTTP 用例，真实 TCP socket 和共享 WorkspaceClient 的有界流式上传/下载、create_new 不覆盖本地文件、Artifact 输入选择通过：1 passed（1.22s），1 filtered。CLI 接入现有 session 命令，TUI/ACP 沿用通用工具结果展示 ID/链接/冲突。

容器导出复用 Session worker/command 和不可变字节存储，不增加导出后端或任务框架。Linux worker 用 openat/O_NOFOLLOW/O_NONBLOCK 逐段取得文件句柄，要求普通文件、nlink=1、有界大小；先冻结句柄身份/大小/mtime/ctime，再预留实际大小并读取，对读取后句柄及路径重查，失败丢弃字节/释放预留。项目文档版本与当前成员 CAS 在 SQLite 事务裁决，字节复用已验证 Artifact，保留版本计入项目额度；不建立另一套审批表。

Linux 导出 worker 和 app live 目标编译 exit 0，离线固定镜像已更新为 `sha256:a61c906a2a5806ced044278775546960dd0654c7d354a85be0235e43db310bfb`。唯一 app live 目标增加 `delivery` 范围，仅跑尚未验证的 PDF 交付/安全导出/保存/重开复用，不重复 T3 程序/MCP 阶段。Linux HTTP 目标首次编译缺 `openssl-probe 0.2.1` 本地缓存，仅下载 Cargo.lock 锁定版本，无依赖升级。真实边界运行结果待补，当前不声明 T6/M2a 已完成。

遵循用户最新约束：已通过且未受后续改动影响的用例不重跑，不跑全量测试/压力/平台矩阵；只保留计划中尚未覆盖的真实容器导出和 HTTP 闭环，阶段末工作区编译留到 T7。

第一次 `delivery` live 因会话中断没有最终测试结果，不能登记为 passed。持久记录已确认 `native.shell.run` 文档生成和 `workspace.deliver_artifact` 均 SUCCEEDED，交付 PDF 为 17016 bytes，sha256 `f4e0dd6beaed262df690883339b49bf323d2562bedd057ae70a2ef8feb505b24`。中断后的测试进程已退出，保留的唯一 Session 及产物被续接使用，未重新渲染或交付该 PDF。

剩余导出反例合并为同一次容器执行：越界、symlink、硬链接、FIFO、超大文件、源替换拒绝全部通过；修改输出后原 Artifact 仍可读。续接真实应用方法保存 `/workspace/files/input.txt`，沿用选定 v1 更新为 v2。随后通过真实 loopback HTTP + WorkspaceClient 上传保留 PDF、创建固定输入 Session，在同一受控 Session 容器内用镜像 Poppler 提取文本，交付→认证下载→显式保存；关闭 HTTP 服务并释放旧服务/数据库句柄后重新连接存储，新 Session 选择该固定保存版本，容器内核对 SHA 一致。全程无仓库绑定或 Git。

该一次性续接入口编译 exit 0、运行 exit 0，最终记录 `M2A_PASS http=true docker=true document=true export_guards=true source_save=true restart_reuse=true git=false`。它只用于接续已中断的 fixture，源码/日志留在不提交的 `.dsh-tmp`，临时 Cargo example 已移除；没有新增正式测试目标或重跑前述离线用例。三个实际使用的测试容器均经原适配器确认停止后删除。镜像仍为上述 `a61c906a…`。固定输入、A/B 隔离、CAS 和真实 Once（含撤权/重放）沿用同版本集中目标的已通过证据。T6/M2a 已完成；T4/T5/T7、真实 HTTPS Git、飞书及生产部署保持未验。
