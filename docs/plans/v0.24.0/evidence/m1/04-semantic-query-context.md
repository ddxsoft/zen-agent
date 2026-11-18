# M1-T3.2：真实查询策略与生产语义装配

起点 `6be721f2cf5eb44ae5e62871bb1393040490823b`。主工作区master、顺序执行、无子代理/worktree。T3.1已完成owner/scope Port、scoped demand和取消全局预热，本包不重复计为新的实现成果；继续验证实际策略、Team预算及生产装配。

## RED与修复边界

`t32-app-red-01` 的实际embedding请求记录证明：旧Port无法传递context，index硬编码remote=false/default policy，remote禁用/无boundary/零字符预算/Unicode前缀/无ledger均不符合真实输入。worker fixture先因缺少明确Team风险策略失败，不计行为RED；补齐仓库真实策略文件后，`t32-app-red-02` **0 PASS / 3 FAIL**：

- 真实策略矩阵的发送与期望不符，包含本应0次的embedding请求。
- RuntimeBuilder安装实际本地backend后，开启“允许remote”的权限却把本地backend错标remote并导致vector_privacy_denied。
- WS-only worker完成后，一次实际查询调用active预检2次而非1次。

新增内部MemoryVectorQueryContext（policy/remote/provider_boundary_ref），没有JSON反序列化入口；query/load-vector Port必须显式接收context，fusion/Shadow及全部调用者同批迁移。生产PromptContext使用effective policy，实际LocalOnnx加载分支声明本地transport与identity边界；未声明的semantic backend metadata默认拒绝，而非自动认为local。SQLite词项实现不执行embedding，其本地context不冒充真正语义模型。

Team非local owner在缺ledger时明确拒绝；有ledger沿原metered_input_token_limit、reserve/settle链调用。local哨兵仍由T2可信入口保证仅用于明确个人调用，不因一个共享index装有Team ledger而改写owner或读取其他租户；没有取消外层session/actor授权。本包不改变Team额度和未知usage保留规则。

一次semantic查询仅观察目标partitions一次；必要的lease获取及每个vector_page仍验证generation/identity/watermark。返回前保留runtime/nonce/identity标量检查，不重复active预检。现有watermark实际是semantic_memory_revisions点查，不是全历史事件扫描；不得把active计数冒充SQL事件扫描总量。已测WS一次请求active_prechecks=1、read_leases=1、vector_pages=1。原lease/page水位检查保留，未引入跨请求授权或generation缓存。

## 定向结果与fixture处置

`t32-service-red-01` 是显式auth.mode缺失及MODEL_DIR环境缺失；`t32-service-missing-02` 又发现fixture缺chat_model字段。均补齐真实local-dev配置/默认stub字段，Team RuntimeBuilder仍使用已安装的Team风险策略，不关闭认证或策略校验。这些准备失败不计产品RED。

`t32-app-green-01` **2 PASS / 1 FAIL**：预检次数和transport分类已通过；新增零额度fixture把fenced配置目录state.db当成文件，原始连接报unable to open database。仅改为实际state.db/runtime-v0200.sqlite3后，`t32-app-green-02` **3 PASS / 0 FAIL / 0 ignored**。10项策略子场景包括remote disabled/无boundary/允许remote、0字符/Unicode三字符、secret、无ledger、额度0、模型不可用、nonce变化；拒绝场景无embedding发送，允许场景检查实际发送前缀。

批量迁移脚本在Windows PowerShell上按Hashtable属性排序时没有得到数值顺序，rustfmt截获错误插入；已只恢复本包自动脚本改动并改为显式数值排序，格式检查成功后才编译，未把这些语法错误计作RED或GREEN。

## 锁定模型与运行库准备

未设置ZEN_V0223_MODEL_DIR且常用缓存为空。使用仓库既有准备脚本，将原锁的模型、tokenizer、配置、模型卡存入忽略的target/v024-m1/model；原model-lock.json与semantic-calibration.json不修改。探针仅筛选当前Windows运行库，源模型revision/SHA保持原值。

