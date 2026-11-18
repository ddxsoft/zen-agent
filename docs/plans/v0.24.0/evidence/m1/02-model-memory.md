# M1-T2 模型记忆执行证据

T2.1 起点 `f8238808d362c3bab1e69edc99f5547caa2b802f`，master 主工作区、顺序执行、无子代理。所有用例为合成数据；实际 app/SQLite/Tool 入口证据与检索组件注入证据分别记录，未使用无 session 的测试 helper 推断远程越权。

## 已观察的 RED 与修复

`t21-red-01`：两个新用例均实际失败。模型传入额外 owner/workspace/session 字段时，字段被忽略，Tool 返回当前本地 owner 的引用；这不是“已复现跨 owner 数据泄露”的证据。另一用例通过公开 operator API，使用真实 Team 会话但没有可信 actor，仍获得了结果。二者分别需要严格参数边界和读取授权。

`t21-green-01` 为 workspace Port 调用漏传 owner 的编译错误，不计行为 RED/GREEN。修正后 `t21-green-02` 两用例通过，并补入合法本地模型读取的正向检查，确认不是一律拒绝。`t21-regression-01` 三目标 **47 PASS**：memory_context 44、Team 检索隔离 1、新用例 2。

`t21-fusion-red-01`：归一化通道返回 `team.retrieval.denied` 后，权威解析仍调用 1 次（应为 0），实际断言失败。修复令拒绝状态贯穿融合与最终选择：拒绝后不调用权威解析，清空其他候选；权威解析自身拒绝也向上传递；最终选择与生产调用返回明确拒绝，不把它当空结果/IO 不可用。真正 IO 故障的既有降级仍保留。

## 实现边界

新增内部 `TrustedModelRecallContext`，持有私有 canonical SessionRecord/Option ActorContext，不反序列化。仅在现有执行授权门通过后从 TurnExecutionContext 构建。模型参数单独 `deny_unknown_fields`，无 owner/workspace/session 字段；原 query/limit/budget 校验继续使用。

新增内部 `recall_memory_for_model` 返回授权后的 MemoryRecallOutcome；当前 Tool 仍投影为既有 metadata DTO，正文投影属于 T2.2。读取前后重新加载 session、检查可信 actor 对应用户启用、workspace owner/project/archive 与项目成员资格，canonical 变化则拒绝。无 actor 只在明确的个人本地配置和 local owner 会话中允许；Team operator metadata 同样不豁免授权。

保留现有执行门、审批协议、sandbox 和未知副作用保护。新增测试同时覆盖 Team 模型入口无 actor 拒绝、用户禁用后的旧 actor 拒绝；这些并不等价于完成所有 Team 审批等待期撤权/删除的组合演练。

## 回归记录

`t21-final-01` 六目标 **78 PASS / 2 FAIL**；失败均为 M0 已记录的 v0223 两个普通 SQLite fixture 缺少 `approval_authority_metadata_v1`，尚未到业务断言。仅将这两个 runtime fixture 改用 fenced authority，保留 caller-limit/readiness 全部原断言；其余直接 SQL 故障测试保留原 setup。

`t21-semantic-fixture-01` product filter **6 PASS**；`t21-semantic-final-01` 完整语义目标 **19 PASS / 0 FAIL**。与同一产品源码的其余五目标合计最新结果为 **80 PASS / 0 FAIL / 0 ignored**，不是宣称原失败命令 exit 0。

`t21-lib-memory-01`：相关 memory 库测试 **12 PASS / 0 FAIL / 0 ignored**，另253项不匹配本次filter，未声称全库测试通过。最终验证为80个集成用例加12个库用例通过。按用户要求完成作者自审，无子代理；检查私有上下文、读取前后授权、明确拒绝和普通IO降级，未新增公开测试业务API。

父任务 T2 与 M1 均未验收；T2.2 正文/总载荷 Unicode 预算与 T2.3 仅一次最终选择尚未实施。

## 审批演练补齐与策略裁定

`t21-approval-drill-01` 为 fixture 枚举编译错误；`t21-approval-drill-02` 的 Team 读取 Once override 被现有配置校验拒绝（policy.override_invalid），不能计作进入过审批。源码 `toml_risk_policy.rs` 固定 ReadWorkspace=allow，且禁止该 override；注册目录将 memory.recall_on_demand 归为 ReadWorkspace。因此 Team 记忆读取的“等待 Once 审批”状态在当前基线不存在。本包不重定义全局审批协议：该特定状态标为 N/A，沿现有 Team 入口/读取撤权和通用 Once 审批授权链验证。

