# v0.22.0 readonly Git workload

M3 使用独立静态 Rust worker，继续消费已有 sandbox-init workload bundle v1。既有 scratch 镜像中没有 Git、shell 或动态 loader；本版不重建镜像、不在运行时安装或拉取程序。

## M3-T1 候选

候选包为 `bins/zen-agent-git-query`，冻结 `gix = =0.88.0`，关闭 default features，仅显式开启 `sha1/status/revision/blob-diff`。完整依赖由根 `Cargo.lock` 记录。新增依赖没有替换现有锁定包版本。

实际 feature 树仍包含 attributes、gix-command、gix-filter、gix-protocol 和 gix-transport；不能把关闭 default features 等同于删除外部执行能力。当前 probe 只处理操作者生成的普通本地合成夹具；以 isolated/strict options 关闭环境、用户/系统配置、include 与安装目录发现，提交遍历关闭 commit graph，状态关闭子模块与重命名，文本 diff 直接使用内存算法。仓库本地配置及属性的完整准入关闭规则继续由 M3-T3/T4 实现。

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

本轮最终验收将 `ZEN_AGENT_TEST_STATIC_GIT` 指向上述原生 Linux 产物；Windows 交叉产物的先行验证不重复加入最终用例数量。

该用例先验证真实 ELF 的 manifest/ABI，再在既有固定 digest 镜像中运行候选。网络关闭、rootfs 和输入只读、用户 65532、capabilities 全关闭、no-new-privileges、512 MiB/1 CPU/32 进程；核对 status、log、working/staged diff、show 共五次正式协议调用、源文件摘要不变和指定测试容器零残留。它是 worker 容器验证，尚不能作为经服务、审批、coordinator、sandbox-init 的 M3-T6 产品链证据。任务状态及候选摘要见[版本验证记录](../../../docs/plans/v0.22.0/2026-10-09-zen-agent-v0.22.0-validation-notes.md)。

快照仅复制仓库本地 `.git/info/exclude`，不继承宿主全局 ignore 配置；非空属性文件需要的转换语义明确拒绝。私有 `.git/zen-agent-filemodes.json` 绑定复制前工作文件的可执行位，避免容器只读权限投影影响 status/diff。Windows 对 `core.filemode=true` 无可靠 POSIX 来源时拒绝；普通 Windows Git 的 `filemode=false` 保持正常语义。模式记录限 1 MiB，超限保持预算失败。
