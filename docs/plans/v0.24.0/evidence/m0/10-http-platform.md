# M0-T3.3 入口、身份、客户端与平台边界

源码 `0b128481c4ddaf8cd65c5b724af130c0e919b4df`，Windows x64/debug。用户后续确认无发布/历史兼容义务，数据/配套客户端以 `5c72a0ec` 起步，保留新写入及未知效果拒绝重放的回退决定已完成，见[09](09-migrations.md)与[12](12-new-project-recovery.md)。当前入口的鉴权/资源语义仍保留，不因新项目扩大权限。下列模式/注册为源码事实，测试成功的范围另列，不把mock容器算真实Docker。

## 实际装配与资源语义

```mermaid
flowchart TD
  S[service serve] --> M{auth.mode}
  M -->|local_dev_single_user + mobile_http| P[PreparedMobile + 独立access库]
  P --> H[zen_agent_http router / OIDC owner]
  M -->|team_enforced + Feishu login| T[team_auth router / Team user actor]
  T --> W[team_sessions / management / workspace_files / team_web]
  T --> L[GET auth/feishu/callback 登录]
  C[channeld POST webhook/feishu 事件] --> B[gRPC ForwardFeishuCallback + bridge secret]
  B --> G[TeamGrpcLayer]
  O[旧 http.rs 测试监听器] --> A[channels/feishu/adapter/callback]
```

依据 `mobile.rs::PreparedMobile::load/prepare_access_store` 的Team提前返回None，`grpc.rs:1313` 的if/else-if装配；Team有Feishu login才启动该HTTP listener。当前不会同时注册两套同名路由；仅同名不能推导运行时冲突。旧http.rs无生产启动调用，仍有 `feishu_callback_http_smoke` 测试消费者；不是Team生产HTTP总代表。

| 入口 ID / 模式 | 身份与资源、URL/RPC | 拒绝与兼容决策 / 归属 |
|---|---|---|
| H01 个人Mobile | OIDC issuer/audience/sub + enabled instance构成OwnerKey；`/api/v1/me`、sessions/messages/turns/events、tool calls/results、artifacts、outputs，access库保存绑定/幂等/执行未知状态；共享同一runtime/MCP执行门 | 保留OIDC与owner校验，不能接收Team bearer或猜user映射；个人路径不被Team共存改造隐式撤回。M3-T5需当前及批准旧Mobile客户端矩阵 |
| H02 Team HTTP | 不透明hash token→已验证Team user/ActorContext；`/api/v1/sessions`是用户所有会话、project maintainer审批等；`/api/v1/workspaces`及files/session/artifact操作由WorkspaceService约束；管理RBAC/审计、`/team/`静态前端 | loopback+TLS反代，Host/Origin严格校验，body限制与默认拒绝；Team token过期/撤销/disabled拒绝；同路径与Mobile返回字段/资源身份不同，不能无协议映射混用 |
| H03 Team gRPC | TeamGrpcLayer先检Host/authority、禁止Origin/query；Health/StartDeviceLogin/PollDeviceLogin公开；WHO/REVOKE与已迁移scoped RPC验证token/actor；SubmitPrompt/RespondApproval还需data_ready | 未迁移方法PermissionDenied `team.migration_required` 保留；不能以旧RPC重新可调用为兼容成功；数据gate不ready继续拒绝。M3-T5/M2-T7先等身份与替代覆盖 |
| H04 Feishu登录 | Team `/auth/device/*`、GET `/auth/feishu/callback`；单次绑定、cookie Secure、CSRF/state、app/tenant identity | 这不是IM事件Webhook，必须精确redirect/Host，不能以同属Feishu就直接替换旧callback。部署按08 S02/S03 |
| H05 channeld事件/卡片 | POST `/webhook/feishu`→gRPC `ChannelControl/ForwardFeishuCallback`，唯一 `x-zen-channel-bridge` secret与签名/验证；email submit_ingress helper尚缺一致桥接身份 | R04实进程未接线；M1-T4先补真实循环、身份传递与shutdown。Team bridge只为指定方法开放，不能给所有旧RPC共用绕过；公网仅在需要IM事件时开放 |
| H06 旧监听helper | http.rs `/channels/feishu/:adapter_id/callback`，256KiB body上限、验证/挑战/adapter语义；仅测试调用 | 路径、注册、响应与H04/H05不同，不能直接认定可替代。M2-T7先把helper测试中的拒绝/挑战保护迁到可信H05，再处置测试消费者；本次不批准删除 |
| H07 Team保留产物 | `/api/v1/team/:kind/:id`、document_exports PDF/pages；access旧资源新增user_id，旧NULL不可访问 | 有效legacy OIDC也不能访问Team资源；仅所属Team用户可读，其他成员/admin不得仅凭角色越owner读产物；恢复后token撤销仍有效。无已发布旧客户端窗口；未来首次发布另定 |

