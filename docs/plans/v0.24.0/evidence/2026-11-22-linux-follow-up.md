# v0.24.0 Linux 补验记录

源码基线为 `e6aee215d83e92b302c88f6735d40b3578d60074`。环境为 Ubuntu 24.04.4 LTS、Linux `7.0.0-43-generic` x86_64、glibc `2.39`、Rust/Cargo `1.98.1`。锁文件 SHA-256 为 `f0f07d69b44a14347741841e82f0f6592f57390a6a107cf0ff2bd28e46520d55`。使用仓库的测试 profile 和单编译任务，禁用增量编译。

## M1-T4.4 渠道进程

```bash
CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-channeld \
  --test v024_process_lifecycle v024_t44_binary_reconnect_delivery_and_shutdown \
  -- --exact --nocapture --test-threads=1
CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-service \
  --test channeld_closed_loop_smoke v024_t44_actual_service_persists_authenticated_ingress \
  -- --exact --nocapture --test-threads=1
```

Linux 实进程用例通过（1 通过、0 失败，2.48 秒）。分别通过原生 `SIGINT` 和 `SIGTERM` 停止自有进程，两次退出码均为 0，且出现优雅关闭日志。用例覆盖协议转发、服务断连与重连、停止时的在途请求、监听端口释放和无生产邮件后端时的降级。首次离线构建因本地缓存缺 `ort` 在解析依赖时退出 101，联网恢复锁定依赖后重跑。

实际服务入口和 fenced SQLite 用例通过（1 通过、0 失败，4.11 秒）。拒绝未授权桥接及来源，接受的合成飞书消息产生 1 条 Task 与 1 条 `SENT` 投递。重开数据库和重连后保留原 ID，无重复投递。真实 `channeld` 收到 `SIGINT` 后正常退出并释放端口。渠道供应商使用本地 HTTP 夹具。

## Team 现场

本机 Docker CLI 和 daemon 均为 29.6.1，存储驱动为 `overlayfs`。`python3 -B -m unittest discover -s packaging/team/tests -v` 的 13 项本地回归通过。Team Web 的 `node --check bins/zen-agent-service/assets/team/app.js` 通过，`node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs` 的 10 项行为回归通过。

`bash packaging/team/verify-live.sh` 的前置检查因缺少 `ZEN_AGENT_SESSION_DOCKER_PROFILE` 退出 1。用户确认目前没有可用试点，真实 Team 部署和飞书渠道现场验收待补。生产邮件后端仍为 `unavailable`。

用当前源码构建 `zen-agent-session-worker`，在本地基础镜像和匹配的 glibc 运行库上生成隔离镜像 `sha256:7387c0a01867877d8073868944d17972207383d6ae1edb85f708015de9369739`。在真实 Docker 中以 UID/GID 65532、只读根和禁网运行 `--measure`，得到 `{"bytes":0}`。

带隔离 profile 运行 `workspace_http_is_authenticated_owned_and_versioned` 时，创建会话返回 503，测试退出 101。清除测试进程继承的代理变量后仍复现。系统调用显示临时 Workspace 的 `chown(path, -1, 65532)` 在启动 Docker CLI 前返回 `EPERM`。当前账号不属于 GID 65532，临时设置进程 GID 需要本机 sudo 授权。完整 Docker Workspace 验收仍未通过。

## M3-T5 Mobile 重启恢复

```bash
CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-service \
  --test mobile_restart_smoke --test mobile_output_restart -- --nocapture --test-threads=1
```

共 3 项通过。真实服务子进程强制退出并重启后，已接受的 turn 不会再次派发，执行结果未知时会话保持阻断直至确认。输出恢复保留已就绪和已完成事实，无需重新生成。

## M1-T3.3 固定 ONNX 模型容量压测

```bash
ZEN_V0223_MODEL_DIR=/path/to/verified-model ZEN_V0223_EVAL_OUTPUT=/path/to/report \
  CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-app \
  --features local-embeddings --test v0223_retrieval_eval \
  semantic_live::qualify_real_semantic_capacity -- --exact --nocapture --test-threads=1
```

真实 CPU 推理用例通过（1 通过、0 失败，1029.13 秒）。两档均预热 3 次、测量 20 次，向量条数与记录数相等，生成完整。更新和删除后旧索引失效，多窗口覆盖、超长窗口和 10,001 条容量拒绝均通过。 [原始报告](m1/reports/semantic-capacity-linux-x86_64.json)

| 记录数 | 重建耗时 | 热查询 p50 | 热查询 p95 |
|---:|---:|---:|---:|
| 1,000 | 53.959 秒 | 119.492 ms | 154.901 ms |
| 10,000 | 728.546 秒 | 1048.634 ms | 1227.239 ms |

1,000 条用例通过 500 ms p95 上限。10,000 条记录了观测耗时，期间有低优先级 release 依赖编译。固定模型与 tokenizer 由脚本下载校验。ONNX 官方附件路径返回 404，Linux 归档经镜像取得，归档大小及 SHA-256、全部提取文件的 SHA-256 均与仓库模型锁一致。 [模型锁](../../../../packaging/embeddings/v0.22.3/model-lock.json) · [归档镜像](https://dl.photoprism.app/onnx/runtime/v1.22.0/)

## M3-T6 实进程栈测量

```bash
CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-cli -p zen-agent-service \
  --test v024_stack_launch -- --nocapture --test-threads=1
CARGO_INCREMENTAL=0 cargo test --locked -j1 -p zen-agent-cli -p zen-agent-service \
  --features zen-agent-cli/stack-probe,zen-agent-service/stack-probe \
  --test v024_stack_launch -- --nocapture --test-threads=1
```

默认 debug 和 release 构建各通过两项实进程用例。release 使用相同命令并加 `--release`。首次 debug 探针中，CLI 通过，service 的 1 MiB `serve` 在就绪前触发 Rust 栈溢出。Linux 在 `SIGABRT` 退出时没有常规退出码，旧夹具仅识别 Windows `STATUS_STACK_OVERFLOW`。修正后仅在 Linux debug 的 1 MiB 候选同时满足 `SIGABRT` 和 Rust 栈溢出诊断时登记这一结果。其他候选仍须就绪并以退出码 0 关闭。两项 debug 探针复测通过。

夹具修正后，默认 debug 栈用例 2 项及共享 `OwnedService` 夹具的 `v024_maintenance_process_smoke` 3 项回归通过。运行命令在上述默认构建命令中增加 `--test v024_maintenance_process_smoke`。

release 探针的 CLI 和 service 两项用例通过，使用相同探针命令并加 `--release`。CLI 的 4 条路径各候选均通过。service `serve` 在 1、2、4、8、16 MiB 及默认候选下均就绪并正常退出。

复测在原有握手输出时用临时 Linux 探针调用 `pthread_getattr_np`、`pthread_attr_getstack` 和 `pthread_attr_getguardsize`。首次采样发现 glibc 可为部分较小请求复用更大的线程栈。容量采样重跑时仅对验收进程设置 `GLIBC_TUNABLES=glibc.pthread.stack_cache_size=0`。debug 和 release 各有 120 条握手，分别覆盖 5 条路径各 6 种候选。显式请求 1、2、4、8、16 MiB 与实测相符，默认新线程实测 2 MiB，另有 4 KiB guard page。采样测量栈保留量，栈高水位与 Linux aarch64 仍待实测。现有 5 处 16 MiB 配置保留。
