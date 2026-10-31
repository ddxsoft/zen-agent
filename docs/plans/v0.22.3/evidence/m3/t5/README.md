# M3-T5 操作指南与演练证据

日期：2026-10-31。对应[验证记录](../../../2026-10-31-zen-agent-v0.22.3-m3-t5-validation-notes.md)和[操作指南](../../../../../operations/2026-10-29-zen-agent-v0.22.3-retrieval-guide.md)。文档及工程演练完成、未提交；整版`implementation_complete=false`、`release_ready=false`，回答质量`unverified`。

| 文件 | 用途 |
|---|---|
| [test-results.json](test-results.json) | 实际构建、42次CLI退出码、两次辅助脚本失败、20项产品测试及限制 |
| [cli/execution.json](cli/execution.json) / [cli/config-off.json](cli/config-off.json) | 真实命令及独立新profile起始配置；同目录保留各stdout/stderr、状态快照、模型校验和恢复结果 |
| [attempt-1/execution.json](attempt-1/execution.json) | 首轮误读JSON外层的辅助脚本失败，保留原生CLI成功输出 |
| [loopback-flow.json](loopback-flow.json) | 7次本机聊天请求的工具集合/用户消息/原始工具回执投影；不含系统提示词，不是独立回答评审 |
| [build.log](build.log) / [product-tests.log](product-tests.log) / [parsed-tests.json](parsed-tests.json) | 构建退出0；history 7、feedback 6、memory 5、组合/迁移2，共20通过/0失败/0ignored |
| [product/product.json](product/product.json) / [product/migration.json](product/migration.json) | 实际模型、组合链路及具名旧二进制迁移，2事实/201事件摘要一致 |
| [binary-fingerprints.json](binary-fingerprints.json) | CLI演练前后及产品测试后的二进制身份分别记录；源绑定一致，未假定产物相同 |
| [task-me-coverage.json](task-me-coverage.json) / [static-checks.json](static-checks.json) | 20任务与10需求覆盖、链接、脱敏、旧证据/源码/配置不变及diff检查 |
| [process-check.json](process-check.json) | 最后只读核对演练二进制进程数为0；未停止用户服务 |
| [raw-archive-map.json](raw-archive-map.json) / [SHA256SUMS.json](SHA256SUMS.json) | 原输出与脱敏归档副本的独立摘要；归档清单不包含自身 |

42次原生命令中38次退出0，4次反馈关闭返回预期拒绝码6。语义辅助脚本曾错误期望1而退出1，随后以6为预期复核通过；首次readiness辅助脚本也曾误读data包装。失败与修正均保留，不把辅助脚本错误归为产品失败或省略为一次全绿。

空工作区的临时启用记录和自动提交的useful标签只用于演练，均不是生产审核或独立人工回答质量复核。CLI停用保留、1天窗口和0事实/99事件备份恢复，不冒充真实经过30天、非空事实恢复或任意旧版本兼容测试。所有服务切换仅终止自己持有的隐藏子进程，不作为优雅退出证明；正常关闭/join另由产品测试覆盖。

真实路径、端口及临时session ID已脱敏，原始输出保留于被忽略的任务目录。模型/二进制/数据库未复制进仓库；摘要来自实际文件。既有328份证据、1,842个源码绑定输入及实际profile均未改变。本轮未重跑冻结240题/性能；继续引用不可变[修补v2证据](../../retrieval-repair/README.md)，包括1组Windows符号链接子断言跳过的原覆盖缺口。M3-T4整体未通过。
