# M1-T3.3：生命周期、词法后备与真实模型质量

2026-11-22，Linux x86_64 的 1,000／10,000 条真实 ONNX 容量压测通过。以下为先前的核心验收记录。 [Linux 补验](../2026-11-22-linux-follow-up.md) · [容量报告](reports/semantic-capacity-linux-x86_64.json)

起点 `24e1307298a755cbba3ab8255da278eef98e0f96`。主工作区master顺序执行，无子代理/worktree；遵守用户“只做核心测试、不做全量回归”。新增测试位于v024_semantic_scope_smoke的support/v024_semantic_lifecycle.rs。本包先补验收，仅在实际产品故障出现时修对应路径。

## 生命周期和权限边界

`v024_t33_generation_fault_and_restart_matrix` 通过真实fenced SQLite和SemanticMemoryIndex验证两个Team owner的同名workspace：

- build/publish/query得到目标owner的两个实际MemoryId；另一个owner的generation保持不变。
- STAGING写入后模拟进程丢失，用当前开发基线的同一合成库重新连接，recover_staging回收1项；废弃build不能publish，原ACTIVE仍可查询。
- 发布前提交事实变动，publish必须SourceChanged；旧generation拒绝且不发送query embedding，重建后命中当前事实。
- 更换有效embedding identity和对应校准身份，旧generation拒绝且embed_calls=0；重建后实际命中。
- 显式delete索引使旧lease读取及新lease获取失败；清理受既有上限约束，release后旧lease仍不可读；重建恢复本owner命中。

这是实际SQLite/索引逻辑与合成embedding向量的故障契约验证，不冒充真实模型质量，也不声称真正杀进程或掉电。当前库重开不等于历史版本兼容迁移；用户明确未发布新项目，本包无DDL或生产数据操作。

`v024_t33_lexical_fallback_keeps_authorization` 分别覆盖disabled/unavailable/incomplete：经真实TeamRetrievalService解析actor/session→canonical owner/workspace，融合的词法候选必须只有本owner的P314事实；同workspace外来owner的FOREIGN事实不可见，semantic故障不执行embedding。禁用用户后，复用旧actor/session调用真实Team读取入口，必须严格返回team.resource.denied。

首次 `t33-core-01`：生命周期1 PASS，词法1 FAIL。新测试错误地要求内部fusion重新认证用户；该函数只消费已可信的query，TeamResourceService.check_actor才检查当前用户状态。改为真实Team入口和canonical绑定后，`t33-core-02`仅因新fixture期望team.retrieval.denied而失败，源码与实际值均为team.resource.denied；严格匹配实际拒绝码后，`t33-core-03`词法1 PASS（三种故障），没有修改现有安全断言或产品代码。不能将准备错误描述为产品RED→GREEN。

不重跑已通过的生命周期用例，也不运行原五目标全量回归。core-01完整日志为PowerShell7的UTF-8；其余由PowerShell5驱动，日志为UTF-16LE。capture尾部对core-01的编码展示不正确，原始UTF-8日志和退出码完整保留。

## 真实模型验收范围

复用T3.2已按原锁校验的target/v024-m1/model；ZEN_V0223_MODEL_DIR与ZEN_V0223_EVAL_OUTPUT仅在子进程中设置。模型、tokenizer、ORT、identity manifest和校准不修改。输出使用独立target/v024-m1/t33-semantic目录，原M0/M1报告不覆盖。

仅选择semantic_live中的冻结holdout和legacy critical两项质量检查，显式排除qualify_real_semantic_capacity的1000/10000条压测。后者记NOT_RUN，不用缩小规模后冒充完整容量验收；本包质量结果也不代表模型问答正确率、实际回答trace或完整产品资格。

`t33-live-quality-01` **2 PASS / 0 FAIL / 0 ignored**，实际发现并执行2个ONNX CPU用例。冻结模型与校准原值下：

| 指标 | 实测 | 既有门槛 |
|---|---|---|
| holdout | 80例，60可回答、30同义、15关键精确 | 冻结配额不变 |
| 同义Hit@5 | 26/30 = 86.67% | ≥80%，且优于词法 |
| nDCG提升 | 0.4296607011 | ≥0.05 |
| 关键精确事实回退 | 0 | 0 |
| legacy语料 | 24例，关键精确事实回退0 | 至少24例，关键回退0 |

逐例实际检索ID、排名/来源与模型identity见[holdout原始报告](reports/t33/semantic-summary.json)、[legacy原始报告](reports/t33/semantic-legacy.json)。[绑定记录](reports/t33/binding.json)记录命令ID、开发基线、两份未提交测试源码的快照及SHA、原模型锁/校准SHA和报告原始字节SHA；报告直接复制测试输出，不手改指标或样本。gitattributes保持报告字节，模型二进制留在忽略的target中。

## 旧索引消费者和退役裁决

| 路径 | 当前职责 | 本包处理 |
|---|---|---|
| adapters/sqlite/memory_store.rs：sync_memory_fts_row、load_fts_recall_channel、backfill | 事实双写；按readiness选择memory_fts_v2或旧memory_fts；词法后备 | 保留写入、表、readiness及backfill |
| adapters/sqlite/memory_fts_v2.rs、schema.rs | 词法索引/触发器/metadata安装与事实更新删除同步 | 保留 |
| adapters/sqlite/memory_store.rs：MemoryVectorIndexPort | 仍支持显式SQLite词项向量的inspect/rebuild/query/delete；表memory_vector_index及metadata | 保留；不把它称为ONNX语义模型 |
| adapters/sqlite/memory_migration.rs | 活跃迁移/重建调用仍存在 | 保留；无历史兼容需求不等于允许删在用迁移 |
| app/runtime_builder.rs与service/memory_retrieval.rs | 安装semantic deps时选择真实索引；缺模型明确setup_needed | 沿用T3.2接线，不更改装配或数据库形态 |

旧读写者未全部退役，故不删表、停双写或引入缓存。后续SQL性能/退役按M3-T2和具体消费者证据决定。回退仅涉及本包验收文件/文档，事实、撤销、当前索引和新增写入保持；不复制旧库覆盖当前数据。

## 验证与结论

本包核心测试共4项通过（生命周期1、词法后备1、真实模型质量2），没有重跑T3.1/T3.2已通过的宽泛目标。t33-format-01仅检查两个改动Rust文件，exit0；5份命令记录的10份源码快照SHA全部匹配，真实模型命令快照与当前两个文件一致，且core-01已通过的生命周期及其helper前缀与最终源码逐字节一致，后续只改动当时失败的词法用例。

使用requesting-code-review/verification-before-completion清单在主会话自查，未派子代理；这不构成独立审查。核对generation/nonce/identity、原始事实更新事务、lease显式删除拒绝、跨owner不变、Team真实认证入口、无embedding降级与模型报告来源，未发现阻断项。未增加产品逻辑、表清理或对外接口。

T3.3及父任务M1-T3按用户收紧后的核心验收范围完成；1000/10000容量压测明确NOT_RUN，不宣称完整性能或产品发布资格。M1工作包7/16、父任务2/5、全版5/21；下一包T4.1，T1.2质量矩阵仍待补，implementation_complete=false、release_ready=false。
