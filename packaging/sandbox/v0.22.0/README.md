# v0.22.0 readonly Git workload

M3 使用独立静态 Rust worker，继续消费已有 sandbox-init workload bundle v1。既有 scratch 镜像中没有 Git、shell 或动态 loader；本版不重建镜像、不在运行时安装或拉取程序。

## M3-T1 候选

候选包为 `bins/zen-agent-git-query`，冻结 `gix = =0.88.0`，关闭 default features，仅显式开启 `sha1/status/revision/blob-diff`。完整依赖由根 `Cargo.lock` 记录。新增依赖没有替换现有锁定包版本。

实际 feature 树仍包含 attributes、gix-command、gix-filter、gix-protocol 和 gix-transport；不能把关闭 default features 等同于删除外部执行能力。T1 历史 probe 只处理操作者生成的普通本地合成夹具；以 isolated/strict options 关闭环境、用户/系统配置、include 与安装目录发现，提交遍历关闭 commit graph，状态关闭子模块与重命名，文本 diff 直接使用内存算法。仓库本地配置及属性的完整准入关闭规则已由 M3-T3/T4 实现。

T1 的 `--feasibility-v1` 临时入口已在 T4 移除。当前入口仅接受 `--protocol v0.22.0-readonly-git-query-v1`，从不超过 64 KiB 的 stdin 解码封闭查询，对固定 `/workspace` 执行 status/log/diff/show，并在输出前过滤敏感历史路径。JSON 总量包含转义和元数据，不超过请求预算和 64 KiB。程序不调用状态 helper、外部 diff、过滤器、网络或宿主 Git。

## 构建与 ABI

固定工具链是 Rust **1.91.1**。仓库 `rust-toolchain.toml` 仍为 stable；执行时显式选择工具链，不能用 stable 名称作固定版本证据。

```powershell
$env:CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER = 'rust-lld'
$env:RUSTFLAGS = '-C target-feature=+crt-static'
cargo +1.91.1 build --locked --offline --release -p zen-agent-git-query --target x86_64-unknown-linux-musl -j 1
```

Windows 交叉构建与 Ubuntu/WSL 原生 Linux 编译器构建均已产生 musl ELF，并分别通过当前 ABI loader 和实际 Linux 容器验收。固定编译器 commit 均为 `ed61e7d7e242494fb7057f2657300d9e77bb4fcb`、LLVM 21.1.2。Linux 编译期间官方 musl 标准库仍在下载，实际使用从本机 rustup 安装的同版本目标复制到工作区的私有 sysroot；43 个文件逐一核对 SHA-256，记录在 `target/v0220-m3-linux-sysroot/component-files.json`，其摘要为 `c4b6559927989ce0f772fadc308a56f2d47dc93fa35bc585be93e3c2fcc12e71`。

原生 Linux 的实际构建命令（在 Ubuntu 中）为：

```sh
cd /mnt/e/taiyi-soft/zen-agent
PATH=/home/ddxso/.cargo/bin:/usr/bin:/bin \
CARGO_HOME=/mnt/c/Users/ddxso/.cargo \
CARGO_TARGET_DIR=/mnt/e/taiyi-soft/zen-agent/target/v0220-m3-linux-build \
CARGO_TARGET_X86_64_UNKNOWN_LINUX_MUSL_LINKER=/home/ddxso/.rustup/toolchains/1.91.1-x86_64-unknown-linux-gnu/lib/rustlib/x86_64-unknown-linux-gnu/bin/rust-lld \
RUSTFLAGS="--sysroot /mnt/e/taiyi-soft/zen-agent/target/v0220-m3-linux-sysroot -C target-feature=+crt-static" \
cargo +1.91.1 build --locked --offline --release -p zen-agent-git-query --target x86_64-unknown-linux-musl -j 1
```

T1 历史产物为 6,474,360 字节，SHA-256=`e3b79ac102ac79f35ee3814ae7a35dbc474a91002c5f594af5cb1e3d89cdf726`。T4 正式协议产物为 **4,228,480 字节**，SHA-256=`d80e1bfc0173ea5e712bef74fd82963f990d6b0f4e0ea2eb981a06b1493124e2`，路径为 `target/v0220-m3-linux-build/x86_64-unknown-linux-musl/release/zen-agent-git-query`。Ubuntu/WSL 与 Docker Desktop Linux VM 是 Windows 主机上的开发验证；不将它们写成 native Linux 主机资格，也没有使用或发布新的 builder/image。

