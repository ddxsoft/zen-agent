# M1 实际验证证据

本目录单独保存 M1 的源码状态、测试日志与两平台结果，不改写上级目录的 M0 历史摘要。实施发生于 2026-10-29 至 2026-10-30；分析基线和当前 HEAD 均为 `bb5ee4c262b0892c96d31792438e54a8b3d48bcf`，实现留在 `master` 未提交工作区。

`source-state.json` 绑定当前改动的 Rust/Cargo、脚本、模型锁、校准及冻结语料；`evidence-sha256.json` 绑定本目录文件。`test-results.json` 区分预期行为 RED 与最终 GREEN。`windows/linux-summary.json` 保留 80 题逐题结果，`*-legacy.json` 是旧 24 题对照，`*-capacity.json` 是 1k/10k 实际向量容量与性能。

复现均使用 `cargo test --locked --offline -j 1`，本地模型目录通过 `ZEN_V0223_MODEL_DIR` 指定，不下载权重。Windows 使用 Rust 1.91.1，Linux 使用已有 Rust 1.97.1；CPU ORT/tokenizer 和模型文件相同。Linux 临时数据库在 Linux 文件系统，Windows 在本机临时目录，两个平台的耗时不能解释为只受操作系统影响。

最终回归目标：

| 包 | 目标 |
| --- | --- |
| domain | `v0223_semantic_contract`、`memory_recall_scoring_domain_smoke` |
| core | `local_profile_smoke`、`v0223_semantic_profile` |
| adapters，`--features local-embeddings` | `v0223_semantic_store`、`v0201_memory_migration_smoke`、`v0201_memory_reliability_smoke`、`v0223_embedding_runtime`、`v0223_local_embedding_live`；另运行 `--lib embedding_` |
| app，`--features local-embeddings` | `v0223_semantic_memory`、`memory_context_smoke`、`v0201_memory_recall_evidence_smoke`、`v0201_memory_recall_quality` |
| service，默认本地模型 feature | `v0223_memory_product`、`openai_compatible_service_smoke` |

Windows 联合资格命令：

```powershell
./scripts/run-v0.22.3-retrieval-eval.ps1 -Mode Semantic -ModelDir target/v0223-model -OutputDir target/v0223-eval/semantic-windows
```

Linux 在 `unshare -n` 中执行，日志开头记录网络命名空间与唯一 DOWN 回环接口。实际目标为 adapters `v0223_local_embedding_live`，随后 app `--features local-embeddings --test v0223_retrieval_eval semantic_live -- --nocapture --test-threads=1`；`ZEN_V0223_EVAL_OUTPUT` 指向独立 Linux 结果目录。容量评测结束后，另在禁网环境运行 `--test v0223_embedding_runtime actual_embedding_runtime_terminates_native_long_batch_and_joins -- --exact --nocapture --test-threads=1`，核对实际 native 中止及 join。Cargo 缓存只复用已有文件，未联网补依赖。

边界：M0 Windows 禁网由用户确认，未将其扩写为 M1 新可执行文件的独立防火墙或同进程网络负测。服务测试中审核和质量历史都是临时合成夹具，不批准真实工作区。服务最终日志跨宿主时间跳变，总时长不是性能测量。没有执行全工作区测试，物理磁盘耗尽也未实测。M2/M3、240 题整体回答质量及发行检查继续保留未完成状态。
