# M2-T1.3 C07 Session worker 通用进程边界

日期：2026-11-20；起点 `acb5577b`。当前主工作区顺序执行，无子代理，未运行全量回归、Docker 或 Linux 现场；没有重复已有 document worker／sandbox-init／schema 专项。

## 消费者与权限审阅

`crates/zen-agent-adapters/src/bin/session_worker.rs::process` 为私有通用执行函数，调用者如下；它不是文档 worker 的固定工具边界，不能套用其登记理由。

| 调用者 | 已有约束／输入 |
|---|---|
| `run` 的 shell 分支 | 先要求 Linux、`/.dockerenv`、授权根及工作目录，再检查 Shell capability；只为 `native.shell.run` 解析严格输入并限制命令长度，以固定 `/bin/sh -c` 执行用户获授权的命令 |
| `local` | LocalProcess capability、工具名字符、固定 extension 根、manifest 大小、source/backend 配对、所需环境／配置空集、相对 entry 校验与 canonicalize 根内限制；Python `-I`、Node 或 entry，加 manifest 参数；stdin 必须是可解析 JSON |
| `git_query` | 绑定 `/workspace/repo`、FilesystemRead capability、真实根及 `.git` 非链接；已有闭合查询解析器、literal pathspec、禁止 hooks/fsmonitor/外部 diff/textconv/网络协议等固定 Git 参数 |
| `repository_bundle` | Linux 专属独立命令构造，不调用上述通用 process；本批不登记它，仍待独立审阅和保护 |

从 `process` 提取私有 `session_process_command` 和 `configure_session_environment`，不增加生产公开 API 或新的可执行程序／权限。保持非空 argv、输出预算 1..1MiB、`/workspace`、原样参数、清环境及七个固定变量、三条管道、kill_on_drop 和 Unix process_group。超时仍夹在 1..55000ms，累计输出检查、失败时终止并等待、worker exit75 和外层停止容器职责保持。

另修正了现有 Unix 分支的明确名称错误：PID 声明为 `_pid`，失败清理却引用未定义 `pid`，现统一使用 `_pid`。**本次没有 Linux 编译／执行证据**，该名称修正不能作为 Linux 全部编译或进程树清理通过的证明。

## 核心保护与精确登记

binary 原来 `test=false`；新增 integration harness 以私有模块编译生产 binary 源码，执行同文件 `cfg(test)` 单元测试，不扩大生产导出。覆盖真实参数边界、环境、预算拒绝、路径逃逸和非 Linux 在读取 stdin 前拒绝执行。真实受控测试子进程验证注入的秘密与 `GIT_CONFIG_COUNT` 被环境清除；子进程 probe 在普通 harness 下直接返回，只有父测试要求成功及验证标记才构成该场景证据。

allowlist 仅登记两个通用调用点：module 的 `session_process_command::tokio::process::Command::new#1` 和 `process::tokio::process::Command::spawn#1`，基数均 1；绑定 `container_session_worker / authorized_session_workload / v0.24.0-m2-session-process-v1` 及实际核心测试目标。未将 repository bundle 或未知构造器加入白名单。

共同 Cargo 参数为 `--locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default`，harness 使用 `-- --test-threads=1`。

| 记录 | 目标与结果 |
|---|---|
| [worker-red](logs/t13-session-worker-red.log) | `--test v024_session_worker_boundary`：新测试先加入，缺少私有 helper 导致编译 exit101；不是行为红测 |
| [worker-green](logs/t13-session-worker-green.log) | 同上：初始 4 PASS |
| [env-red](logs/t13-session-env-red.log) | 临时移除 env_clear，过滤真实子进程环境场景：exit101，明确因继承秘密变量失败；随后用新写入恢复完整源码 |
| [worker-final](logs/t13-session-worker-final.log) | 同上完整专项：exit0，6 harness PASS，其中一个为上述普通 probe；5 个有效场景包含真实父子环境检查和当前 Windows 的宿主拒绝 |
| [host-denial](logs/t13-session-host-denial.log) | `--test local_skill_executable_tool_executor_smoke --test local_plugin_executable_tool_executor_smoke denies`：2+2 PASS，原生及 legacy executor 拒绝本地后端、无宿主副作用 |
| [git-denial](logs/t13-session-git-denial.log) | `--test native_git_tools_smoke native_git_`：4 PASS，无已验证后端时 status/log/diff/show 拒绝，未在宿主执行 Git 查询 |
| [session-common-closure](logs/t13-session-common-closure.log) | `--test v0200_m5_source_closure session_worker_common_process_calls_match_exact_registered_boundary -- --exact --test-threads=1`：1 PASS；只截取实际源码中通用命令／环境／process 区段核对两个登记，不替代完整文件或全仓检查 |
| [session-closure-final](logs/t13-session-closure-final.log) | 同目标的 `repository_process_sources_match_the_closed_allowlist`：exit101，0 PASS / 1 FAIL，下一缺口为 `repository_bundle::tokio::process::Command::new#1` |

## 限度与下一步

本批验证的是当前 Windows 可运行的参数／预算／路径／环境和拒绝契约；没有证明真实 Linux shell、Python/Node 扩展、Git 查询、超时进程树终止或容器停止。本批登记是源码清单闭合，不是新增运行时授权，也不能据此宣称这些场景或 T4.4 通过。`repository_bundle` 仍是独立未登记点，下一步审阅提交身份、仓库／路径、临时 bare ref、固定 Git 参数、文件大小／时间限制、导出与失败清理，再补对应保护。

M2-T1／C07 仍进行中，T2–T7 未启动；发布标志保持 false。作者审阅实际调用者与生产差异；按用户要求未派独立代理。本批没有 schema／协议／迁移或数据改动，可单独回退。源码和日志 SHA256 见 [manifest](session-process-manifest.json)。
