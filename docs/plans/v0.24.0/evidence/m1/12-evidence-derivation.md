# M1-T5.3：真实摘要产物与明确的派生任务结果

执行基线 `c54e7f848444f17f553666bacbcbfc1e43a6afd2`。Windows x64 / Rust 1.99.1 / 默认 feature；主工作区 master 顺序执行，无子代理或额外 worktree，仅本地提交、不推送。按用户约束只运行新增及直接相关核心用例，不运行全量 lib/集成回归，不重复 T5.2。

**状态：T5.3 核心验收完成，12 PASS / 0 FAIL / 0 ignored。** M1 工作包 **13/16**、父任务 **2/5**、全版 **5/21**；`implementation_complete=false`、`release_ready=false`。下一包 T5.4；T1.2 质量矩阵、T4.4 Linux/Team 现场出口仍待补。

## 结果契约及支持处置

| 类型 | 当前行为与成功条件 | 失败/恢复规则 |
|---|---|---|
| `memory_fts.backfill` | T5.1/T5.2 已接入实际存储及生产 worker；ready 才成功，未 ready 为 CONTINUED | 原子 claim/续租/fencing，幂等恢复；本包未重跑，见[生产维护证据](11-maintenance-runtime.md) |
| `memory_evidence.summary` | 异步读取当前证据，生成持久 `job.output_json`；至少一个合法、admitted 且 accepted 的来源才 SUCCEEDED | 空、缺失或全部过滤时 FAILED；已知读取依赖错误走 RetryableDependency；不回写用户记忆、score 或 review |
| `memory_evidence.rescore` | 明确不支持，无算法或分数更新产物，不再返回处理标记 | 新生产者创建 FAILED 诊断记录、保留 ID-only payload 与 `memory.derivation.rescore.unsupported`，不入活动队列；已有 PENDING 由 worker 明确 FAILED，output 为 None |
| 原 background echo/未知类型 | 保留原实际 echo 产物与永久输入错误路径；单条失败后继续其他作业 | 原 claim/fencing 和重试契约保留；已进入 EXECUTING 后未知结果进入 RecoveryRequired，不自动重放 |

**rescore 支持裁决：** 用户已确认本项目未发布、无历史兼容需求；当前 T5.3 计划已批准最小安全选择。[原 M3 计划](../../../v0.5.3/2026-05-15-zen-agent-v0.5.3-m3-memory-evidence-tree-lite-implementation-plan.md)只规定创建这两类记录，并明确派生作业 optional、不得成为 truth owner；原实现只返回 `queued_reference_processed`，没有可复用的评分算法或持久 score 更新契约。此次如实标记 unsupported，不虚构算法，不宣称已实现 rescore；当前没有额外未决算法审批。T5.4 仍需整体出口审查。

## 来源、预算与生命周期

新 `maintenance/evidence_derivation.rs` 通过 `MemoryEvidenceStorePort`、`SessionStorePort` 执行；TaskService 注入现有同一 evidence port，不含 SQL。任务仍使用既有 background claim/begin/finish；先恢复并授权持久任务的执行身份，再以可信 job/task/session 校验 workspace，payload 不能提供 owner/project/workspace/session/task 或任意正文。

输入保留 `schema_version=v0.5.3-m3-job-v1` 和 chunk_ids，与生产者共用版本常量。拒绝未知字段（含 raw transcript）、空列表/非法 ID、超过 64 个 ID、单 ID 超过 256 字节、完整 payload 超过 32768 字节；重复 ID 稳定去重。重新读取每块当前数据，要求 workspace、来源 session 和 task 全部匹配可信任务，并再次使用 `is_prompt_eligible()` 过滤审核状态；缺失、撤销、未 accepted、跨 workspace/owner/project/session/task 的正文不进入产物。

**范围裁决：** 同 owner/project 的跨 session canonical chunk 也不放行；没有已验证的 source-link 授权契约时，不把重复摄入链接当作读取正文的授权。可能排除合法重复内容，但不会跨会话扩权；本包不增加兼容回退。

