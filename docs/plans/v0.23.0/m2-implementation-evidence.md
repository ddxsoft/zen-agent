# v0.23.0 M2 实施证据

实际实施起点：`v0.23-m2`，`1cea2b21`（已审评的 M2 计划）；M1 离线收尾为 `c57c09b6`。当前主工作目录顺序执行，不使用子代理，不新建 worktree，不推送。Cargo 版本和 release_ready 保持原值。

## 任务进度

- [x] T1：私有文件版本、流式上传、CAS、软删除、认证下载、旧文件迁移和启动恢复/回收。
- [ ] T2（进行中）：固定输入、Session 容器与生命周期。
- [ ] T3：统一容器工具路由，无宿主回退。
- [ ] T6：交付、显式保存、项目 Once 发布及客户端。
- [ ] T4：可选绑定、凭据与独立 clone。
- [ ] T5：固定候选与 Once 推送。
- [ ] T7：新链路切换、旧调用盘点/退役及出口证据。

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

前期已确认本机 Docker Linux daemon `28.0.4` 可用；尚未执行 Session 容器和工具 live 验收，不能据此声明容器边界通过。真实 HTTPS Git 推送、飞书登录和生产部署仍未验。
