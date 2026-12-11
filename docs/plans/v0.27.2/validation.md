# v0.27.2 验证记录

## T0 基线（2026-12-11）

功能基线为 `7486b954`。主工作区从 `fa2dbe11f0e855f5e72cff3dcb50e82eca8f6587` 开始执行，与功能基线之间只有 Personal 审批信任模式设计文档提交。Cargo 1.91.1，`Cargo.lock` SHA-256 为 `15d6814f4fcf8e7cc6518d268bab2b707a822f762471229f0e75b82b3657b25d`。

```powershell
$env:RUSTONIG_STATIC_LIBONIG = '1'
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
cargo test --locked -p zen-agent-app --features web-test-fixture --test p1_web_multi_query --test p1_web_extract_focus --test p1_web_research_grant --test v0221_web_paging
cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --test v0221_retrieval_product --test p1_web_research_grant_surfaces --no-fail-fast
```

| 测试 | 结果 | 本地日志 |
| --- | --- | --- |
| 应用多查询、按问题提取、研究授权及分页 | 41 通过，依次为 11、4、14、12 | `target/v0272-t0-app.log` |
| Personal gRPC、Team HTTP 授权入口和检索产品路径 | 15 通过；使用普通 Windows 用户环境，测试进程的 `TEMP` 和 `TMP` 指向工作区内的 `target/v0272-fixtures` | `target/v0272-t0-service-host.log` |
| Team 无飞书启动和配对 | 在 `/health/ready` 等待就绪超时，复现 v0.27.1 记录 | `target/v0272-t0-team-ready.log` |
| `deliver_save_and_publish_preserve_fixed_bytes` | 普通 Windows 用户环境设置 `RUST_MIN_STACK=16777216` 后停在 `team.execution.denied`，复现 v0.27.1 记录 | `target/v0272-t0-team-files-host.log` |

受限测试环境的默认临时路径带有 `#`，会被 SQLite 启动路径检查拒绝。改用普通临时路径后，Personal 测试还需系统保护的本地凭据存储，服务测试在普通用户环境复跑通过。

检索测试使用脚本模型和本机模拟供应商。生产验收以 Tavily 搜索、提取及既有逐次审批为准。认证入口缺少 v0.27.1 授权创建所需的服务端人工确认，持久缓存以夹具覆盖为限。基线没有真实供应商流量及费用。

## T1 研究任务编排

`v0272_research_run` 通过 6 项。覆盖：档案开关关闭时在模型调用和派发前拒绝、显式技能选择进入普通审批且批准前供应商请求为 0、批准后续跑保留同一任务与已用模型步骤、并发额度争抢不超发、已提交分项不能重放、满额度仍可零成本续页、重启恢复保留已花単位并释放排队分项，以及两条恢复边界：存活运行的预留不被另一个运行时清零、过期运行的分项被回收且迟到提交被时限拒绝。技能来源判定同时使用有效挂载的包来源及正文摘要。既有 `v024_m2_t6_approval_continuation_recovery` 通过 3 项。日志见 `target/v0272-t1-runtime.log`；后者在前一轮编译中通过。