成功产物 schema 为 `v0.24-m1-evidence-summary-v1`：`status=generated`、`content_trust=untrusted_memory_evidence`、可读 summary、带来源 session/task/kind 的 entries、included_chunk_ids、excluded_chunks 及原因统计。复用现有 `render_memory_evidence_summary` 与正文 240 字符边界，最多 8 块；按完整 UTF-8 JSON 的 **8192 字节**校验。先裁剪完整排除明细并记录 omitted 数，再按整块移除摘要正文和对应引用；记录 `output_budget` 等原因，原始全部 ID 仍在持久 payload。不会截断 JSON、UTF-8 字符或留下孤立引用。

派生作业成功或已知失败均不驱动主任务生命周期，实际 WAITING_APPROVAL 夹具保持不变；已知无副作用错误不误入未知结果恢复。异步完成使用 `max(tick_time, now_utc)` 校验完成时 fencing，保留逻辑时间前推的测试/调度语义。既有 background `executed_count` 表示尝试执行数（可能含失败），不是成功数；只有真实产物和持久 SUCCEEDED 表示业务成功，没有将该旧指标改成新成功指标。

## 核心验证

所有命令使用 `--locked --offline -j1 -p zen-agent-app` 和既有 M1 target，同一 feature 组合减少重复编译。JSON 记录命令、UTC、基线、实际退出码、耗时及未提交输入 SHA256 快照，失败结果不覆盖。

| ID | 实际结果 | 内容 |
|---|---|---|
| [t53-baseline-red01](logs/t53-baseline-red01.json) | 0 PASS / 6 FAIL | 实际 marker/缺摘要、空输入伪成功、旧 rescore SUCCEEDED、生产者 rescore PENDING；无编译或夹具错误 |
| [t53-core-green01](logs/t53-core-green01.json) | 6 PASS / 0 FAIL | 实际读取摘要/来源与不写回；Unicode/控制字符整体预算及引用成对裁剪；执行前撤销/未审核/跨 owner-project-task-session 过滤；空/缺失/畸形/schema/raw transcript/超量输入后仍执行合法任务；旧 rescore 明确失败、新生产者无活动 rescore；主任务审批状态保留 |
| [t53-queue-core01](logs/t53-queue-core01.json) | 2 PASS / 0 FAIL | 原 summary 入队与 rescore ID-only payload 引用用例均保留通过；另外 15 项过滤 |
| [t53-runtime-core01](logs/t53-runtime-core01.json) | 1 PASS / 0 FAIL | 原失败后继续执行、对应任务失败/完成结果正确；另外 16 项过滤 |
| [t53-recovery-core01](logs/t53-recovery-core01.json) | 2 PASS / 0 FAIL | 过期 claim 重开恢复、过期 EXECUTING 未知结果不自动重放；另外 4 项过滤 |
| [t53-fence-core01](logs/t53-fence-core01.json) | 1 PASS / 0 FAIL | 旧 fencing token 不能提交成功；另外 5 项过滤 |
| [t53-leaf-format01](logs/t53-leaf-format01.json) | exit 0 | 4 个新增/修改叶文件格式检查；装配/服务大文件仅局部修改，不宣称全仓库格式通过 |

合计 **6 项新增 + 6 项直接相关 = 12 PASS**。GREEN 后未再改 Rust/Cargo 输入。7 份命令记录、49 份源码快照与最终 8 个输入的 SHA/字节一致性在提交前核对；既有 `fetch_update` 弃用警告保留。遵从无子代理要求进行作者自审，未发现未决关键问题。

本包不增加 DDL、依赖、协议字段或配置默认值；未验证真实模型或平台现场。实际 service 子进程中断、新 schema 保全/恢复、M1 整体出口留 T5.4，不能用这些核心通过数替代后续演练。