bundle manifest 使用 `v0.20.0-workload-bundle-v1`、platform=`linux`、entry=`zen-agent-git-query`、实际 `sha256:` 摘要、interpreter=null、dependencies=[]。只有 `WorkloadBundleManifest::load_and_verify_linux_abi` 成功才能作为合法候选；动态 ELF、其他架构或非空 dependencies 不放宽。

## 验证入口

```powershell
$env:ZEN_AGENT_TEST_GIT = 'C:/Program Files/Git/cmd/git.exe'
cargo +1.91.1 test -p zen-agent-git-query --locked --offline -j 1
cargo +1.91.1 tree -p zen-agent-git-query --locked --offline -e features --target x86_64-unknown-linux-musl
```

普通用例核对 HEAD、提交遍历、HEAD/index blob、staged/working diff、status、index 不变及 isolated include/环境权限。Git CLI 仅生成私有测试夹具，子进程无继承配置或环境；操作者须先核对其绝对路径、版本和摘要。

Linux 静态验收用例默认 ignore，必须显式提供已核对输入再运行：

```powershell
$env:ZEN_AGENT_TEST_STATIC_GIT = (Resolve-Path 'target/v0220-m3-linux-build/x86_64-unknown-linux-musl/release/zen-agent-git-query').Path
$env:ZEN_AGENT_TEST_DOCKER = 'C:/Program Files/Docker/Docker/resources/bin/docker.exe'
$env:ZEN_AGENT_TEST_DOCKER_ENDPOINT = 'npipe:////./pipe/dockerDesktopLinuxEngine'
# 从已核对的现有 image identity manifest 取得不可变 repo digest。
$env:ZEN_AGENT_TEST_SANDBOX_IMAGE = (Get-Content $ImageIdentityManifest -Raw | ConvertFrom-Json).image
cargo +1.91.1 test -p zen-agent-git-query --locked --offline -j 1 --test worker_feasibility v0220_static_worker_runs_bounded_queries_inside_linux -- --ignored --exact --nocapture
```

T4 的最终 worker 验收将 `ZEN_AGENT_TEST_STATIC_GIT` 指向上述原生 Linux 产物；Windows 交叉产物的先行验证不重复加入最终用例数量。

该用例先验证真实 ELF 的 manifest/ABI，再在既有固定 digest 镜像中运行候选。网络关闭、rootfs 和输入只读、用户 65532、capabilities 全关闭、no-new-privileges、512 MiB/1 CPU/32 个 PID 名额；核对 status、log、working/staged diff、show 共五次正式协议调用、源文件摘要不变和指定测试容器零残留。它是 worker 容器验证，不能单独作为经服务、审批、coordinator、sandbox-init 的 M3-T6 产品链证据。任务状态及候选摘要见[版本验证记录](../../../docs/plans/v0.22.0/2026-10-09-zen-agent-v0.22.0-validation-notes.md)。

快照仅复制仓库本地 `.git/info/exclude`，不继承宿主全局 ignore 配置；非空属性文件需要的转换语义明确拒绝。私有 `.git/zen-agent-filemodes.json` 绑定复制前工作文件的可执行位，避免容器只读权限投影影响 status/diff。Windows 对 `core.filemode=true` 无可靠 POSIX 来源时拒绝；普通 Windows Git 的 `filemode=false` 保持正常语义。模式记录限 1 MiB，超限保持预算失败。

## 服务启用与资源合同

可信服务配置中的可选 `sandbox.readonly_git` 包含 `bundle_root` 和 `worker_sha256`。前者是已核对的私有 bundle 绝对路径，后者是带 `sha256:` 前缀的 entry 摘要，必须与 manifest 及真实 ELF 一致。配置不接受模型指定的 executable、image、环境或宿主根；工作区身份来自服务会话。包须通过所有权、写权限、文件身份、manifest 与 Linux/amd64 静态 ABI 检查，不能以 Windows exe、动态 ELF 或其他依赖代替。

既有 Docker profile 必须提供可信本地 endpoint、CLI 身份、不可变镜像和身份 manifest，当前 authority、readiness 与 breaker 均须允许准入。Docker profile 的资源上限须覆盖 Git plan：512 MiB 内存、1 CPU、32 个 PID 名额、10 秒墙钟、64 KiB stdin 与 512 KiB 外层捕获。最终回复 JSON 单独限制为请求预算且不超过 64 KiB；捕获上限不是对模型回复上限的放宽。PID 名额包括 init 的线程，固定 Git 仍为 `allow_children=false`，没有任意子进程能力。原始仓库快照限 256 MiB，程序包限 32 MiB，封存执行视图合计限 288 MiB。

