# M2-T1.3 C07 Repository bundle 边界

日期：2026-11-20；起点 `6602d9bb`。在主工作区顺序执行，无子代理；未运行 Docker／Linux 或全量回归，未重复 Session 通用、document worker、init 或 schema 的行为专项。

## 输入与生产路径

Linux CLI `--repository-bundle <sha>` 仅在精确参数个数且 `repository_bundle` 成功时返回；该函数先校验容器标记及 40/64 位小写十六进制 SHA，拒绝共享 objects alternates／shallow 仓库。为指定 SHA 在 UUID 临时根下创建独立 bare export.git 和固定 `refs/heads/candidate`，借用源 objects，但不修改源 HEAD 或 refs。Git 固定为 `/usr/bin/git`，固定参数禁止网络协议、hooks、fsmonitor 和 replace objects，导出单一 candidate ref，不使用 --all。

将已有职责提取为私有命令构造、环境配置、临时引用准备和文件读取校验。SHA 在临时引用 helper 写入前再次校验；生产根 `/workspace/repo` 不变，alternates 内容在 Linux 下仍为 `/workspace/repo/.git/objects`。无新增生产公开 API 或执行权限。

Linux 专属 process_group、16MiB RLIMIT_FSIZE、40 秒 timeout、status 成功检查、stdout 导出和临时根清理仍位于原函数，未改变。产物仍要求普通文件、非链接、大小 >0 且 <=16MiB。当前平台测试这些可移植职责，**未验证 Linux 编译、rlimit、进程树清理、真实 Git bundle 成功或错误退出**，不能把私有 helper 检查当作整个导出运行时验收。

## 实际核心验证

Cargo 共用 `--locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default`；harness 为 `-- --test-threads=1`。

| 记录 | 实际结果 |
|---|---|
| [bundle-red](logs/t13-repository-bundle-red.log) | 新测试先加入，缺少 helper 导致编译 exit101，不是行为红测 |
| [bundle-green](logs/t13-repository-bundle-green.log) | `--test v024_session_worker_boundary repository_bundle_`：4 PASS，覆盖固定程序／argv／cwd／五变量、SHA40/SHA64 单一 ref 与源 HEAD/refs 保持、非法 SHA 写入前拒绝、缺失／目录／空／超大产物拒绝及受限字节回读 |
| [env-red](logs/t13-repository-env-red.log) | 临时移除环境清除，真实测试子进程继承秘密导致 exit101；随后恢复完整源码 |
| [bundle-final](logs/t13-repository-bundle-final.log) | 同专项：exit0，6 harness PASS，含普通 harness 下直接返回的 child probe；5 个有效场景之一要求真实子进程成功、无秘密／GIT_CONFIG_COUNT 及验证标记 |
| [worker-closure](logs/t13-repository-worker-closure.log) | `--test v0200_m5_source_closure session_worker_`：exit0，2 PASS；通用区段两个登记和完整 worker 源码三个登记均匹配 |
| [full-closure](logs/t13-repository-full-closure.log) | 同目标的 `repository_process_sources_match_the_closed_allowlist -- --exact --test-threads=1`：exit101，0 PASS/1 FAIL，当前首个差异 `create_directory_link::std::process::Command::new#1` |

Unix 符号链接产物拒绝测试有明确 cfg(unix)，当前 Windows 未发现／未运行，不计通过。正向文件回读使用受控字节，不冒充有效 Git bundle。Windows 生产 binary 对新可移植 helper 出现 unused-function 警告；对应 helper 已由 private binary-module test harness 实际执行，未关闭全局告警。

## 登记与剩余门禁

仅新增 `repository_bundle_command::tokio::process::Command::new#1`：owner=module、基数1、`container_session_worker / fixed_repository_candidate_bundle / v0.24.0-m2-repository-bundle-v1`，绑定本次实际测试目标。全文件检查同时覆盖另两个 Session 调用点；原通用区段测试仍保留并明确限定自身两个函数，不能替代全文件或全仓检查。

全仓仍 FAIL。当前差异定位为 `crates/zen-agent-app/src/app/services/tool/tests.rs` 的 Windows junction helper `create_directory_link`，其命令用于测试。下一步核对父模块 cfg(test) 归属并为扫描器补精确的文件／模块规则和反例；**不直接把 cmd/mklink 加入生产 allowlist，也不按 tests.rs 文件名统一豁免**。还需继续发现后续差异。

M2-T1/C07 仍在进行，T2–T7 未启动；T4.4 仍延期、发布标志保持 false。作者按生产调用、权限、文件与参数差异自审，无数据或 schema 变更，可按提交独立回退。源码和日志身份见 [manifest](repository-bundle-manifest.json)。
