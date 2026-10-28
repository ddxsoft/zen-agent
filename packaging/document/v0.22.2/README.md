# 固定文档 worker（v0.22.2）

本目录提供内部 `report-a4-v1` 引擎。worker、原一次审批、服务装配及产品实机资格已完成；HTTP 配置和使用见[操作指南](../../../docs/operations/2026-10-28-zen-agent-v0.22.2-document-delivery-guide.md)，开发过程见[实施计划](../../../docs/superpowers/plans/2026-10-28-v0.22.2-document-delivery-implementation-plan.md)。

`engine-lock.json` 保存实际构建的 Linux/amd64 本地镜像 ID、静态 worker/init、模板、字体、源包和许可摘要。镜像 ID 不等同于仓库 manifest digest，不可直接放入 Dockerfile FROM。本地运行可使用已核对的 ID；不在运行时拉取镜像、下载字体或回退宿主转换器。重建得到不同 ID 时必须重新核对并重新验证，不沿用历史资格。基础镜像与下载内容固定，发行版运行库由构建时 apt 提供；整个镜像的实际 ID 是部署身份边界，本文不宣称不同时间构建逐字节相同。

## 构建

在仓库根运行，需 Rust 1.91.1 的 `x86_64-unknown-linux-musl` target、rust-lld 和 Docker Linux 引擎。只在操作者明确执行构建时访问固定来源。

```powershell
$env:CARGO_TARGET_DIR = 'target/v0222-worker-cargo'
$env:CARGO_INCREMENTAL = '0'
$env:RUSTFLAGS = '-C linker=rust-lld -C target-feature=+crt-static'
cargo build --locked --offline -j 1 --release --target x86_64-unknown-linux-musl -p zen-agent-document-worker -p zen-agent-sandbox-init
New-Item -ItemType Directory -Force target/v0222-worker-image | Out-Null
Copy-Item packaging/document/v0.22.2/Dockerfile,packaging/document/v0.22.2/report.typ target/v0222-worker-image/
Copy-Item target/v0222-worker-cargo/x86_64-unknown-linux-musl/release/zen-agent-document-worker target/v0222-worker-image/worker
Copy-Item target/v0222-worker-cargo/x86_64-unknown-linux-musl/release/zen-agent-sandbox-init target/v0222-worker-image/zen-agent-sandbox-init
docker build --progress plain -t zen-agent-document:v0.22.2-local target/v0222-worker-image
```

下载后先验摘要再解包/构建；字体 OFL 许可随镜像保留。二进制和下载资产不提交仓库。worker 中固定模板由 include_str! 编入；模板改变时必须重新编译 worker。

## 协议与预算

worker 无参数，只读 `/input/report.json`。外层输入上限 64 KiB，报告/冻结来源采用领域合同，正文作为 JSON 字符串处理。固定模板只构造文字与编号引用，不执行正文中的 Typst 语句。固定工具路径与参数，不执行 shell。运行环境清空，子进程仅保留固定语言环境和临时 HOME。

输出仅为 `/output/report.pdf`、连续 `page-001.png`…和 `manifest.json`。PDF 必须为非加密、无表单/JavaScript 的 A4 纵向 1–20 页，固定字体已嵌入且有 Unicode 映射。提取文字先逐页核对/移除固定页脚，再验证标题与全部正文；直接从该 PDF 渲染全部 PNG 并完整解码/核 CRC。

PDF ≤8 MiB、单 PNG ≤1 MiB、长边 ≤1600、manifest ≤64 KiB，总量 ≤16 MiB。所有工具共享 30 秒期限与 64 KiB 输出预算，超限终止进程组并等待结束。外层协调器仍须独立落实 1 CPU/512 MiB/64 PIDs、32 MiB tmp 和 32 MiB scratch、无网络、非 root、只读根、无凭据与无工作区挂载，并复核封存文件与身份。

已处理的转换失败也写阶段 manifest，wrapper 可正常退出以供封存。父端必须验 manifest 与真实字节，退出 0 本身不能表示 Ready。PDF 成功但预览失败时保留 PDF 阶段事实，禁止发布下载。输入/资产失败无有效 manifest 时退出 1；stderr 仅有固定错误码。

## 历史开发实验

worker 7 项定向测试通过；真实固定镜像在受限开发容器生成 3 页中文报告，全部预览已逐页查看；缺字体真实测试失败。开发实验为避免 Docker 只读根无法 docker cp，将合成输入烘入独立派生测试镜像；收集 tar 的 shell 仅是开发实验包装，不在 worker 或生产执行路径。此历史实验未经过产品 authority/coordinator，不计 DOCUMENT_ENGINE_PASS。

最终候选 `f60b6e9f` 已通过原 authority/coordinator 的真实产品验收：实际锁定镜像 `sha256:66527c51ff2416d88ce5f71d57c97e63a99800197b2fb7e5293d0c122fb5ce31`，四页实际 PDF/PNG、全页视觉检查、下载重启复读、取消与硬停封锁及 Windows 关闭。最终 Dockerfile 从已准备 runtime 复制到 scratch，清除基础镜像继承环境，不关闭原环境校验。最终清单及边界以验证记录为准。

完整命令、实际摘要、首次跨页正文比对失败及修复、三页产物证据见[验证记录](../../../docs/plans/v0.22.2/2026-10-28-zen-agent-v0.22.2-validation-notes.md)。