`t21-approval-drill-03` 使用实际个人读取审批：先到 WAITING_APPROVAL，删除确切 memory_id（断言受影响1行），再批准。Tool 真实续接完成、引用为空、原因不是 store/service unavailable；所有捕获的模型消息不含已删除正文 nonce。没有扩大权限或跳过审批。

`t21-drills-final-01`：新记忆目标 **4 PASS**，既有 `team_approval_authorization` **1 PASS**；后者覆盖 Once/恢复期间 owner、项目成员资格、禁用用户的当前授权检查。最终相关最新结果为 **82个集成用例 + 12个库用例通过**。这些为应用/SQLite与授权链证据，不声称真实Docker/远程模型验证。

按上述当前策略裁定与证据，T2.1 完成。M1工作包2/16，父任务0/5；T1.2质量验收仍未完成，下一包T2.2。

## T2.2：独立模型摘录与完整载荷预算

`t22-red-01`：3 tests，operator保持型断言通过；两个真实失败分别是Tool缺少授权正文、char_budget=1仍返回282字符成功载荷。

模型入口改用私有 `project_model_recall_results`，直接消费T2.1授权结果。entry包含memory_id/scope/source、脱敏excerpt与截断标志；citation仅对应已返回正文，通用 `MemoryRecallCitationPayload` 不增加正文字段。模型内容标记为 `untrusted_recalled_data`，没有将记忆提升为指令或拼入operator摘要。operator DTO和投影函数保持独立。

预算按完整序列化成功JSON的Unicode字符计数，包括引用、来源、转义字符和元数据。以实际序列化测量选择UTF-8安全的正文前缀，最多caller limit条；最小信封放不下时返回Tool失败，固定原因 `memory.recall.payload_budget_exceeded`，事件输出和错误均无record正文且至多512字节。未知/非法参数继续沿明确拒绝/验证错误路径返回，未增加任意长错误诊断。

`t22-green-01`：正文与operator通过，小预算正确拒绝，但fixture误把审批续接的明确错误当异常；`green-02` 进一步发现fixture用了小写failed，真实协议为FAILED。两次未计完整GREEN；`green-03` **3 PASS**，已改用领域枚举，错误必须有真实失败事件且原因/长度受限。

实际输入为zxqvbn→模型工具查询P314→真实Once审批：初次所有模型消息无nonce；批准后Tool自身有ALLOWED314159BODY/匹配引用，password样本被脱敏，恶意文字保留为工具数据。记录末次4条实际请求消息、Tool466字符。没有把M0“第二System可能另有正文”改写为最终模型不可见，也不依赖System正文通过Tool断言。

Unicode配方覆盖1/64/256/512/4096/8192预算、6条候选、中文/emoji/反斜杠/引号；成功时provider实际Tool文本必须等于被测事件载荷，完整字符数不超过budget，entry/citation一一对应、条目数不超过5。失败时检查固定、无正文的错误。

`t22-regression-01`：新目标7 PASS、memory_context44 PASS，共51 PASS / 0 FAIL。`t22-lib-memory-01`：12 PASS / 0 FAIL、253 filtered；未声称全库通过。作者自审核对授权后脱敏、引用与正文对应、完整序列化预算、固定无正文错误及operator不变，diff检查通过；无新公共测试API、无弱化断言。

T2.2完成，M1工作包3/16、父任务0/5；T1.2质量证据仍未验证。下一包T2.3处理统一最终选择；当前早期归一化/importance预算行为不能冒称已经完成该包。

## T2.3：单次最终选择

起点 `57a7765c`。`t23-red-01` 两项测试均通过，说明仅测试无semantic依赖不能复现缺陷；扩充到实际semantic依赖但provider不可用后，`t23-red-02` 为1 PASS / 1 FAIL：长正文在摘录前被整条预算丢弃。`t23-counter-red-02` 观察到外层deposition查询2次（预期0），其第二份importance快照会把固定ID2提到ID1前。`t23-unicode-red-01` 在已有1条归一化候选时，11个Unicode字符的恰好预算仍选出0条。`t23-diagnostics-red-01` 则发现模型载荷没有实际rendered_chars。

`MemoryService` 的模型/operator入口统一消费 `PromptContextService` 已最终化结果，不再读取第二份importance快照或再次预算选择。Legacy候选读取使用独立64条扩展上限和有界源读取预算；importance只排序，caller limit留给最终选择。Normalized沿原raw候选扩展、授权、normalize/gate、importance优先级执行一次finalize。`importance.rs` accepted/committed优先级算法未变，无需为了文件清单机械改动。

