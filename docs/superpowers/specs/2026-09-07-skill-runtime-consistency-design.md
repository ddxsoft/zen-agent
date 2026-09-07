# Skill 身份、请求快照与挂载入口优化设计

日期：2026-09-07  
状态：已按审阅结论实施 M1–M3；验证记录见同日 operations 文档。  
执行约束：直接在当前 master 分支操作，不使用子代理，不覆盖第一批未提交修复。

## 1. 目标与范围

本阶段解决三个关联问题：

1. 修改 skill B 后，不应让已确认的 skill A 因整个目录变化而失效。
2. 同一轮挂载多个 skill 时，共享一次请求快照，不对每个 skill 重复构建目录、查询状态和准备预览数据。
3. filesystem、请求级显式 skill 和 lifecycle skill 经过共同的最终检查与预算入口，同时保留各自原有授权作用域。

不在本阶段引入自动挂载、语义推荐、远程市场、通用配置存储或跨进程文件监听缓存。已有主文件扫描及有界执行输出修复作为基线保留。

## 2. 当前实现证据

| 问题 | 当前实现 | 后果 |
|---|---|---|
| 身份绑定过宽 | `catalog_snapshot.rs::opaque_fingerprint` 混入各目录内容指纹及完整工具就绪指纹；`skill_preview.rs::proposal_identity` 将其纳入持久化身份 | 无关目录或工具变化也可能使 A stale |
| 持久化兼容要求 | `session_skill_store.rs::map_attachment_row` 用 `binding_digest()` 校验数据库摘要 | 直接更换原算法会使旧记录无法读取 |
| 重复扫描 | `resolve_effective_turn_skill_attachments` 循环调用 `evaluate_current_skill_for_session`；后者查询 catalog、package、tools、executables | 多个 skill 重复目录读取与状态查询 |
| 缓存边界 | `list_skill_catalog` 在查缓存前计算 source revisions；filesystem revision 会读取文件内容 | 投影缓存命中不等于避免文件读取 |
| 两类挂载入口 | lifecycle active versions 在循环末尾直接追加 context blocks | 最终检查与证据语义不完全一致 |
| 旧 lifecycle 摘要 | `derive_skill_version_content_hash` 使用 candidate id、version 和 block 数量构造字符串 | 不能把现有 content_hash 当作正文密码学摘要来校验 |

## 3. 方案比较

| 方案 | 做法 | 收益与代价 |
|---|---|---|
| A：局部放宽比较 | 忽略 catalog_scope_fingerprint，保留逐 skill 加载 | 改动小，但旧摘要与比较语义混杂，也未解决重复加载；不采用 |
| B：版本化身份＋请求级快照＋共同最终检查 | 保留旧身份算法，新确认使用 V2；每个请求批量加载；各来源适配为共同候选 | 能分阶段验证，兼容边界明确；推荐 |
| C：常驻增量目录服务 | 文件监听、后台索引、持久化 generation、跨请求共享快照 | 可进一步降低扫描成本，但增加 Windows 文件事件丢失、外部修改、缓存失效和服务重启问题；后续凭测量决定 |

本方案选择 B。首先降低一次请求中的重复工作，不把投影缓存宣传为无磁盘读取的缓存。

## 4. 身份 V2

### 4.1 分开来源身份、包内容身份和观测版本

**来源身份**由 adapter 提供的不透明根目录标识、来源种类和规范化包相对路径构成。根目录标识绑定实际配置根，而非仅使用 `workspace`/`profile` 显示标签；不向客户端暴露绝对路径。静态来源使用明确的固定命名空间身份。

**包内容摘要**采用带字段标签、长度前缀及版本标记的 SHA-256 编码，覆盖：

- stable name、描述、category、tags、版本；
- context blocks 的 title 和 content，保留块顺序；
- platforms、requires/fallback tools、requires/fallback toolsets；
- required environment/config names，按字段分别编码，不能混成无类型字符串集合；
- linked-file 的路径、种类、大小、实际内容摘要；
- executable manifest 的内容摘要。manifest 已属于文件集合时不重复计入。

语义为集合的字段排序并去重；正文不随意 trim 或重排。mtime 不属于内容身份。仅改变排版但解析结果相同可以保持身份不变；改变描述或依赖声明需要重新确认。

**观测版本**保留目录 revision、扫描策略版本和运行时 revision，用于缓存、诊断和证据。整个目录或完整工具列表的 revision 不再参与 V2 的持久挂载内容身份。

### 4.2 确认与每轮校验