共享router、runtime/access数据库合并、个人/Team模式共存是三个独立候选决策：**本轮保留隔离**。现无性能/事务收益或客户端迁移证据支持任一合并；M3-T5按风险/收益单独提议，身份资源映射、回退和旧客户端验证先于切换。版本窗未明确时不得用删除旧路径替代决定。

## 拒绝覆盖与实际测试

| 安全场景 | 现有证据及范围 |
|---|---|
| 缺失/假/过期/撤销Team token、disabled user | T2.1 `team_auth::grpc_server_authenticates_all_descriptor_entries` PASS；具体SQL把expires_at设0或revoked_at设1，再WhoAmI返回Unauthenticated；HTTP登录路由default-deny测试PASS。不是线上IdP证据 |
| 跨用户session、project maintainer scope、分页 | 本次 `team_sessions_overview_and_pending_approvals_enforce_ownership_and_maintainer_scope`、`team_sessions_maximum_page_keeps_cursor_until_the_last_session` PASS；端到端prompt/approval/artifact保存PASS，底层为测试authority/mock模型 |
| workspace所有权、鉴权、版本与共享prepare重试 | 本次workspace_files两个目标测试PASS；Windows明确使用FakeContainer，无活Docker。错误用户/缺身份拒绝与版本语义只在该fixture范围成立 |
| 旧OIDC试读Team资源/未知RPC | T2.1 `retained_http_requires_team_identity_even_for_valid_legacy_oidc` PASS：OIDC先被验证有效，再访问Team资源401，其他Team用户/admin404、所属用户200；未迁移RPC保留team.migration_required |
| 错OIDC audience/issuer/签名/type/过期，错误/禁用instance owner | 独立 `mobile_identity` 结果补充见下方身份记录；不是mobile_http_smoke整进程成功 |
| 错Feishu tenant/app/redirect与超限/错误响应 | `feishu_identity` 用web-test-fixture本地协议伪服务；仅验证解析/边界，无真实飞书身份调用 |
| bridge凭据缺失/错误 | TeamGrpcLayer唯一header检查与secret验证；T2.1鉴权测试通过。T2.2超大payload测试先因bridge_not_configured失败，未达到payload断言，不计该断言覆盖 |

本次 [t33-service](logs/t33-service.json) exit0/40.857s，Team governance2、sessions3、workspace_files2，合计 **7 PASS/0 FAIL**。governance包括静态审计filter/脱敏stream以及CLI导出路径全局渲染选项。T2.1 team_auth5 PASS沿用同产品源码；mobile_http_smoke1 PASS/3 FAIL在Windows外部kill缺失处终止（05），完整serve/shutdown仍未通过。T3.2 mobile_output_restart1 PASS为SQLite恢复；mobile_restart_smoke零发现是NOT_RUN，不能从exit0推出Unix重启已覆盖。

