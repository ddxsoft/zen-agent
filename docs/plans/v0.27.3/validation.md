# v0.27.3 子代理验收记录

## A0–A1 执行链

基线 `master` 的 `98f9b6bf` 加本地更改。环境为 Windows、SQLite、回环 gRPC 和离线脚本模型。

| 命令 | 退出码 | 范围 |
| --- | --- | --- |
| `cargo test --locked -p zen-agent-adapters -p zen-agent-app --test v0273_lease_and_failures --test v0273_subagent_chain --test v0273_subagent_budget` | 0 | 7 条用例覆盖旧库迁移、名额竞争、决定重放、原子回滚、并发槽、派发账本和重启回收 |
| `cargo test --locked -p zen-agent-core --lib` | 0 | 4 条现有配置用例 |
| `cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team,test-support --test v0273_failure_injection` | 0 | 真实 Personal gRPC 审批与生产队列消费者，批准前零子资源，两条独立子会话并行只读、持久结果、运行中取消和默认关闭 |
| `git diff --check` | 0 | 补丁检查 |

并发测试复现过续租竞争阻塞执行的情况。将续租和模型执行作为同时可推进的异步分支后复跑通过。子任务使用模型循环服务中的限额执行路径，复用模型适配器、工具授权及可取消轮次。

本阶段服务测试通过固定夹具提交 W1。父模型发起委托时的资源估算、回执与结果交付，以及 Team 的容器和撤权路径由 A2–B 验收。

## A2–B 产品验收

环境为 Windows、SQLite、回环 Personal gRPC、Team HTTP 路由、离线脚本模型和 Team 容器夹具。Personal 服务测试启动生产队列消费者。Team 测试通过实际 HTTP 和 SSE 触发父轮、审查及撤权，通过同一 SQLite 领取接口和执行器领取子任务。

双端用栅栏确认两条不同子轮同时进入模型调用，再放行子任务，读取游标和两份结果，由原父轮合并。拒绝用例确认子任务 ID 为空。Team 验证同项目另一个账号无法读取父轮 SSE、审查、列出或取消委托。撤权用例在子模型调用已开始时移除项目权限，验证旧租约禁止继续派发、原 SSE 关闭、运行中的子任务取消。

结果隔离用例覆盖外来父任务查询、重复游标、UTF-8 分页及结果正文篡改校验。协议往返覆盖省略新字段和显式 `readonly`。

| 命令 | 退出码 | 范围 |
| --- | --- | --- |
| `cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team,test-support --test v0273_subagent_product --test v0273_failure_injection` | 0 | 3 条服务集成用例 |
| `cargo test --locked -p zen-agent-adapters -p zen-agent-app --test v0273_lease_and_failures --test v0273_subagent_chain --test v0273_subagent_budget --test v0273_subagent_tools` | 0 | 8 条执行链与工具隔离用例 |
| `cargo test --locked -p zen-agent-proto --test proto_smoke` | 0 | 89 条协议用例 |
| `cargo check --locked -p zen-agent-client -p zen-agent-cli` | 0 | 客户端和 CLI 编译检查 |
| `git diff --check` | 0 | 补丁检查 |

Windows 原附带的 `protoc` 启动失败。本轮以 `PROTOC` 指向同版 libprotoc 31.1 运行协议生成。测试未调用线上模型或 Docker。

既有 `team_sessions` 回归夹具原先重复声明打包模板中已有的 `workspace.publish_document` TOML 表，已改为直接使用模板。Windows 受限环境重跑后 1 条通过、2 条在工件导出的 `hard_link` 调用返回 `os error 5`。同目录探针单独复现了硬链接拒绝。

当前观测落在任务事件、资源预留记录和服务结构化日志中。

## Linux Team 补验

Team 部署目标为 Linux。定向验收通过本机 WSL2 Ubuntu 运行，源码取自同一主工作区，构建产物和测试临时文件位于 Linux 文件系统。测试进程以普通用户运行，按仓库 CI 要求临时加入工作区组 GID 65532。模型与容器沿用测试夹具。

```sh
cargo test --locked -j 2 -p zen-agent-service --no-default-features --features edition-personal,edition-team,test-support --no-fail-fast --test team_sessions --test v0273_subagent_product --test v0273_failure_injection
```

命令退出码为 `0`。

| 测试目标 | 结果 |
| --- | --- |
| `team_sessions` | 3 条通过，含 Windows 上遇到硬链接权限错误的两条回归 |
| `v0273_subagent_product` | 2 条通过，覆盖 Personal 与 Team 委托及 Team 撤权 |
| `v0273_failure_injection` | 1 条通过，覆盖审批与并行执行 |
