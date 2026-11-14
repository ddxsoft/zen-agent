# T3.2 模型调用点盘点

2026-11-14，按代码中的实际出站调用盘点并接线。团队聊天、摘要、语义折叠及查询 embedding 已接统一账本；ONNX 计量实现的默认 feature 编译/实模验证仍后置。T3.2 的存储计量及配额管理尚未完成。

| 调用链 | 归属 | 接入状态与边界 |
| --- | --- | --- |
| `app/boundaries/model.rs` → `services/model_chat_request.rs` → `complete_attempt_with_usage` / `stream_attempt` | Session owner；包括 CLI、HTTP、IM、调度与后台发起的同一对话执行链 | Runtime 组合统一安装 TeamBudgetChatModel；Session 可信 owner 写入非反序列化的 attempt，上述入口及每次重试/回退都先准入。实际 Runtime 用例验证计费与额度降为 0 后不再发送 |
| `session/workflow/llm_compaction_integration.rs` → `complete_attempt_with_usage` | 被压缩 Session 的 owner | 提交压缩及工具循环重查均传 Session owner；实际摘要请求生成唯一 ModelAttemptIdentity 并结算 usage。确定性摘要及 reactive retry 的既有 stub 不产生 Provider 请求 |
| `session/workflow/semantic_fold/render.rs` → `complete_attempt_with_usage` | 被折叠 Session 的 owner | 从 Session record/执行上下文传入 owner，沿用既有 semantic attempt；团队默认 renderer 使用受预算保护的同一模型。无预算协议的自定义团队 renderer 拒绝启动，旧测试接口保持签名 |
| `memory/semantic/index.rs::search` → `embed_user_request` → `EmbeddingPort::embed_with_usage(Query)` | 已授权 MemoryRecallQuery 的 owner | 团队 Runtime 给已有 semantic index 装入同一账本。按单文本已声明输入上限预留，按实际 tokenizer 用量结算；不支持计量的实现拒绝推理。本地 ONNX 的前缀/特殊 token/512 截断计数已编码，但默认 feature 与实模尚未验证；核心用例使用既有端口夹具 |
| `memory/semantic/builder.rs::rebuild` → `EmbeddingPort::embed(Passage)` | 平台维护：既有本地索引重建/补建 | `semantic/lifecycle.rs::run` 的既有轮询及索引重建入口；目前 legacy USER/workspace partition 不能直接作为可信团队用户。明确维护入口与 partition，不任意扣某个用户；用户新查询不能借此入口绕过门禁 |
| `adapters/examples/v0223_semantic_calibration.rs` | 平台维护：显式离线校准示例 | 不属于已认证团队用户请求；不能接到用户执行入口作为豁免 |
| `service/grpc.rs::AnthropicProviderCheckRunner::check` | 平台维护：Provider 配置健康检查 | 只允许既有管理配置探测，不替代用户聊天/摘要入口 |
| `service/grpc.rs` Configured/Switchable/检索 fixture，`adapters/llm/*`，`llm-bridge/model.rs` | 上述调用的路由/传输实现 | 委托新增 bounded 方法，不再重复收费。Taiyi 团队路径使用单路由、单次尝试、立即解除内部抑制的独立 driver，重试/回退由外层新 attempt 裁决；旧 OpenAI/Anthropic 同样发送预算输出上限。任意 from_driver 无法证明单次发送时拒绝团队调用。确定性 Stub 无模型推理，明确报告 0 用量 |

账本的安全边界：同库 `BEGIN IMMEDIATE` 串行裁决当前 enabled 用户的每日额度；重复 attempt 不能授权重放；实际 usage 证据与结算同事务保存。缺失/非法 usage 保留预留并进入 NEEDS_REVIEW；只有明确未发送且仍为 RESERVED 的 attempt 可以释放。恢复不得再次调用 Provider。

流式必须读取完 Provider 的 usage 尾块及正常 EOF 才结算，不能在 choice finish_reason 提前结算或截断。取消、缺失/非法 usage、未完成流及不确定传输错误保持预留；明确的最终未知 usage 不沿用先前分片估值。账本 usage 证据与结算原子保存，现有主对话 usage truth 仍使用同一 attempt_id 关联，不将输入估算当真实用量。启动对账仍随 T4.2 验收，不重放 Provider 请求。

实际目录计量、配额管理 API/CLI 及后续恢复尚未完成，不能宣称 T3.2 或 M3 整体验收完成。
