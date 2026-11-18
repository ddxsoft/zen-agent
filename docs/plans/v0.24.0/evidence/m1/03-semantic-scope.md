# M1-T3：语义分区与生命周期证据

## T3.1执行边界

起点 `062db5d1062e16f2258bf865f6a5593b4b1bd745`，主工作区master，按用户要求顺序执行、无子代理/worktree。沿用Windows x64/Rust1.99.1、独立M1 target及默认feature；不下载模型、不清空索引、不改M0 target。以下mock embedding只用于分区/接口/租约行为，不代表真实模型质量；T3.2策略/生产接线及T3.3质量验收仍独立待做。

## 已观察的RED

`t31-red-01` 为fixture编译错误：owner存在于存储而非MemoryRecord、释放租约需lease_id。改用现有create_memory_for_owner和租约ID后，`t31-red-02` **0 PASS / 3 FAIL**：

- Team USER-only重建得到本地双分区计数3而非目标1。
- 指定owner的WORKSPACE删除返回本地双分区3条而非目标2条。
- 仅WORKSPACE已构建且USER未请求时，inspect仍返回Empty而非Ready。

该轮通过显式RED适配器调用旧workspace-only接口，让缺失owner/scopes产生可观察行为失败；接口迁移后只替换适配器调用，保留原断言。编译失败不能代替行为RED。

## 迁移范围与裁定

domain新增内部MemoryVectorIndexScope，不提供JSON反序列化入口。constructor去重，校验非空scopes、有效workspace；统一partitions经SemanticPartition::for_owner生成USER/WORKSPACE分区，SESSION不映射向量分区。inspect/rebuild/delete和query使用同一映射。SESSION-only明确不可用/拒绝向量构建，不能空循环误报Ready。

真实SemanticMemoryIndex按目标owner/scopes预检、重建、计数和退役。SQLite词项实现以owner及scope过滤源记录/删除范围，metadata key也经相同for_owner映射；没有删除旧词项实现或表。generation、source digest、lease/cursor协议保留。

裁定：scope化demand及移除supervisor全局USER/bootstrap预热从T3.2前移到本包，因为保留旧队列会在Team scoped inspect后再次构建全局分区。demand接收已映射partition，worker只处理请求过的分区。代价是首次查询前不再无条件预热；隐私策略、query context、真实production接线验收仍属于T3.2。

旧本地测试以明确local_vector_scope构造目标；没有给生产Port增加默认local/workspace-only兼容方法。全仓实现、替身及调用者同批迁移。`t31-green-01` 因domain根缺少显式re-export编译失败，补齐导出后重跑；不计GREEN。

T3.1最终结果见文末；M1-T3仍需T3.2/T3.3出口。

## 定向验证与诊断入口

`t31-green-02` 6 PASS / 0 FAIL：真实SemanticIndex owner/scope矩阵、单WORKSPACE、跨owner删除/重建及游标租约、SQLite词项索引、scope校验与去重、实际后台worker只构建请求过的Team分区。

自审补充的 `t31-readiness-red-01` 通过真实RuntimeBuilder、Team WorkspaceService和存储Session验证：actorless readiness仅凭Team session_id会返回租户分区元数据，缺少显式denied原因（Null vs team.retrieval.denied）。ReadinessRequest没有可信actor，因此本包不把session_id当授权。该入口仅在明确个人模式且owner为local时查看个人目标；Team/不明Session返回固定team.retrieval.denied，不枚举OWNER分区。不新增可由客户端指定owner的字段；模型/内部可信query仍通过独立授权链正常使用Team scope。

`t31-green-03` 7 PASS / 1 FAIL：上面的拒绝已通过，额外SESSION词法降级fixture因未创建对应Session而触发真实外键约束。补齐SessionRecord而不更改约束后，`t31-green-04` **8 PASS / 0 FAIL / 0 ignored**。SESSION-only向量明确Unsupported，fusion仍保留实际SESSION词法记录。没有放松fixture权限或外键，也没有把这次准备失败计作产品RED。

domain根导出仅保留一行必要变更，避免rustfmt重排无关pub use；其他改动Rust文件正常格式化。MemoryService当前没有这些生命周期Port调用，无需为清单机械修改它。