- 新 proposal 绑定 V2 内容身份及决策摘要。
- 决策摘要包含包扫描结果、实际关联的依赖满足状态、禁用状态和策略版本，不包含动态 turn budget、无关工具或无关 skill。
- confirm 重新加载目标包及权威状态，比较内容身份和决策摘要，再检查当时预算和 session revision，保留现有原子事务。
- 已确认挂载在每轮比较 V2 内容身份并重跑当前准入判断。无关变化不失效；目标正文、来源或关联文件变化必须跳过并要求重新确认。
- 环境暂时缺失、管理员禁用或预算不足只影响本轮是否注入，不自动删除 active attachment；恢复后仍需通过当前检查。
- 不因 metadata 查询失败而退回旧正文注入。

### 4.3 持久化与协议兼容

在身份结构中新增显式 `identity_version` 与 V2 binding 数据；缺少版本字段的旧 JSON 按 V1 解码。保留 V1 `binding_digest` 的逐字节结果，不能仅为新字段添加默认值后改变其哈希。

V2 的 binding 数据必须完整，采用独立哈希域；未知版本及缺失字段 fail closed。`catalog_scope_fingerprint` 保留为观测信息，V2 的绑定比较使用专门方法，不依赖整个结构的 `==`。proposal 幂等复用、confirm、active attachment 比较必须统一调用该版本化方法。

兼容策略选择“双读、新写 V2”：

- 旧 proposal 与旧 active attachment 继续按完整 V1 语义校验，读取时不改写身份、时间或 session revision。
- 新 preview/direct attach 写 V2；用户显式重新确认时才把对应挂载升级为 V2。
- 因此旧挂载在重新确认前仍可能受到无关目录变化影响。这是兼容窗口的明确限制，不能声称历史记录已自动修复。
- 保留旧数据库 JSON 和历史 evidence；协议以新增字段扩展，原字段号不变。旧客户端继续把身份字段视为不透明数据。
- 旧服务读取 V2 时必须因不同的绑定摘要 fail closed，不能忽略新字段后继续接受它；增加回退兼容测试验证这一点。

## 5. 请求级快照与缓存

### 5.1 划分职责

新增内部 `SkillEvaluationSnapshot`，由 application service 为一次 preview、confirm 或 turn 构建，持有：

- workspace/session 作用域和当前 session state revision；
- 已加载 package descriptors、来源身份和 diagnostics；
- disabled states、registry entries 与 active lifecycle versions；
- 本次用途对应的工具可见性和环境满足状态；
- 来源观测版本及加载证据。

snapshot 为请求内不可变对象，不跨 turn 重用，不写入数据库，不向模型返回正文。

adapter 增加批量目录加载结果，聚合 package、source revision、diagnostics 与可选 executable metadata。现有单项 port 方法保持兼容；生产 filesystem adapter 使用批量实现，避免默认实现再次调用多遍扫描方法。

### 5.2 运行时路径

`resolve_effective_turn_skill_attachments` 在循环前加载 snapshot，循环内仅按名称取候选并执行纯判断。实际 turn 注入路径不再构造完整 preview，也不为普通 context skill 查询 executable runtime metadata。

preview/confirm 复用同一 evaluator 和身份生成器，但按需增加展示所需的 metadata。preview 的解释信息不能成为实际注入正文的来源。

filesystem 批量加载应在阻塞任务中运行；不要在持有缓存锁时扫描。一次快照构建只做一遍包发现，相关文件读取/解析结果供摘要和诊断复用，不承诺操作系统提供目录原子快照。

对确认目标，在临近 mutation 的重新验证中直接使用 fresh loaded package；注入使用被校验的同一份内存正文，不在校验后再次按路径读取正文。若检测到包在加载期间改变，最多额外重试一次；仍不稳定返回 unavailable，不使用过期缓存兜底。

### 5.3 保留现有投影缓存的诚实边界

现有 TTL、容量和并发 build guard 保留。目录 generation 来自批量加载的同份数据，缓存 key 与 projection 不再各自加载一套来源信息。

本阶段仍允许每次权威请求读取目录，以维持外部编辑后的及时校验。性能目标是完整目录加载次数不再随挂载 skill 数增长，而非消除所有目录 I/O。只有取得文件数、字节数和延迟基线后，才评估方案 C。

缓存内部可共享不可变基础投影；effectiveness enrichment 仍作用于请求自己的投影，不修改共享对象。

## 6. 统一最终挂载检查，保留授权来源

候选来源保持三类：

| 来源 | 授权来源 | 持久化作用域 |
|---|---|---|
| session_confirmed | 既有 operator confirm/direct attach | 当前 service session |
| legacy_explicit | 本次请求的 skill_names | 本轮；不写 session state |
| lifecycle | 既有 operator activate | 保留原有 registry 激活作用域；不伪装成 session attachment |

不把 lifecycle 改成“必须出现在 session active set”，也不为它自动创建 proposal。

每类候选通过来源适配器产生标准候选，再经过共同最终检查：来源状态、身份/版本有效性、可用的扫描与依赖事实、包级上下文上限、最终 turn budget、attached/skipped evidence。