`sandbox.docker.snapshot_max_entries` 同时约束封存视图条目数，须覆盖实际仓库及程序包；较窄上限保持预算拒绝。本轮合成仓库的可信 profile 使用 10,000 条目上限，具体配置由服务验收夹具建立，不要求为其他进程开放任意能力。

四工具为 `native.git.status`、`native.git.log`、`native.git.diff`、`native.git.show`。实际执行经过 scoped approval、authority、coordinator 与 Docker sandbox-init，静态 worker 只读取 `/workspace` 下已经封存的仓库。程序包单独挂载，授权仍绑定原工作区及内容版本。缺少注册或身份/readiness 不满足时保持 SetupNeeded 或阻断准入；默认不对模型暴露可用工具，没有宿主 Git 查询回退。

仅支持已验证的普通 SHA1 仓库和封闭参数语法。gitdir 文件、外部 worktree、alternates、promisor/partial clone、需要属性转换或外部 helper 的仓库明确拒绝；ref 表达式、越根路径和 pathspec magic 不接受。`ref_name` 为正式字段，旧 `ref` 兼容别名保持，两者同时出现拒绝。敏感工作文件不复制，敏感历史在 worker 输出前过滤。

## M3-T6 真实产品链门

入口为 [run-v0.22.0-readonly-git-live.ps1](../../../scripts/run-v0.22.0-readonly-git-live.ps1)。使用 PowerShell 7，在项目根运行；以下变量均由操作者核对现有输入后取得，不猜测镜像 digest、endpoint owner 或 worker 摘要。`$VerifiedEndpointOwners` 是已验证的 owner/允许写入主体 SID 列表，以分号或逗号分隔；`$FreshEvidenceDirectory` 必须为项目内尚不存在的绝对目录。

```powershell
$runnerInputs = @{
    DockerCliPath = $VerifiedDockerCliPath
    Endpoint = $VerifiedLocalEndpoint
    PipeServerPath = $VerifiedPipeServerPath
    AllowedEndpointOwners = $VerifiedEndpointOwners
    Image = $VerifiedImmutableImage
    ImageIdentityManifest = $VerifiedImageIdentityManifest
    WorkloadBundlePath = $VerifiedGitWorkloadBundle
    FixtureGitPath = $VerifiedFixtureGitPath
    EvidenceDirectory = $FreshEvidenceDirectory
}
& ./scripts/run-v0.22.0-readonly-git-live.ps1 @runnerInputs
```

runner 验证 endpoint owner/写入主体及 server、私有 CLI 副本 hash、镜像与 worker manifest，建立独立私有服务根，先发现再显式执行默认 ignored 的 `readonly_git_product_live`。固定 Rust 1.91.1、`--locked --offline -j 1`，使用 SHA2 测试优化配置。测试专属迟缓 worker 由固定 Windows 编译器交叉构建为 Linux musl 静态 ELF，复用上述逐文件核对的 43 文件 sysroot，仅用于运行中取消/超时；不修改生产 worker 或依赖 WSL 启动。

成功须精确发现并执行 1 个入口、完成 21 个独有场景，并核对四查询、审批拒绝零激活、预算、原源/视图变化、工作区隔离、敏感历史、取消/超时、宿主内容不变和资源清理。默认 ignored 不计通过；缺条件打印具体 BLOCKED，失败或诊断运行不计资格。每次建立新 evidence 目录，不删除共享 target，不覆盖历史证据，不自动构建、拉取或发布镜像。

2026-10-10 原始不可变镜像及 T4 worker 的正式运行结果为 **DEV_PASS**，21 个场景、10 次实际 Docker start event，四个服务根的 Starting/Running intents、临时视图、所属容器和 runner 私有 CLI 进程均为 0。内存 lease registry 未直接读取，清理判断结合终态审计与所属资源证据。证据在 `target/v0220-m3-live-20261010-111555/`；源码候选为 `6b132205` 加当时 T6 工作树，精确摘要、诊断排除与平台限制见[版本验证记录](../../../docs/plans/v0.22.0/2026-10-09-zen-agent-v0.22.0-validation-notes.md)。该 T6 门是 Windows 主机/Docker Desktop Linux VM 开发验证，`release_ready=false`；当时 M4 未开始。M4 后续在干净已提交候选 `3ea309ee` 再运行真实链，21 个场景、10 次启动、所属资源零残留通过，最新资格及限制见版本验证记录。
