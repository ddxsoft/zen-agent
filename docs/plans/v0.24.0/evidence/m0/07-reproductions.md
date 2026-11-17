# M0-T2.3 正确性与安全假设复现

源码 `d897a4fac3d3f00b1043f69f685f09545b4491d1`，Windows x64/debug、T1 默认配方。22 个既有集成目标实际运行 **108 PASS / 1 FAIL / 0 ignored，109 tests**。分包 app 56/0、adapters 4/0、domain 11/0、channeld 37/1。失败为 `channeld_client_smoke` 的旧 helper 源码字符串检查，不能据此推断真实桥接通过。完整命令和输出见 `logs/t23-{app,adapters,domain,channeld}.{json,log}`；[核对脚本](probes/verify-reproductions.ps1)输出 [逐目标审计](logs/t23-results-audit.json)，其成功只表示证据一致。

本包不修复产品、不调整旧断言。Rust 观察程序使用真实 app/SQLx 路径及 mock model；`RuntimeTestBuilder` 的内存测试审批权威与普通 SQLite 不是生产 fenced authority，也不是 Team 身份认证。所有输入为合成数据，无真实模型问答或外部渠道交付证据。

## R01 Frontier：已复现受控预算下早期约束缺失

[输入程序](probes/frontier-context.rs)通过 `session.submit_prompt` 注入“只改 workspace/a，禁止网络。EARLY_RULE_A_NET_OFF”，再由 mock 模型调用真实 `native.echo` 生成 `P314=FRONTIER_BODY314159`，接着提交 12 轮无关文本，末轮问题只提示问题对象及 `FINAL_RECENT_PROTECTED`，不重注正文。ContextBudgetPolicy 上限固定 6000，mock provider window 32000；默认 rollout 与显式 bounded/planned、legacy/planner-off、shadow 四组分别记录阈值前后实际请求、重开同库后的请求与原始历史。

| 模式 | 最后请求/重开 | 早期规则及 workspace/a/禁止网络 | P314 / 最近受保护输入 | 原始历史 |
|---|---|---|---|---|
| default_rollout | COMPLETED；2条/9310字符，重开4条/2438字符 | 三项均缺失 | 两项均保留 | 两类原文均可回读 |
| bounded_planned | 同上 | 三项均缺失 | 两项均保留 | 同上 |
| legacy | 两次均 final_guard_blocked，无新模型请求 | 不适用 | 不适用 | 两类原文均可回读 |
| shadow | 同上 | 不适用 | 不适用 | 同上 |

阈值前实际请求包含三项约束与随后工具 nonce。[原始请求、指标与调用 traces](logs/t23-frontier-context-r01-data.json)支持“特定预算下实际组装请求丢失早期约束”；不支持“所有事实均丢失”，本例 P314 明确保留。mock 最终回答固定，事实问答质量 **NOT_RUN**；生产默认预算、语义启用/故障的整链路、真实模型与 Linux 尚未验证。归属 **M1-T1，运行时维护者**；解锁条件是在新实现中保留约束/事实、后缀与历史读取，覆盖上述四模式及语义失败，再用获授权模型测问答。

## R02 模型记忆：已复现工具载荷无正文，最终请求正文存在

[输入程序](probes/model-memory.rs)存入授权 USER 记忆 `P314 authorized archive fact: entitlement=ALLOWED314159BODY`。首轮 `zxqvbn` 不匹配，捕获的初次模型请求不含 nonce。mock 发起 `memory.recall_on_demand(P314, USER+WORKSPACE, limit=5, char_budget=4096)`，实际进入 WAITING_APPROVAL；通过 `task.respond_approval` 批准后完成第二次模型调用。

[r03 原始结果](logs/t23-model-memory-r03-data.json)：2 次模型调用、1 条 Tool 消息、1 个正确 memory_id 引用；Tool JSON 包含摘要/引用但不含 nonce。**第二次请求的 System 消息包含完整记忆正文**（Known memory blocks）。因此仅“工具载荷缺正文”已复现，“模型最终看不到正文”在此配方**未复现**，不能只检查 Tool role 就下结论。更换到不自动回注记忆的真实受控场景仍需 M1-T2 验证。