未覆盖：伪造技能名的负例、超额调用“零外网请求”的集成级断言、研究任务复用既有 grant 的负例，见文末[未覆盖与已知缺口](#未覆盖与已知缺口)。

## T2 证据账本

`v0272_research_evidence` 通过 3 项，覆盖夹具级引用字节范围、UTF-8 边界、双来源冲突，以及实际流式报告修订：分别批准搜索与提取、批准前供应商请求为 0、未核验草稿与思考内容不外发、一次禁用工具的修订后交付引用。既有 `v0221_retrieval_guard`、`v0221_retrieval_audit`、`v0272_research_run` 共通过 17 项。日志见 `target/v0272-t2-stream.log` 和 `target/v0272-t2-runtime.log`。

未覆盖：篡改已存引用、缓存页登记、搜索摘要冒充正文、过期证据和内容变化这几类负例；`index_research_evidence` 的冲突分支只在夹具级用例里经过。见文末[未覆盖与已知缺口](#未覆盖与已知缺口)。

## T3 研究场景回放

在普通 Windows 用户环境运行 `scripts/run-v0.27.2-research-eval.ps1 -Mode Replay -OutputDir target/v0272-research-replay-full`。16 个开发题和 8 个留出题各执行普通检索与研究技能，共完成 48 次 Personal gRPC 测试。回放使用脚本模型和本机 Tavily 夹具。首轮普通检索触发模型默认上下文保护，两组显式使用相同的 131,072 单位窗口后全数通过。

| 分组 | 完成 | Recall@10 | 必答事实覆盖 | 出处通过率 | 保守 credit 合计 | 服务 p95 |
| --- | --- | --- | --- | --- | --- | --- |
| 普通检索 | 24/24 | 100% | 76.1% | 未计 | 46 | 127 ms |
| 研究技能 | 24/24 | 100% | 97.7% | 100% | 70 | 202 ms |
| 研究技能中文组 | 12/12 | 100% | 95.5% | 100% | 35 | 179 ms |

研究组 2 个无证据场景零误报。样本和计费细节在 `target/v0272-research-replay-full/{manifest.json,cases.jsonl,summary.json}`。两个候选使用同一批经改写的公开资料夹具，召回、事实覆盖及延迟可用于复现回归，人工事实支持率和真实供应商价格、延迟均未知。

`-Mode Live` 缺少明确付费开关及正数上限时返回 `BLOCKED`，已确认退出码 2 和供应商请求数 0，产物在 `target/v0272-research-live-blocked`。真实候选的模型、账号许可和评测总预算接线尚未验证。

## T4 搜索供应商路由

Brave 候选使用仅允许本机环回的测试适配器。3 项适配器用例验证 POST 形状、独立凭据、简体与繁体语言、参数预检、响应上限、错误脱敏和无重定向。原 Tavily 搜索 13 项通过。日志见 `target/v0272-t4-adapters.log`。

3 项应用路由用例验证默认关闭、显式不兼容请求零派发、Tavily 凭据未就绪时经一次普通审批切换到 Brave、后续提取仍走 Tavily、批量部分失败零自动重发，以及凭据版本变更阻止旧审批。Brave 使用本地预算和独立的派发计数。既有 Tavily 审批摘要、用量上限及并发用例共 23 项通过。日志见 `target/v0272-t4-confirm.log` 和 `target/v0272-t4-routing-build.log`。

Brave 真实资格为 `BLOCKED`。生产配置含 Brave 时返回 `web.provider_qualification_required`。现行服务条款限制持久留存及 AI 评测，尚未取得覆盖工具结果记录、转交模型与评测用途的账号条款。[Brave Search API 服务条款](https://api-dashboard.search.brave.com/documentation/resources/terms-of-service)

## T5 双端产品与权限边界

Team 使用与 Personal 回放相同的 `ZH01` 问题，走实际 Team HTTP 路由、配对账号、项目成员权限、SQLite 审批与会话记录。以本机会话容器替身、脚本模型和 Tavily 夹具运行。先提交提示再单独发起两次审批，搜索批量提交两项，随后执行按问题提取，供应商调用与费用台账均为 3。会话详情和 SSE 均交付带摘要的报告。

同项目下第二个已认证账号无法访问原会话或 SSE。在该账号自己的会话提交含原 `evidence_id` 和精确引文的草稿时，任务以 `research.citation_invalid` 结束，模型草稿未进入 `AssistantDelta` 或 `AssistantTurnCompleted`。原账号待审批任务取消后返回审批冲突，再批准未产生派发。另有流式草稿修订与供应商凭据版本变更两类应用回归。Team 无飞书启动及旧文件测试的结果见 T0。

Personal 走 gRPC 提交与恢复审批，从服务端会话 transcript 读取最终报告。`ZH01` 另走 gRPC 会话事件流核对报告与 transcript 一致。Team 试点入口为会话 HTTP API，页面技能选择界面未纳入本期实现。两个入口的配置、取消和回退步骤见[操作指南](../../operations/2026-10-10-zen-agent-v0.22.1-web-and-knowledge-guide.md)。

服务回归日志 `target/v0272-t6-product.log`。既有产品与授权测试 15 项，研究产品专项 1 项，研究评分契约 1 项，均通过。最终回放单独执行，见 T6。

## T6 客观出口与后续决策

```powershell
cargo test --locked -p zen-agent-app --features web-test-fixture --test v0272_research_run --test v0272_research_evidence --test v0272_search_routing
cargo test --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --test v0272_web_research_product --test v0272_research_eval --test v0221_retrieval_product --test p1_web_research_grant_surfaces
./scripts/run-v0.27.2-research-eval.ps1 -Mode Replay -OutputDir target/v0272-research-replay-final
cargo check --locked -p zen-agent-service --no-default-features --features edition-personal,edition-team --bin zen-agent-service
git -c core.safecrlf=false diff --check
```

应用定向回归通过 11 项，日志为 `target/v0272-t6-app.log`。适配器定向回归通过 16 项，日志为 `target/v0272-t6-adapters.log`。最终回放 48/48 完成，研究报告 50/50 处引用有可核对的出处，无跨任务引用或无证据误报。回放门槛除会话 credit ≤8、模型步数 ≤10 外，还逐案检查研究预算的可观察计数：派发单位 ≤8、搜索轮次 ≤2、提取批次 ≤2、续页 ≤4。本轮 24 例研究组全部完成，最大值分别为 3 个单位、1 轮、1 个提取批次、2 次续页。研究账本自身的预留余额由 T1 的存储层用例覆盖，不在回放门槛内。预算争抢、取消后的迟到审批和草稿发布分别使用 T1、T2、T5 的独立反例验证。

Personal 与 Team 的生产配置通过 `cargo check`，日志为 `target/v0272-t6-production-check.log`。已跟踪变更和新增文本通过空白检查。

| 分组 | 完成 | Recall@10 | 必答事实覆盖 | 本地保守 credit 合计 | 服务 p95 | 模拟审批 p95 |
| --- | --- | --- | --- | --- | --- | --- |
| 普通检索 | 24/24 | 100% | 76.1% | 46 | 176 ms | 10 ms |
| 研究技能 | 24/24 | 100% | 97.7% | 70 | 232 ms | 14 ms |
| 研究技能中文组 | 12/12 | 100% | 95.5% | 35 | 172 ms | 13 ms |

研究组的脚本模型冲突召回率为 100%。两组均为确定性夹具回归，模拟审批耗时与人工等待分别解释。最终回放产物为 `target/v0272-research-replay-final/{manifest.json,cases.jsonl,summary.json}`，运行日志为 `target/v0272-t6-replay.log`。清单同时记录 HEAD、回放时的工作区、配置及数据集 SHA-256。

| 资格项 | 当前结果 |
| --- | --- |
| Tavily 研究技能产品路径 | Personal gRPC 与 Team 项目会话 HTTP 的离线契约通过，可进入人工试点。研究开关默认关闭。 |
| 真实匹配评测 | `BLOCKED`。`Live` 当前仅执行阻断预检。真实模式尚需锁定模型和资料窗口、配置全运行费用上限、落实账号许可与人工评分，再接通付费执行。即使传入付费开关与正数上限，本轮也以退出码 2 拒绝，供应商请求数为 0。 |
| Brave 正式启用 | `BLOCKED`。离线路由验证完成，生产仍使用 Tavily。需有覆盖工具记录、模型输入与评测的账号许可及真实语言组对照。 |
| 服务端 `web.research` | 延后立项。等真实对照给出质量结果及可量化的编排缺口。 |
| v0.27.3 子代理研究 | 留待独立立项。在加入研究流程前，先验收 C2 的真实服务、共享额度和证据归属。 |

## 未覆盖与已知缺口

本节列出本轮没有验证、但容易被上文汇总掩盖的项目。它们不改变已有通过的结论，也不能被读成已验证。

- **审批负例的集成级断言**：没有用例证明“超额调用零外网请求”“伪造技能名被拒”“研究任务不得复用既有研究授权”。存储层有用例，入口层没有。
- **证据账本负例**：篡改已存引用、缓存页登记成证据、搜索摘要冒充正文、过期证据、内容变化后重新引用，均无用例；`index_research_evidence` 的冲突分支只在夹具级覆盖。
- **跨进程恢复**：代码已改为只回收过期运行（存活运行不动，见 T1 新增用例），但“同一 SQLite 上两个运行时并发”只有进程内单测，没有真实双进程回归。
- **供应商 URL 归一化**：适配器按请求 URL 记账，因此 host 大小写、默认端口等可归一化的差异不影响证据身份（有适配器用例）。若供应商返回的是重定向后的不同 URL，整批提取按 `web.provider_response_invalid` 拒绝（fail-closed，不把内容归给请求 URL）；真实供应商是否会发生这种情况未观测。
- **清理范围**：24 小时清理覆盖证据、快照、提取来源和搜索来源四类表；`research_runs`、`research_run_calls`、`research_run_parts` 保留用于审计，未计入 24 小时上限，会随任务数增长。
- **费用口径**：`provider_reported_credits` 依赖供应商回报；未回报时以本地保守值记账，真实账单未对账。
- **复跑环境**：本轮复跑要求 `TEMP`/`TMP` 指向可写目录（默认临时目录在受管环境下会报拒绝访问）；研究产品路径启动时需要访问本地凭据存储，沙箱会话内会以“拒绝访问”失败，需在非沙箱会话执行。回放通过直接调用被忽略的 `replay_web_research_corpus` 用例完成（设置 `ZEN_V0272_RESEARCH_EVAL_OUTPUT` 等环境变量），输出写入 `.dsh-target` 下的本地目录。
