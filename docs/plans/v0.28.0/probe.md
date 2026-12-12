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

### 补测 · 实机测试驱动

基线 `f24083c5`，Windows 主工作区，包含 v0.27.3。`cargo test -p zen-agent-service --features test-support --test v0200_m6_product_approval_live -- --list` 重现 `101`。两处测试把完整服务启动 future 交给 `tokio::spawn`，编译器无法为跨线程任务证明所需的 `Send` 和 `ToSocketAddrsPriv` 约束。夹具改用测试线程的 `LocalSet` 驱动同一个服务入口与 gRPC 客户端。

重跑 `--list` 退出 `0`，发现 4 项。默认测试退出 `0`，3 项通过、1 项忽略。显式运行 `mcp_stdio_docker_product_live -- --ignored --exact --nocapture` 进入用例，因 `product_env_zen_agent_m6_image_missing` 退出 `101`。本机 Docker 28.0.4 有历史名称的本地镜像，Zen Agent 镜像列表无仓库 digest，M6 镜像和受保护 Docker 身份材料均未配置。退役的结构化写回精确选择器仍不在发现列表。P0-1 保持 **BLOCKED**，进程派发计数无实测结果。

## P0-2 受保护的本地操作员确认

基线为 `2c90eef3`，包含 v0.27.3。在 Windows 上状态为 **BLOCKED**。

`cargo test -p zen-agent-service --features test-support --test v0200_m6_ingress_transport_contract` 首次退出 `101`，1 项通过、1 项失败。提交处理器拆分后，原测试没有读取 `grpc/mappers/ingress.rs`。测试改为直接读取提交、审批、监听器和映射器的实际文件，重跑退出 `0`，2 项通过。

核对现有服务源代码和协议。回环监听器与对端套接字由服务端判断，可提供 `LocalInteractive` 分类。没有绑定操作员、动作、session、workspace、TTL、revision 和 epoch 的受保护验证方，现有审批 RPC 只处理普通审批。源码搜索 `grant_shell_trust|revoke_shell_trust|ConfirmTrust|[Ww]eb[Aa]uthn|UserConsentVerifier` 在服务、CLI、TUI 和协议目录无匹配，退出 `1`。

真实 CLI/TUI 确认、取消、跨进程伪造和重放均缺少可运行的正向验证通道，信任新增计数及确认凭据隔离无实机结果。进程门槛要求该证据，保持进程信任关闭。

### 补测 · Windows 平台验证器可用性

基线 `b86ca856`，Windows 主工作区，包含 v0.27.3。Windows PowerShell 通过 WinRT 调用 `UserConsentVerifier.CheckAvailabilityAsync()`，返回 `Available`，退出 `0`。PowerShell 通过 `webauthn.dll` 调用 `WebAuthNIsUserVerifyingPlatformAuthenticatorAvailable`，返回 `HRESULT 0x00000000`、`available=True`，退出 `0`。两次调用仅查询可用性。

