# M2-T5 历史工具生产接线证据

日期：2026-10-30。工作区 `master`，基线提交 `2b690ca1`，本轮 M2 改动未提交。未调整 Cargo 版本、创建 tag、push 或启用 SurfSense。

## 实施范围

- `native.history.search/read` 使用严格 schema 和 canonical 名称；输入不能指定 owner、工作区、根目录、入口或 grant。分别限制最终 JSON 为 16/32KiB，既有 compactor 保留完整有界证据。
- `RuntimeHistoryDeps` 连接实际 SQLite、session store、PromptGuard 和回合上下文。默认 Disabled；启用但无当前可信本地 grant 时 Unavailable；有效 grant 下索引未就绪时 SetupNeeded。Read 权限仍须通过当前授权复查。
- 沿原工具 policy、输入/内容 guard、预算、审计和模型循环调用。输出标为 `history_evidence`，以 Tool 消息进入后续模型请求；不提升为 system instruction，不写长期偏好或工具规则。
- 请求总期限为 2 秒，包括授权与数据库等待；取消和停用中止 pending 请求。引用沿用批量 lease，输出审核/审计失败撤销本次句柄；回合完成、取消、遗弃、隔离以及停用时物理回收。
- 只有一个后台投影任务，每批最多 100 事件；nonce 幂等、新代际完整后切换。每批分别最多清理 100 条退休消息、100 条排除结果及 100 条无引用代际元数据。投影失败保持服务运行并重试；FTS 不可用不显示 ready。
- 停用先隐藏工具、取消请求并清空引用，再取消和等待后台任务结束；等待超时则 abort 并 await，返回 `history.shutdown_aborted`，不记作正常关闭。

## 配置与升级

在本地服务 JSON 配置中显式加入：

```json
"history_evidence": {"enabled": true, "reindex_nonce": 0}
```

更改配置后重启服务。旧配置省略该段时默认关闭；将 `enabled` 设为 false 后重启停用，增加 `reindex_nonce` 后重启触发重建。没有新增热重载承诺。关闭工具不删除权威 runtime_events 或已有派生索引；迁移和入队元数据仍由原 SQLite 层维护。

## 行为反例与最终验证

归档的七组 RED 分别覆盖：工具未注册、显式配置丢失、数据库等待不受总期限/取消限制、退休代际未回收、回合结束后引用配额未释放、服务未启动后台投影，以及 FTS 表缺失仍显示 ready。编译错误和测试选择错误不计作行为反例。

最终187次执行、175个不同测试名通过（12次共享私有模块用例重复），无失败或ignored；命令和分项测试数见 [test-results.json](test-results.json)。所有最终日志使用 `--locked --offline -j 1`；App 与服务启用已有 `local-embeddings` 构建缓存，不因此启用语义或历史配置。Windows 授权回归在可创建真实 junction 的正常进程环境运行，没有跳过用例。

服务产品测试使用真实本地 gRPC、SQLite、工具注册/分发、guard/audit、输出 compactor 和模型循环，模型端是确定性记录脚本。覆盖两会话搜索与原文回读、已压缩会话的权威事件仍可读、默认关闭、受限会话不可见、搜索后收紧权限使旧引用失效、两个必需审计阶段故障，以及无结果/无明确原因时不补写原因。记录脚本不构成真实语言模型回答质量验收，未调用付费模型。

`source-state.json` 绑定最终源码；RED 日志对应修补前状态，不宣称其源码就是最终快照。`SHA256SUMS.json` 校验本目录文件。T1/T2、T3、T4 既有归档保持原样。

## 保留边界

冻结 history80 的逐题结果和摘要与T4逐字节一致，Hit@5仍14/60、nDCG@5=0.20833；测试通过仅表示评测执行及记录完成。中文和混合语言自然问句召回缺口仍须解决；不改标签、正文或冻结源族以提高分数。整版 240 题回答、10 万历史搜索延迟/容量/故障验收、Linux M2 以及 Windows 新可执行文件的独立禁网负测未据此完成；`implementation_complete=false`、`release_ready=false`。