前端使用明确绝对Node v24.22.1执行：`node --check bins/zen-agent-service/assets/team/app.js`，[t33-web-syntax](logs/t33-web-syntax.json) exit0/0.095s；`node --test bins/zen-agent-service/tests/team_web_behavior.test.cjs`，[t33-web-behavior](logs/t33-web-behavior.json) exit0/0.386s，**10 PASS/0 FAIL/0 skipped**。覆盖artifact编辑草稿保留、分页、POST pending时轮询、超时重试turn ID、临时读取失败重试、accepted conflict区分与离开页面后不刷新旧视图；是Node DOM/网络fixture行为，不是浏览器/反代/真实模型验收。

身份追加记录：初次默认配方`t33-identity`编译exit101，Feishu `for_fixture` 由 `web-test-fixture` feature门控，E0599；该批未运行任一身份测试，不能当安全功能FAIL或PASS。随后OIDC以默认配方、Feishu以明确测试feature顺序独立执行；最终结果以各同名JSON/完整日志及本包审计为准。

最终 [t33-mobile-identity](logs/t33-mobile-identity.json) exit0/10.414s，5 PASS；[t33-feishu-identity-fixture](logs/t33-feishu-identity-fixture.json) exit0/91.416s，1 PASS（协议fixture覆盖ok/tenant/app/redirect/error/oversize）。本批5个Rust目标共 **13 PASS**，另Node10 PASS；[审计](logs/t33-results-audit.json)核对发现数量及初次编译失败保留情况，不覆盖T2.1/T2.2的其他失败。

## 五处16MiB配置与M3实验矩阵

| 栈路径 / 真实源码 | Windows debug当前证据 | Windows release / Linux debug / Linux release | M3-T6独立验收与回退 |
|---|---|---|---|
| service main.rs:65，zen-agent-service线程 | T1 help真实进程通过；Mobile真实启动场景在stop因kill缺失失败；完整优雅shutdown未通过 | 三组均NOT_RUN；Linux现场依赖BLOCKED | 独立临时源码副本、当前配置与默认栈A/B，各profile编译、首次/已有库serve+ready+shutdown、配置错误；失败保留此配置 |
| CLI entry.rs:123，zen-cli-parser | T1真实root/nested help每组30测量+5预热全部成功，保留16MiB | 三组NOT_RUN | 全help树、最长合法嵌套命令/长输入、未知参数与配置错误，默认栈对照；返回码/输出一致才切换 |
| CLI entry.rs:132，zen-cli-completions | T1 powershell completion 30测量+5预热成功 | 三组NOT_RUN | 各支持shell真实补全生成、输出完整性与内存/栈对照，失败保留线程栈 |
| CLI entry.rs:46，zen-cli-runtime | helper/runtime架构与若干tool loop集成测试有基线，但它们不替代CLI实进程；完整运行场景NOT_RUN | 三组NOT_RUN | 实际命令进入runtime、mock和受控typed backend工具循环、取消/退出/坏配置，不能用测试harness线程代替 |
| CLI entry.rs:50，Tokio thread_stack_size | 配置存在；T1 CLI仅help/completion不启动该路径；没有默认worker栈压力通过证据 | 三组NOT_RUN | 所有受支持OS/profile的并发任务、tool循环、深future、故障/取消下worker验证；单独改此处对照，其余四处保持 |

每格实验均记录commit/补丁、编译profile/features、线程/worker真实栈配置、命令、退出/overflow/输出、峰值内存及足够重复样本，配置错误不得只检查进程存活。逐处改动与保留组合均验证，禁止一次删除五处后从help成功推断全部安全。M0不修改这些配置、不新建worktree。T2.3观察程序默认线程曾栈溢出，但不是上述产品五路径的测量，不能用来证明产品必需或不需16MiB。

负责角色：HTTP/客户端维护者负责H01–H07、M3-T5；平台/运行时维护者负责M3-T6；部署/安全负责Linux+Docker+TLS/Feishu现场、身份恢复与拒绝。当前基线/无历史窗口已由用户确认；正式部署人员在部署前指派，平台与能力未验证项仍约束相应后续任务。