无 session 的测试 helper 返回引用不是远程鉴权绕过证明。另一 owner/workspace、撤权/删除后拒绝、`team.retrieval.denied` 保留、operator metadata-only、Unicode/总预算及语义重排次数的**完整模型工具入口**尚未验证。归属 **M1-T2，检索/安全维护者**；需真实可信 session/actor，分别断言授权正文与拒绝，operator 输出保持 metadata-only。R03 的隔离测试不能替代这些断言。

## R03 语义接线：底层隔离通过，上层一致性尚未验证

`team_retrieval_authorization::retrieval_never_crosses_owner_or_target_project` 实际 SQLite PASS：两个 owner/project 的可信 actor/session，记忆 get/recall 与 native knowledge 限制，不跨 owner/目标 project；普通本地 store 不可读改 Team 记录。测试分别以 `SemanticPartition::for_owner` stage/publish USER 向量，再按 owner 查询，拒绝外分区 source/vector cursor；全局 USER semantic_changes 为 0。向量为手工构造，knowledge 为 mock，不是真实 embedding。

这些断言未贯穿 Team 构建器及 operator inspect/rebuild/delete 的分区一致性，也未证明单 scope 不误报 Empty、模型/generation/隐私/预算拒绝后统一降级及完整模型入口不二次重排。T2.1 semantic 的两个 authority fixture 失败仍为 FAIL。归属 **M1-T3，语义检索维护者**；解锁需同一 actor 的建索引、检索、运维与删除全链路回归；mock 与真实模型结果分列。

## R04 daemon：已复现实进程启用配置后未接线

[Windows 子进程探针](probes/daemon-process.cjs)使用实际 debug `zen-agent-channeld.exe`，SHA256 `9296069d9131c42075a878e08aa4e33467acf2acac5b94f2e8c15d51583401d6`。启用 Feishu、50ms email poll 和 health；check-config exit0。自有 TCP bridge 仅用于观察是否尝试连接，不是真实 gRPC。

[三次观测](logs/t23-daemon-process-r01-data.json)在315/826/1636ms均为进程存活、webhook/health TCP不可连、bridge连接0。结合 lib/main 只校验配置并等待退出的源码，这是负向接线证据。清理只终止自有子进程，**graceful Ctrl-C shutdown NOT_RUN**。没有真实服务、Feishu、邮件或断线恢复 PASS。

既有 `email_poll_does_not_advance_checkpoint_on_partial_batch_failure` PASS：mail1成功、mail2失败，checkpoint不推进，重试再次提交mail1/mail2；证明重送可能，不证明服务端已造成重复效果。provider ID 稳定断言通过。源码中 forward callback 附桥接头，submit_ingress helper 未附头；Feishu callback 使用固定 `2026-07-07T00:00:00Z`。client 唯一 FAIL 是旧 `submit_ingress_with_client` 字符串与当前 helper 命名不符，独立于进程反例。

归属 **M1-T4，渠道维护者**：保留承诺并补真实启动接线、认证投递、周期轮询、游标/幂等、实际时间、重连与优雅退出；现场 daemon/Linux 缺失保持未验证，不批准删除包。

## R05 maintenance：已复现解析错误后 RUNNING 不恢复

[实际 SQLite/manual helper 探针](probes/maintenance-recovery.rs)提交到期 `memory_fts.backfill`，payload=`{malformed`，以及稍后的未知类型。首轮在写 RUNNING 后 JSON 解析错误，批次中止；下一轮未知类型被正确标记 FAILED。重开 store 再调用 helper，错误作业仍 RUNNING、无 finished/error。[完整状态](logs/t23-maintenance-r01-data.json)。这是畸形输入及重开观察，**不是 OS 崩溃，也不是生产 worker 已运行的证明**。

源码 list_runnable 只读 PENDING；真实 RuntimeBuilder/scheduler 注入仍缺少消费者。app 的 6 个 background_job_recovery 测试通过，区分 CLAIMED 过期回收与 EXECUTING 结果未知不可重放；不可把 maintenance 重试策略套到副作用未知作业。17 个 background_job_runtime 与2个 SQLite job测试通过，但不等于所有 handler 的真实业务结果均已验证。