filesystem 候选使用现有 package evaluator。lifecycle 候选检查 registry entry 为 Active、active_version_id 与所选 version 一致、version rollout 为 Active，直接校验当前持久化 blocks。新算的正文摘要与旧 opaque content_hash 分开保存/记录，不能拿旧字符串假装做 SHA-256 校验。

lifecycle 的旧模型没有保存完整 package readiness。不得从当前同名磁盘包拼接依赖或正文；不能把缺失的历史声明标成“已验证”。保留 operator activation 的原有语义，对实际 blocks 执行现有正文扫描及包级预算检查，在 evidence 中标识为 lifecycle 来源。

去重保持现有精确 stable name 语义和优先级：session_confirmed > legacy_explicit > lifecycle。更高优先级候选被阻断后，同名低优先级候选不能补入绕过决定。文件导入形成的不同 stable name 不在本次通过启发式名称归一化合并。

package disable 和 registry disable 仍分别作用于原对象；同名不等于同一实体。跨来源关联治理若要扩展，应另有显式身份映射。

## 7. 代码落点

| 层 | 修改范围 |
|---|---|
| domain | `session_skill.rs`：版本化身份与匹配；lifecycle 保留旧字段语义 |
| ports | `extension_catalog.rs`：批量加载结果和来源身份；必要的 registry 批量读取合同 |
| adapters | `filesystem_skill_catalog.rs`：一次发现并复用加载结果；`sqlite/session_skill_store.rs`：双版本摘要校验 |
| app/extensions | 新增聚焦的身份及 evaluation snapshot 模块；`skill_preview.rs`、`catalog_projection.rs` 复用结果 |
| app/services | `extensions.rs` 仅编排加载、选择候选和持久化，逐步抽出相关逻辑 |
| app/session | 共同挂载候选检查；最终预算与 evidence 保持现有公共流程 |
| proto/service/client | 身份新字段追加映射；CLI/TUI 继续使用服务返回的状态，不重算身份 |

不借此拆分所有 extensions service，也不调整无关 MCP、knowledge 或 channel 行为。

## 8. 分阶段实施与验收

### M1：身份 V2 与兼容读

先补失败测试：修改 B 不影响 V2 A；修改 A 的正文、引用、描述、依赖、来源或 shadowing 必须影响 A。增加未知版本、V1 digest golden fixture、SQLite restart、旧客户端字段映射和降级 fail-closed 测试。

验收：V1 记录仍可读且算法不变；新确认写 V2；不自动修改任何历史 session state。

### M2：请求级批量快照

使用带调用计数的测试 catalog，分别挂载 1 和 8 个 skill，断言每个 turn 的批量加载入口均调用一次，不再执行逐 skill 的全目录加载。增加真实 filesystem fixture，验证 source digest、诊断与 context 使用同份加载结果。

覆盖 confirm 期间文件变化、包缺失、扫描失败、工具状态变化和外部编辑后的 fresh 校验。缓存命中测试同时记录真实 file-read/scan 次数，不能只数 projection assembly 次数。

验收：目录加载成本不再乘以 skill 数量；不降低 confirm 的 fresh 校验；普通 context attachment 不触发无关 executable metadata 加载。

### M3：共同最终检查

覆盖 lifecycle 全局激活继续生效、Inactive/Disabled/Retired 状态不注入、损坏正文和超限 blocks 被跳过、同名优先级、阻断后禁止 fallback、最终预算与 evidence 一致。

验收：三种来源均有统一的最终检查和解释；session 与 registry 状态所有权不变；attach 仍不启用 executable。

所有阶段在主分支逐项测试、实现、自审；不使用子代理，不自动提交或发布。

## 9. 测量与回退

记录无内容的聚合指标：snapshot build 次数、读取文件数/字节数、缓存命中、构建时间、每轮候选数、按来源的 attached/skipped reason、V1/V2 挂载数量。不记录正文、配置值或绝对路径。

分别比较 1/8 个 active skill 和 16/128 个目录包；首轮不凭空设定毫秒级 SLA，验收先使用调用次数与读取量的确定性上限，再保存实际 P50/P95 基线。

每个里程碑独立落地。关闭新写入时旧数据保留；V2 不能自动降级为 V1 或解绑安全检查。历史 V1 的无关目录失效限制、未实现的配置存储和没有文件监听加速均须在发布说明中明确列出。

## 10. 本次自审

- 旧身份摘要算法、数据库校验、协议字段号均有兼容策略。
- snapshot 不等同于原子文件系统事务，fresh 校验与被注入正文的关系已明确。
- 保留 lifecycle 的授权作用域，未假定其旧 content_hash 是正文摘要。
- 性能目标限定为请求内去重，未宣称解决跨请求增量扫描。
- M1、M2、M3 均有独立验收条件；未引入自动挂载或虚构配置来源。