`t32-model-prepare-01`/`02` 的404实际发生在ORT GitHub发布包；模型5文件已成功按原锁校验。最初未定位具体文件就怀疑ONNX路径，后续核对已纠正。官方另一固定commit有[相同模型SHA](https://huggingface.co/intfloat/multilingual-e5-small/blob/5697a65b0a002a92fe8c4fc9d495303ffff9c7d2/onnx/model.onnx)，但第二探针实际上跳过了已有的已验证模型文件，不能声称它从备用commit重新下载了模型。

`t32-runtime-prepare-03` 从[微软官方NuGet 1.22.0](https://www.nuget.org/packages/Microsoft.ML.OnnxRuntime/1.22.0)取得归档，记录其SHA256为D571E63A2329BAACB713F441E65AD75284DE354DB6E1AC435FE4BEBBB417986A；只提取原锁中逐字节SHA匹配的onnxruntime.dll、providers_shared.dll、LICENSE与ThirdPartyNotices。四项全部匹配，且再次核对五个模型文件。没有修改期望摘要/identity/校准或换运行库版本；没有把NuGet归档摘要冒充原GitHub zip摘要。路径校验及reparse检查限制写入M1 target；模型/二进制不提交Git。

## 实际服务装配

`t32-service-green-01` **2 PASS / 0 FAIL / 0 ignored**（默认local-embeddings）：实际调用memory_retrieval::prepare、Prepared.apply与RuntimeBuilder，启动生产supervisor，按owner A的WORKSPACE demand构建，再通过真实ONNX CPU/Team ledger查询；owner B同名workspace和global USER均未激活。测试未手工new SemanticMemoryIndex替代prepare。另一用例使用缺模型目录，必须明确setup_needed且没有worker。

这是实际本地模型/应用装配证据，不是远程embedding/TLS、gRPC真实进程或全面检索质量报告；后者保持T3.3/T4等任务归属。

## 相关回归与证据边界

| 命令ID | 实际结果 | 范围 |
|---|---|---|
| t32-app-regression-01 | 113 PASS / 1 FAIL | 十个目标；唯一失败为完整qualification汇总未配置输出资源，其余全部通过 |
| t32-adapter-regression-01 | 62 PASS | SQLite memory 50、semantic store 12 |
| t32-ports-regression-01 | 13 PASS | Port契约及实现 |
| t32-lib-all-01 | 266 PASS / 2 ignored | 完整app库，两个Docker现场用例为既有ignore |
| t32-app-local-01 | 31 PASS | local-embeddings开启后的scope 11、semantic 19、Team授权1 |
| t32-service-no-default-01 | 1 PASS | 缺模型明确setup_needed；真实ONNX正例按cfg未编译，不冒充PASS |
| t32-workspace-check-01 | exit 0 | 已启动的workspace/all-targets接口迁移编译检查完成 |

综合命令误包含 `qualification_report::write_combined_qualification`，该汇总要求ZEN_V0223_QUALIFICATION_OUTPUT及一整套来源/容量/历史/质量报告，实际报environment variable not found。没有伪造报告或降低断言；同命令中的常规8项eval已经通过。用户随后明确只做核心测试、减少重复和全量回归，因此取消追加eval重跑，不再重复已有通过测试。完整真实模型质量/容量和组合报告按T3.3验收，本包不计其PASS。原始失败日志保留，不能宣称该综合命令整体成功。

lib命令复用既有run-t23-lib.ps1，仅为把4GiB文件fixture所需TEMP/TMP放在E盘M1 target；脚本中的T23标签为历史名称，运行的是本包源码，命令记录和源码快照可核对。不修改用户系统TEMP，也不把Docker ignored计为通过。

使用requesting-code-review/verification-before-completion检查清单在主会话自查，遵守用户禁用子代理要求；这不构成独立审查。已核对context无模型反序列化入口、所有Port实现/消费者原子迁移、实际transport与权限分离、unknown metadata拒绝、Team ledger与个人可信哨兵、单次active观察及lease/page水位和nonce校验、现有质量/授权门禁。runtime_builder/runtime_options与privacy算法已有所需钩子，直接复用，不为匹配计划文件清单而机械改动。scope demand/no global预热在T3.1前移实现，本包新增WS-only和实际装配回归，不重复计成果。

无新DDL、无清库或删除真实索引。回退时原子回退query context Port及所有消费者，保持T2可信owner、授权/撤销与新增写入；metadata或模型不匹配时明确不可用并走授权后的词法后备，不绕过策略强行embedding。

用户收紧测试范围时，上述批量命令及编译检查均已结束；这些结果保留作既有证据，后续按每包核心风险选择定向测试，只有新失败/新改动才重复相关测试。核心T3.2测试3项及真实service装配2项均已通过，不再追加全量回归。

最终 `t32-format-01` 检查19个改动Rust文件通过；domain根lib仅保留必需的类型导出，未整体重排既有pub use。18份命令记录的241份源码快照SHA全部匹配，最终workspace check的20份源码与当前文件逐字节一致。自查未发现阻断项；源码快照按.gitattributes保持原始字节。

T3.2验收完成。M1工作包6/16、父任务1/5、全版4/21；T3.3生命周期/真实质量及T1.2质量证据仍待完成，implementation_complete=false、release_ready=false。