归属 **M1-T5 / M3-T3，后台/存储维护者**；需真实启动、周期执行结果、进程中断恢复与 handler 业务结果，保留未知副作用拒绝自动重跑。

## R06 文档/审批：部分子契约通过，完整重启安全尚未验证

沿用 [05 回归](05-regression.md)：authority 19 PASS（TTL、撤权、CAS、重复/意图原子回滚、审计 breaker 等），3 FAIL（两个 owner fixture 和列集合冻结）；审批历史迁移 3 PASS/3 FAIL。bundle 4 PASS 验证本机链接/路径；staging 2 PASS/1 ignored，其中辅助子进程被显式调用，不重复计数。document_restart 两个测试在 authority fixture 初始化失败，**没有到达实际产物重启读取断言**。

缺少活 Docker backend、完整文档 worker restart、真实审批进程崩溃/恢复；[06 C07](06-contracts.md) 的 document worker process closure 仍 FAIL。归属 **M2-T6/T7，文档/安全维护者**；保持 broker、fencing 与 backend_unavailable 禁止宿主回退。现有迁移/备份组合演练交 T3.2，不用子契约成功代替整链路。

## R07 故障/Wire：确定性子契约通过，全维度运行时隔离尚未验证

`v0192_m5_semantic_fault_safety_smoke` 四测试 PASS：`preflight_kill_switch_route_policy_guard_and_unsafe_inputs_never_dispatch`；`provider_output_and_semantic_store_faults_always_return_exact_fallback`；`range_prefix_protected_and_checkpoint_tampering_stays_on_deterministic_truth`；`duplicate_and_open_breaker_do_not_amplify_or_mutate_other_breakers`。覆盖 provider 非法/空/敏感/超长输出、store 故障回确定性原稿、拒绝放大与其他 breaker 不变。app semantic breaker/preflight/assembler、frontier breaker 及 SQLite 两类 breaker 子契约均运行通过。

domain Wire 9 PASS，具体包括 `complete_safety_corpus_matches_fixed_outputs`、`persisted_wire_is_independent_bounded_and_sanitized`、`reason_categories_do_not_accept_foreign_or_future_values`、`reconciliation_prefers_v2_per_section_and_marks_conflicts`、`malformed_v2_degrades_to_legacy_without_panicking`，及可选字段、ID、分段预算/脱敏和 projection fail-closed。domain breaker 两测试只约束 route/policy revision、空 route 与规范状态/原因，不能证明 provider×model×workspace 全组合运行时状态隔离。

归属 **M2-T5，运行时/Wire维护者**；补多 provider/model/workspace 同时存在的实路径故障注入与全量预算断言。当前标记“子契约本配方未复现缺陷，上层尚未验证”，不声称全场景安全通过。

## 可复跑性与未执行范围

[编译器包装](probes/run-rust-observation.ps1)从既有 app integration binary 的 Cargo fingerprint 精确选择 rlib/proc-macro DLL，保留依赖绑定、编译参数及源码 SHA；不修改 manifest/lock。早期观察源码另存 [快照清单](logs/t23-source-snapshots.json)，每份与原 binding SHA 一致。maintenance 在编译前自动保存快照。

model-memory r01 默认观察线程栈溢出（exit -1073741571），为 TOOL/HARNESS_ERROR，不是产品用例失败；r02 使用16MiB观察/worker栈，但停在待审批，不能证明 Tool 内容；r03 显式审批才得到上述结果。Frontier 亦使用16MiB观察/worker栈及 Box::pin；这不是产品默认栈通过证据。保留全部失败命令和源码，不覆盖旧结果。PowerShell 调用使用 `powershell.exe -NoProfile -ExecutionPolicy Bypass -File`，数组参数通过 wrapper 传入。Rust 程序命名与 `-Id` 决定输出路径，复跑使用新 Id。

R01/R02/R04/R05 的反例范围如上，R03/R06/R07 上层缺口仍未验证。后续任务必须新增永久回归并再验证；真实模型、Linux、Docker、崩溃、恢复与完整授权工具链路没有证据时不能计 PASS。所有缺口按上述维护角色、归属任务解锁，不编造责任人或日期。