开始执行：workspace `check --locked --offline --workspace --all-targets -j1`；app七目标；adapter semantic_store/sqlite_memory；ports memory_ports；完整app库。完整库复用已提交run-t23-lib.ps1设置测试进程的E盘TEMP/TMP，脚本名称/输出标签是历史名称，运行的源码快照为当前T3.1。该临时目录规避既有4 GiB测试对系统盘空间的要求，不改系统环境。结果以下一节实际命令记录为准，当前尚未声明这些检查通过。

## 首轮全仓结果与处置

`t31-workspace-check-01` 和 `t31-app-regression-01` 编译失败：旧v0223_semantic_memory还有三处snapshot("own")未迁移；均改用现有显式local_vector_scope，原状态断言保留。这是消费者迁移遗漏，不是workspace通过证据。

`t31-adapter-regression-01`：sqlite_memory_runtime_smoke **50 PASS / 0 FAIL**；v0223_semantic_store **11 PASS / 1 FAIL**。失败 `semantic_active_rejects_missing_vectors_and_replace_invalidation` 的裸INSERT按9列写入当前10列memories，遗漏的是本包之前已存在的owner_id。fixture改为明确列出10列并从原行保留owner_id；替换scope后必须使原partition不完整的断言不变，不修改schema或生产协议。

`t31-ports-regression-01` **13 PASS / 0 FAIL**。`t31-lib-all-01` 完整app库 **266 PASS / 0 FAIL / 2既有Docker现场ignored**。这两项及sqlite50项不因仅修改其他测试fixture而无条件重复。

按计划自审补强矩阵：对两个owner的USER-only/WORKSPACE-only/both均增加delete后active为空、inspect=Empty；SESSION-only补充delete明确拒绝。受影响的app七目标、semantic_store和workspace全目标检查重跑结果见下文；产品实现没有变化。

## T3.1最终结果与边界

- `t31-app-regression-02`：七目标 **95 PASS / 0 FAIL / 0 ignored**，包含最终8项scope测试及两个owner×四scope完整生命周期矩阵、95项中的既有授权/预算回归。
- `t31-semantic-store-02`：**12 PASS / 0 FAIL**；supersede首轮semantic_store的11/1，失效断言仍实际执行。
- sqlite_memory_runtime_smoke最新 **50 PASS**、ports最新 **13 PASS**、完整app库最新 **266 PASS / 0 FAIL / 2既有Docker现场ignored**。最新不同用例合计 **436 PASS**，无新增忽略；不把重复轮次相加。
- `t31-workspace-check-02`：`cargo check --locked --offline --workspace --all-targets -j1 --target-dir target/v024-m1/win10-x64-rust1991/default` **exit0**。保留原编译失败记录；当前仍有基线弃用/测试辅助代码警告，不声称无警告或workspace全量运行测试通过。

作者自审（遵循无子代理要求）：核对所有生命周期入口与query使用同一映射；Session-only无向量分区不会误Ready；old Port默认workspace-only方法已移除；operator无actor不能仅凭Team session_id枚举租户诊断；候选读取的T2可信绑定、拒绝语义、单次最终化及预算不改。未发现待修复的重要问题；这不是独立审查。

回退必须整批回退接口与消费者，不能只撤一个crate或恢复隐式local fallback；保留所有owner分区、generation、租约及源记忆数据。出现索引/配置不匹配时明确退回词法，不删除运行数据库/旧索引来补绿。本包未迁移schema或清空任何真实数据；fixture SQL仅对齐已存在的当前owner列。

T3.1完成，M1工作包5/16、父任务1/5，全版4/21。T1.2质量验收、T3.2策略/生产接线、T3.3真实模型证据仍未通过；implementation_complete=false、release_ready=false。下一工作包T3.2。
提交前完整性检查：15份T3.1命令记录、199个源码快照SHA256均匹配；最终workspace检查快照与当前16个Rust文件逐字节相同，65个本地Markdown链接有效，15个文件rustfmt检查通过（domain根仅保留必要导出，不重排其既有格式）。
