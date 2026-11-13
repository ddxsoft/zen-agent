# v0.23.0 M2-T7 调用盘点与源码退役

2026-11-14，分支 `v0.23-m2`。本记录是主代理静态盘点，不是编译或运行验收报告。按用户要求先完成最小编码，全部构建、测试、镜像和真实切换后置；未使用子代理。

盘点入口：`rg -n 'ReadonlyGitRuntime|readonly_git_snapshot|brokered\.output\.apply|continue_approved_brokered_output' crates bins`，再沿注册、派发、共享目录和文档调用逐项检查。

| 原调用/配置 | 处理与替代入口 | 证据边界 |
| --- | --- | --- |
| `TeamIngress::from_config` 的 `ZEN_AGENT_SESSION_CONTAINERS` 开关 | 移除开关；团队模式必须装配 `DockerSessionContainers` 与同一 `WorkspaceService`，缺配置拒绝启动 | 新默认装配未运行；T2/T3/T6 容器链历史结果保留 |
| 团队 Session 未传入容器服务的工具调用 | 在统一执行门拒绝 `session.container_unavailable`，不能使用宿主工具执行器 | 源码已接线，运行验证后置 |
| `RuntimeBuilder`、`RuntimeOptions`、`ToolServiceDeps` 的 `ReadonlyGitRuntime` 注册 | 删除注册 API、字段及 `sandbox.readonly_git` 配置；Git 可用性取 Session 服务；输入语法仍复用 `parse_native_git_input`，程序由 Session worker 执行 | T3/T4 本地 Git 查询已验；本次装配修改未编译 |
| `readonly_git_admission.rs`、`readonly_git_runtime.rs`、256MiB `readonly_git_snapshot.rs` | 删除专用执行、审批快照与对应单元/集成用例；不再复制整仓库查询快照 | Session 独立 clone 和无仓库错误由 T4/T3 承接；不重复既有用例 |
| `zen-agent-git-query` workspace package、旧 Git live/迟缓夹具/runner | 删除独占 worker、工作区成员及专用用例/脚本，移除 gix 专用依赖树与 adapters 无调用依赖 | Cargo.lock 仅静态编辑；最终锁文件一致性待编译验证，未升级依赖 |
| `readonly_git_staging.rs` 的 workload copier | 删除专用 copier；保留 `ReadonlyGitPrivateDirectory` 的固定路径、所有权、ACL、清理和摘要能力 | document staging/backend 仍调用；保留历史 `git-execution-*` 前缀以回收存量，不新建目录兼容层 |
| 工具派发 `admit_brokered_output`、输出二次等待分支 | 删除产品入口；Session 修改通过 `workspace.deliver_artifact/save_artifact/publish_document` 显式交付或保存 | T6 已有真实 Once/CAS、HTTP/Docker 闭环；本次删除未运行 |
| `continue_approved_brokered_output`、`execute_approved_output_call` | 删除产品续执行及仅服务此路径的场景用例；历史 `brokered.output.apply` 的 approve 在决策前拒绝 `approval.output.path_retired` | 不重放旧批准；历史拒绝/到期回收源码保留，定向回归后置 |
| `sandbox_execution/output_broker.rs`、authority 的旧 family 字段、通用 Docker/路径防护 | 保留 M0 底层输出协议、审计/恢复与历史记录清理；旧输出审批的准备/准入仅保留为 `cfg(test)` 协议夹具；保留文档引擎仍调用的输出存储能力，不整块删除沙箱子系统 | 不是团队产品的备用回写入口；真实恢复边界不因静态盘点宣称已验 |
| 旧 mobile PDF/pages 下载 ID | 沿用 T1 已实现的固定 ID 映射和 Workspace 文件存储；不为 T7 再建兼容实现 | T1 定向结果保留；旧 access 数据库不删除 |

## 最小验收缺项

- T5：固定 SHA 的真实推送、一次租约冲突、一次中断后的只读对账；此前存储及 bundle/篡改分项结果保留，不重复。
- 原 Once 并发消费定向回归，团队容器缺失拒绝及旧回写 approve 拒绝的受影响边界；恢复验证时集中补缺，不新增测试框架。
- 一次最终工作区编译，包含 Cargo.lock 与所有目标的源码接线。当前未运行任何 Cargo 命令；禁止用 `--no-run` 绕过后置要求。

T5 编码提交为 `5503fe54`。T7 本地提交同样注明验证后置；提交号可由 Git 历史核对。M2 出口保持未验收，`release_ready=false`；不推送、合并、部署或启动服务。
