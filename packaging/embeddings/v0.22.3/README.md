# v0.22.3 本地嵌入实验文件

2026-10-29。M0-T3 使用 `intfloat/multilingual-e5-small` 的 CPU ONNX 文件，384 维；这是可行性探针，生产接线属于 M1。模型锁已核对官方文件，人工复核已由用户确认，见[绑定文件摘要的确认记录](../../../docs/plans/v0.22.3/evidence/human-review-confirmation.json)。

模型、tokenizer、原生运行库的精确来源、revision、SHA-256 与许可证保留路径见 [model-lock.json](model-lock.json)。权重和运行库放在忽略的 `target/v0223-model`，不提交 Git。模型的 470,268,510 字节和 tokenizer 的 17,082,730 字节分别与官方 LFS SHA-256 对照；其他文件、两个平台发布包与解包文件的摘要来自实际下载。

## 准备与运行

需要 Rust/Cargo 和 PowerShell 7.4+。首次准备需要网络；依赖恢复使用锁文件。重复准备会校验现有文件，摘要错误直接失败，不覆盖已有坏文件。

```powershell
pwsh -NoProfile -File scripts/prepare-v0.22.3-embedding.ps1 -Destination target/v0223-model -LockFile packaging/embeddings/v0.22.3/model-lock.json
cargo run --locked --offline -j 1 -p zen-agent-adapters --no-default-features --features local-embeddings --example v0223_embedding_probe -- --artifact-dir target/v0223-model --manifest packaging/embeddings/v0.22.3/model-lock.json --output target/v0223-eval/model-probe-windows.json
cargo test --locked --offline -j 1 -p zen-agent-adapters --no-default-features --features local-embeddings --example v0223_embedding_probe
```

以上探针使用最小 feature 集；`local-embeddings` 是可选功能，默认生产服务不会加载模型。准备脚本只下载锁定的 Hugging Face revision 与 Microsoft ORT 发布包，逐文件校验；zip/tar 只提取锁中指定成员。探针不调用准备脚本，没有模型下载功能，并关闭 ORT telemetry。`--offline` 限制 Cargo 的网络访问；它本身不隔离整个进程网络。

## 推理合同与布局

固定 `query: ` / `passage: ` 前缀、最多 512 token、attention mask mean pooling、L2 归一化、CPU intra-op=2/inter-op=1。模型的正文窗口 448、重叠 32、最多 16 窗口是后续 M1 的索引合同，M0 不实现生产分窗索引。

```text
target/v0223-model/
  model.onnx
  tokenizer.json
  config.json
  tokenizer_config.json
  MODEL_CARD.md
  runtimes/windows-x86_64/onnxruntime.dll
  runtimes/windows-x86_64/onnxruntime_providers_shared.dll
  runtimes/linux-x86_64/libonnxruntime.so.1.22.0
  runtimes/linux-x86_64/libonnxruntime_providers_shared.so
  runtimes/<platform>/{LICENSE,ThirdPartyNotices.txt}
```

`ort=2.0.0-rc.10` 对应 ORT 1.22，最低 Rust 1.81，可在项目的 Windows Rust 1.91.1 上编译。锁定 `tokenizers=0.22.2`，关闭其网络/HF 功能以及 ORT 自动下载功能。Cargo.lock 新增 25 个包，没有替换或升级原有依赖。两平台均为 x86_64；Linux 实测为 Ubuntu 24.04.3、glibc 2.39。其他架构和更旧 libc 尚未验证。

## 已执行与待验

两组中文、两组混合语言 query/passage、两个无关对照均使用实际推理；维度、有限数、单位范数和相关资料得分大于无关资料的断言通过。真实 512-token 长批次调用 `RunOptions::terminate`，等待 native 返回并 join 工作线程；最终单次实测中止返回约 3ms。卡住替身验证槽位继续被占用、Unhealthy 后拒绝新工作、关闭等待有界。该槽位是实验模型，M1 仍需实现生产调度、排队与故障恢复。

Linux 已在 `unshare -n` 的独立网络空间运行，仅有 DOWN 的回环接口。Windows 本地文件推理和中止由代理实测；代理实验时没有管理员令牌，未执行防火墙禁网。后续 Windows 进程禁网验证已由用户确认，见[禁网确认记录](../../../docs/plans/v0.22.3/evidence/windows-network-verification-confirmation.json)；具体方式及原始日志未提供，不补写为代理实测。语料及模型锁人工复核亦已由用户确认；**M0 阶段验收已完成**。

完整环境、逐题结果、测试发现数和限制见 [验证记录](../../../docs/plans/v0.22.3/2026-10-29-zen-agent-v0.22.3-validation-notes.md)。这里的少量模型对照不代替 240 题效果验收，也不证明 M1 的延迟门槛。

## M1 当前实现

M1 复用本锁中的模型、tokenizer 与 CPU 运行库，已实现生产本地推理、完整分窗、数值代际索引及召回接线，不重复下载模型。当前服务构建默认包含本地适配器能力，运行配置仍默认关闭。模型工作器独占自己的 tokenizer，切换 query/passage 截断配置时原地复用，避免每次复制完整多语言词表；实际 token、attention mask 及 M0 数值对照保持一致。

开发集校准冻结在 [semantic-calibration.json](semantic-calibration.json)，与模型身份及逐通道分数版本绑定。人工启用审核的空模板是 [semantic-memory-admissions.example.json](semantic-memory-admissions.example.json)，空模板不启用任何工作区。运行与故障处理见 [操作说明](../../../docs/operations/2026-10-29-zen-agent-v0.22.3-local-semantic-memory.md)，实际联合测试另记 [M1 验证记录](../../../docs/plans/v0.22.3/2026-10-29-zen-agent-v0.22.3-m1-validation-notes.md)。上述 M0 数字继续保留历史实验含义，不替换成 M1 的新结果。

官方依据：[模型固定 revision](https://huggingface.co/intfloat/multilingual-e5-small/tree/614241f622f53c4eeff9890bdc4f31cfecc418b3)、[ORT 1.22.0 发布包](https://github.com/microsoft/onnxruntime/releases/tag/v1.22.0)、[ort rc.10 依赖与功能](https://github.com/pykeio/ort/blob/v2.0.0-rc.10/Cargo.toml)、[native 中止接口](https://docs.rs/ort/2.0.0-rc.10/ort/session/struct.RunOptions.html)。模型按官方模型卡 MIT 元数据记录，ORT 使用 MIT，Rust ort 包使用 MIT/Apache-2.0；分发时保留锁中的各平台 LICENSE 和 ThirdPartyNotices。