Prompt/operator按全文Unicode字符预算选记录；模型由私有presentation保留已排序且符合caller limit的候选，在最终序列化投影中只执行一次完整JSON预算并安全摘录，不先因整条正文超长而丢弃。修正normalized把UTF-8字节当字符的计费。operator投影只格式化已选择结果，既有隐私单测改为输入最终结果后保留全部隐私断言。

模型投影增加candidate_count/scored_count/post_min_score_count/rendered_chars；rendered_chars等于实际excerpt字符总和，完整JSON计费同时包含这些计数。operator读取模型Tool事件时只保留固定词汇、计数，不复制正文或summary。实际模型Tool文本必须与事件载荷相等，条目/引用/selected_count一一对应。

`t23-green-02` 三个集成用例通过（两个计划命名测试及Unicode精确边界）。`t23-lib-contract-04` 三个库用例通过：consumer producer=0、中心committed+accepted查询各一次、以随机memory_id跟踪的最终选择=1；覆盖Legacy/Normalized与semantic开关、importance有值/无值/失败。开启时断言向量port实际调用1次及gate=Allowed，并使用匹配source digest；这是确定性port契约证据，不是真实embedding质量。关闭时向量调用0次；另有实际semantic provider不可用的词法降级集成覆盖。

`t23-counter-red-01`、`t23-lib-contract-01`、`t23-lib-contract-03` 是测试fixture编译错误，修正导入/枚举后重跑；均不计行为RED。计数器只在cfg(test)内部存在，没有添加公共for_test接口。后续最终回归见下文。

`t23-regression-01` 七个集成目标全部通过：memory_context44、recall_fusion_shadow5、team_retrieval_authorization1、recall_characterization8、recall_scoring9、v0223_semantic_memory19、新模型目标10，共96 PASS / 0 FAIL / 0 ignored。

`t23-lib-all-01` 完整app库为264 PASS / 2 FAIL / 2 ignored。失败逐项归属：`prompt_context_sources_use_selective_memory_recall` 仍要求底层候选预算等于最终4096；按本包契约更新为独立有界候选预算，并加入5000字符候选，要求最终仍只保留原短记录且实际字符不超过4096，未放宽最终预算。`opaque_shell_admission::oversized_workspace_projects_only_the_referenced_file` 在C盘创建4 GiB文件时报StorageFull112；实测C可用4205662208字节，小于4294967296，E有488514613248字节。新探针 `probes/run-t23-lib.ps1` 仅为该进程把TEMP/TMP置于独立M1 target，保留完整4 GiB测试和所有断言，不删除其他文件或修改系统环境。

两项既有ignored为 `sandbox_execution::tests::docker_live::docker_coordinator_live_matrix`（需要M4 Docker现场）和 `sandbox_execution::tests::m5_docker_live::m5_unified_docker_execution_and_output_gate`（需要M5 Docker现场），不能计作本次通过。未新增忽略。

作者自审（遵循用户无子代理要求）：核对MemoryService授权前后校验未撤销、denied不走可用性降级，来源/引用只对应授权结果；生产selection与Shadow比较分开；importance committed优先、accepted兼容回退算法保留；旧store失败映射仍为明确store_unavailable；新模型诊断不带excerpt/summary，cfg(test)探针不进入生产。未发现需要扩大本包范围的缺陷。因仍有T3语义scope/production接线待做，本包不能代表整个M1已通过。

回退边界：仅回退T2.3变更不得连带撤销T2.1可信绑定/拒绝或T2.2模型/operator分离；若旧路径再次出现重复rank或超长记录被丢弃，应明确报告读取能力受限，不以metadata-only成功响应冒充正文恢复。本包不迁移/清空运行数据库、索引或已有新增数据，不修改M0 target。

最终验证 [`t23-lib-all-02`](logs/t23-lib-all-02.json)：完整app库 **266 PASS / 0 FAIL / 2 ignored**、exit0；前述两个失败均已实际通过。该轮仅加强旧预算fixture和改变测试进程临时目录，产品实现与七目标96 PASS时一致。保留原失败记录，不将ignored或真实embedding/Docker质量算作通过。八个改动Rust文件rustfmt检查及diff检查通过。

T2.3完成；T2.1可信授权/显式拒绝、T2.2实际模型正文/完整预算/operator隔离、T2.3单次最终化的证据共同满足M1-T2出口。M1工作包4/16、父任务1/5，全版4/21；T1.2质量验收仍未完成，implementation_complete=false、release_ready=false。下一包T3.1处理owner/scope向量生命周期。
提交前完整性检查：16份T2.3命令记录的94个源码快照SHA256全部匹配，最终库测试快照与当前8个Rust源码逐字节相等；64个本地Markdown链接存在，rustfmt检查通过。以上为本包记录完整性验证，不代表workspace全量测试或未运行环境已通过。
