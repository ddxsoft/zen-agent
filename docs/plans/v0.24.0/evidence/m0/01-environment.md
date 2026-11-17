# M0-T1.1 环境与证据基线

状态：环境核查完成，已识别外部能力缺口；不代表运行回归通过。环境 ID：`win10-x64-rust1991`。源代码起点 `fa72497ce57a84ad7acbb5c044a69dc9cc729d14`，开始时 `master...origin/master` 且工作区干净，Git dir/common dir 均为 `.git`。

## 实际环境

| 项目 | 实际值/证据 |
|---|---|
| OS | Windows 10 build 19045，X64 |
| CPU / RAM | i7-7700HQ，4 核 8 线程；17,026,445,312 bytes RAM |
| 磁盘余量 | E: 533,853,245,440 bytes；C: 7,474,278,400 bytes（11:08 UTC 采样） |
| rustc | 1.99.1，58cf8f9c3，LLVM 23.1.1；`logs/t11-rustc.log` |
| Cargo / Git | 1.99.1 / 2.56.0.windows.4；`logs/t11-cargo.log`、`logs/t11-git-version.log` |
| Rust target | 仅 x86_64-pc-windows-msvc 已安装；`logs/t11-toolchains.log` |
| Docker | 客户端可调用；服务端 `dockerDesktopLinuxEngine` 命名管道不存在，退出 1；`logs/t11-docker.log`。live 为 BLOCKED |
| Node / SQLite CLI | T1.1 时 PATH 中均未找到。T1.4 已发现 Codex 自带 Node v24.22.1（绝对路径见 t14-cli-startup.json），内置 SQLite 3.53.4（t14-sql-readiness.log）；可用其运行 Team Web，sqlite3 CLI 仍未发现。Node SQLite 不能冒充 Rust SQLx 后端版本 |
| 硬件采集 | 沙箱 CIM 拒绝，获准在沙箱外执行只读采集后成功，`logs/t11-host.json` |
| metadata | `cargo metadata --locked --offline --no-deps --format-version 1` 退出 0；`logs/t11-metadata.log` 及同名 JSON |

metadata 确认 20 个 workspace 成员，版本 0.20.0-alpha.1、edition 2021；统计是包成员数，不是最终重构目标。源码/测试规模沿用审评的“目录非空行（包含注释及内嵌测试）”定义，本任务未重新计数，不称为纯生产代码。

## 配方

| 配方 ID | 参数/用途 |
|---|---|
| default | 包默认 feature，Windows debug；每次命令独立选择 -p，避免 workspace 统一激活掩盖发包边界 |
| service-minimal | `-p zen-agent-service --no-default-features`；与默认 local-embeddings 分开 |
| service-embeddings | `-p zen-agent-service`，默认 local-embeddings |
| adapters-full | `-p zen-agent-adapters`，默认 full（含 protected-secrets/channels） |
| adapters-secrets | `-p zen-agent-adapters --no-default-features --features protected-secrets` |
| app-embeddings | `-p zen-agent-app --features local-embeddings`；app 默认无本地 embedding feature |
| cli-test / tui-test | 各包 `--features test-helpers`，仅测试支持，不是生产部署模式 |
| web-fixture | app/adapters `web-test-fixture` 仅测试，不能作为真实 Web 后端证据 |
| linux / release | 分别记录，当前 Linux 非已安装 target；不能将 Windows debug 外推为通过 |

更多 feature 精确定义见 metadata 各包 features；不使用 --all-features 代表支持组合。发布部署承诺来源 `packaging/team/README.md`：10–20 人 Linux + Docker + SQLite WAL、loopback + TLS 反代，Team 审批回调要求 channeld；Windows mock Docker 不能替代该证据。

## 复跑和保管

从仓库根按日志 JSON 的 executable/arguments 复跑，使用相同 OS、工具链和配方。构建输出固定为仓库内 `target/v024-m0/`，不删除已有 target，不把编译缓存入库；原始日志采用 `<工作包>-<场景>.log`，伴随同名 JSON。敏感配置只记录脱敏摘要，所有数据库实验使用临时合成数据。

执行脚本位于此计划专属、git-ignored 的 `.superpowers/sdd/2026-11-17-v0.24.0-m0-implementation-plan/`。PowerShell 默认策略拒绝脚本，使用获准的 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File <脚本>`，不更改全局策略。metadata 记录已验证退出码、commit、日志和参数可定位。