Windows 桌面的 consent API 可显示请求消息，并向调用进程返回验证结果枚举。若采用该 API，服务需要位于受信任的验证边界内，才能将结果绑定到本次挑战。当前服务未持有这一验证入口。[Microsoft 桌面 consent API](https://learn.microsoft.com/en-us/windows/win32/api/userconsentverifierinterop/nf-userconsentverifierinterop-iuserconsentverifierinterop-requestverificationforwindowasync)

WebAuthn 有独立的断言 API。当前产品尚未实施操作员公钥登记、服务端断言验证或受保护的授权范围展示。本次未注册凭据或调用确认。P0-2 保持 **BLOCKED**，仍需从真实 CLI/TUI 获得与身份、动作、会话、工作区、TTL、revision、epoch 绑定的结果，并验证取消和重放。[Microsoft 平台可用性 API](https://learn.microsoft.com/en-us/windows/win32/api/webauthn/nf-webauthn-webauthnisuserverifyingplatformauthenticatoravailable) · [Microsoft WebAuthn 断言 API](https://learn.microsoft.com/en-us/windows/win32/api/webauthn/nf-webauthn-webauthnauthenticatorgetassertion)

## P0-3 文件 grant 签发、复用与降级

基线为 `52b4c485`，包含 v0.27.3。人工 Session 路径 **PASS**。工作区信任探针 **BLOCKED**。

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity workspace_session` | 101 → 0 | Windows 夹具的路径分隔符触发规范校验，5 项失败。夹具使用规范路径后，5 项通过，包括 Session 签发、复用、撤销与过期。 |
| `cargo test -p zen-agent-app --test tool_approval_runtime_smoke` | 0 | 42 项通过，包括写入、编辑、补丁、跨会话、ACP、调度、敏感路径和越界回归。 |
| `cargo test -p zen-agent-app --features test-support --test v0280_workspace_trust_probe --test v0200_m6_ingress_origin_policy` | 101 → 0 | 历史 fixture 补齐当前个人数据库的 owner 迁移准备后，来源回归 5 项通过，真实 SQLite 审计故障探针 1 项通过。 |

审计故障探针使用实际运行时与单独的 fenced SQLite。首次人工 Session 签发注入 `APPROVED` 审计写入失败，grant 计数为 0，文件不存在。撤除注入后同一请求签发成功。以同一数据库重启，原 session ID 可读。复用时注入 `CONSUMED` 审计写入失败，请求保持 `PENDING`、grant `use_count=0`、第二个文件不存在。

当前提交入口仅依据监听器与对端是否回环，把普通回环客户端和本地交互客户端归为同一个来源。文件审批准入还会从持久化会话限制重建 `TrustedIngressContext`，未保留能证明本次本地交互的服务端凭据。ACP、频道、调度及远程来源已有独立限制。普通脚本与 CLI/TUI 在同一回环接口上的交互区分仍没有实证。按计划阈值，自动签发和复用不得启用。自动 grant ID、配置降级后的旧 grant 拒绝与重授新 ID 未验证。

### 补测 · 真实 gRPC 调用来源

基线 `856b4729`，Windows 主工作区，包含 v0.27.3。`cargo test -p zen-agent-service --features test-support --test v0280_workspace_ingress_probe --test v0200_m6_ingress_transport_contract` 最终退出 `0`，新 gRPC 探针 1 项和传输回归 2 项通过。初次运行因配置缺少 `bind_address` 退出 `101`，补齐后默认测试线程出现 `STATUS_STACK_OVERFLOW`。用 `RUST_MIN_STACK=16777216` 复核通过后，给测试本身分配独立 16 MiB 线程栈，最终运行无需该环境变量。

真实回环服务使用临时工作区与 fenced SQLite。正式客户端首次写入停在 `WAITING_APPROVAL`，人工批准 Session 后落盘。随后用新的原始 gRPC 连接提交同一会话的第二个写入，请求未携带交互能力、CLI 状态或本地确认凭据，仍通过现有人工 grant 完成。SQLite 只存在一条 grant，`use_count=1`，原会话的 `REQUESTED`、`APPROVED`、`CONSUMED` 各两条。用同一原始客户端提交另一会话的写入仍为 `WAITING_APPROVAL`，文件未落盘。

该实测证实普通回环客户端可在原会话复用人工授权。当前路径仍缺少独立的本次交互证明，P0-3 的自动授权部分保持 **BLOCKED**。

## P0-4 撤销、自动批准和执行领取

基线为 `15b12305`，包含 v0.27.3。状态 **BLOCKED**。

- `cargo test -p zen-agent-adapters --test v0200_m4_sqlite_activation_fence` 退出 `0`，3 项通过，覆盖审计断路器与 STARTING 提交竞态。
- `cargo test -p zen-agent-adapters --test v0200_m6_atomic_scope_admission` 退出 `0`，11 项通过，覆盖现有人工 grant 撤销后的准入、并发领取、执行意图审计失败回滚。
- `cargo test -p zen-agent-app --lib sandbox_execution::tests::one_shot` 首次退出 `101`。旧检索单测 fixture 缺少当前 `AdmittedWebInput.search_route`，补齐为 `None` 后重跑退出 `0`，20 项通过。包括并发重复启动仅一次激活、重建协调器后重复意图零激活。

P0-1/P0-2 未能提供合格描述符和确认授权。现有 `begin_execution_intent` 使用 `BEGIN IMMEDIATE` 核对原有审批授权，但其事务未承载信任绑定，时间仍来自命令输入。缺少可用的自动批准与信任撤销路径，未验证真实自动派发的 `0/0/1`、锁等待中的到期、旧 revision/epoch 或 20 轮同信任竞态。

## P0-5 真实进程自动审批续跑

基线为 `f67da2c3`，包含 v0.27.3。状态 **BLOCKED**。

- `cargo test -p zen-agent-app --test v0200_m6_scoped_approval_handoff` 首次退出 `101`，3 项通过、1 项失败。旧断言未跟上现有 ACP 仅限非 Docker `OpaqueShell` + `ApproveOnce` 的分支。按现有实现补测该分支及仍限本地交互的复用规则，重跑退出 `0`，4 项通过。
- `cargo test -p zen-agent-service --test approval_continuation_deadline` 退出 `0`，4 项通过，涵盖客户端超时后服务继续处理、失败可见以及正常连接终态。

结构化进程缺少 P0-1 实机夹具与 P0-4 受信任领取路径。真实 Pending → 自动 Approved(Once) → 执行意图 → 终态的请求 ID、执行 ID、摘要、审计和派发次数均无实测结果。上述回归验证现有续跑行为。

## P0-6 同会话重授和 G0 评审

基线为 `93e226f2`，包含 v0.27.3。信任重授探针状态 **BLOCKED**。

`cargo test -p zen-agent-adapters --test policy_tool_approval_atomicity revoked_workspace_session_grant_requires_new_approval` 退出 `0`，1 项通过。运行真实 SQLite 的人工文件 Session 对照。撤销后原 grant 无法授权，同会话后续请求保持 `PENDING`。再次人工批准生成不同 grant ID，原记录保持 `REVOKED`，保留一条 `GRANT_REVOKED` 审计，新记录为 `ACTIVE`。

受保护的确认及自动进程领取在 P0-2/P0-4 阻塞，当前权威库没有进程信任生命周期记录。无法验证同一信任 ID 的幂等性、一个有效记录的并发唯一性、旧 revision/epoch 的过期转换及 proof 重放不延长 TTL。人工 Session 对照不替代这些实证。

### G0 决定

| 能力 | 状态 | 依据 | 已放行平台及生产契约 |
| --- | --- | --- | --- |
| `workspace_write` | **BLOCKED** | P0-3 的本次交互来源边界未证实，自动来源、降级和重新签发未验证。 | 无。采用现有人工 Session grant。 |
| `structured_process` | **BLOCKED** | P0-1、P0-2、P0-4、P0-5、P0-6 均缺少所需实证。 | 无，Windows 未通过实机门槛，其他平台未验证。生产契约为空。 |

两条自动审批路径保持关闭。任务 7–14 的产品实现和任务 15 的新增信任投影受 G0 阻塞。保留既有审批与只读诊断的回归验证，按任务 16 记录发行决定。
