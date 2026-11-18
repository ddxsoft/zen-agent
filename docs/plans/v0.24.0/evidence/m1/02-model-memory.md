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
