# v0.28.0 审批信任探针记录

执行环境为 Windows `10.0.26300`、Rust MSVC、Cargo `1.91.1`、Docker Desktop 客户端和服务端 `28.0.4`。仓库声明版本为 `0.26.0-rc.1`。起始提交为 `bb5528017da2e3adfdf537ebd26e82004b856b97`，包含 v0.27.3 提交 `173d5537` 和 v0.27.4。执行在 `master` 主工作区串行进行。

首次 Cargo 编译在 E 盘耗尽空间后以 `101` 退出。后续运行使用 `D:/zen-agent-v0280-codex/cargo-target` 和同盘临时目录，源码仍位于主工作区。

## P0-1 结构化进程范围

基线为 `bb552801`，包含 v0.27.3。状态 **BLOCKED**。

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo test -p zen-agent-app --test v0200_m6_process_product_handoff --test v0200_m6_fixture_registration` | 0 | 7 项通过。默认运行时注册目录包含通用 Shell，注册目录和模型可见目录均无 `constrained.snapshot.test`，无效描述符注册失败。 |
| `cargo test -p zen-agent-app --features test-support --test v0200_m5_shell_routing` | 101 | 2 项通过，1 项失败。静态断言仍读取重构前的 `app/services/tool.rs`。调整断言以读取实际分派器和类型化进程实现。 |
| `cargo test -p zen-agent-app --features test-support --test v0200_m5_shell_routing --test v0200_m6_fixture_registration --test v0200_m6_process_product_handoff` | 0 | 修复后 10 项通过。 |
| `cargo test -p zen-agent-service --test v0200_m6_product_approval_live -- --list` | 101 | 旧启动夹具在两处 `tokio::spawn` 出现 `Send` 与 `ToSocketAddrsPriv` 生命周期编译错误，未进入用例发现。 |
| `docker version --format '{{.Client.Version}}\|{{.Server.Version}}'` | 0 | Docker CLI 和服务端均为 `28.0.4`。 |
| `docker run --rm --pull never --network none --read-only --pids-limit 3 --cap-drop ALL --entrypoint /bin/sh alpine:3.22 …` | 0 | 独立对照容器没有 `eth0`，根文件系统写入被拒绝，仍成功运行一个 `/bin/busybox true` 子进程。该对照只检验 PID 上限本身。 |

原 M6 结构化实机用例的测试入口已在 `192a94ed` 中移除，旧脚本的精确选择器仍指向该入口。当前环境也未配置 M6 实机用例需要的固定镜像及 Docker 客户端、端点和镜像身份材料。独立 Docker 对照未经过服务的结构化准入或续跑，不能证明真实后端进程树隔离。

合格夹具按 Once 自动解决、同风险通用 Shell 仍 Pending，以及描述符、路径、风险和来源负例的实际自动批准次数、实际派发次数均无实测结果。未引入自动审批测试接缝，也未启用进程信任。
