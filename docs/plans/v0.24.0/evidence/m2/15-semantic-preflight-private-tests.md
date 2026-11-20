# M2-T1 semantic preflight 测试归属与真实派发边界

日期：2026-11-20；起点 `ad5e0a60`。主工作区顺序执行，无子代理。迁移原 `v0192_m5_semantic_preflight_smoke` 的7项场景，并将只测试重复校验副本的派发断言改为调用真实 renderer。

## 测试与消费者去向

| 新归属 | 原场景（名称／输入保持） | 接口处置 |
|---|---|---|
| `semantic_fold/extract.rs::tests`，4项 | 分类／排序／来源范围、任一秘密种子拒绝整个输入、可信 typed runtime 与不可信 JSON 区分、去重与 UTF-8 截断 | 删除 `classify_semantic_seed_for_test`；实际 classifier 仍供生产 extractor 使用 |
| `semantic_fold/preflight.rs::tests`，2项 | 构造两条消息且 tools 为空、runtime／workspace／policy／route budget 拒绝 | 删除 `prepare_semantic_request_for_test`；真正 prepare 函数及其 coordinator 消费者保留 |
| `semantic_fold/render.rs::tests`，1项 async | 原 `preflight_and_dispatch_binding_fail_closed_before_call` 的缺失 route max、模型漂移、fallback attempt、非空 tools 拒绝 | 删除 `validate_semantic_dispatch_binding_for_test` 和仅为它服务的生产重复函数；三组绑定断言通过真实 `ChatModelSemanticRenderer::render` 执行 |

原 `route`、`facts`、`runtime` fixture 放在新建 `#[cfg(test)]` 的私有 `test_support` 中，函数只对同级测试子模块可见；没有新增生产或库级测试 API。旧集成目标删除，避免重复执行同一单元场景。

另删除没有外部命名消费者的 `PreparedSemanticRequest` 根导出和不再使用的内部重导出；实际 preflight 返回类型、字段和生产 prepare 调用保持。`extract_semantic_render_input_for_test` 仍被 fact-retention 组合场景和 semantic fault-safety 消费，继续保留。

## 为什么替换派发断言

源码消费者核对发现：旧 `validate_semantic_dispatch_binding` 没有生产调用者，仅被原测试调用。真实 renderer 在另一处检查 tools、fallback、完整 attempt route、期望身份与 policy。只把旧测试迁回，会继续验证一份没有参与派发的谓词副本。

迁移后的原三组拒绝输入实际创建 `ChatModelSemanticRenderer`，使用仅记录调用次数的模型替身。断言先要求实际模型调用为0，再要求真实 renderer 返回精确 `route_drift`；通过检查后，测试适配器才映射为原断言使用的 `SemanticFoldFallbackReason::RouteDrift`。意外 provider 错误不能冒充绑定拒绝，没有在测试适配器中复制绑定谓词。新断言已用真实 renderer 的 guard 变异证明会失败。

extractor 和 renderer 的生产前缀与起点格式化参考完全一致；preflight 只删除无人调用的重复函数及其闲置 import。原7场景的输入与预期保留，派发场景改为 async／直接生产 renderer，并增加零调用及精确错误检查。原 Prepared.route 字段因重复函数删除暴露 unused warning，仍留待后续域／生命周期审阅；不增加假读取压掉 warning。

## 核心验证

Rust 共同前缀：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；单例带 `--exact`，harness 串行。

| 日志 | 目标与结果 |
|---|---|
| [RED](logs/t13-semantic-preflight-private-red.log) | `--lib session::workflow::semantic_fold:: -- --test-threads=1`：临时绕过 extractor 分类拒绝与真实 renderer fallback 拒绝；exit101，5 PASS／2 FAIL。秘密种子实际产生 Ok，fallback 实际模型调用1次而非0；不是编译错误 |
| [unit GREEN](logs/t13-semantic-preflight-private-green.log) | 恢复真实实现并清理消费者后，同一目标 exit0，7 PASS／0 FAIL／0 ignored，含真实 renderer 的三组拒绝断言 |
| [renderer positive](logs/t13-semantic-preflight-private-renderer.log) | `--test v0192_m5_semantic_renderer_smoke renderer_uses_usage_api_and_strictly_decodes_output -- --exact --test-threads=1`：exit0，1 PASS／0 FAIL；真实 renderer 的正常调用、usage 与严格解析核心场景 |
| [no dispatch](logs/t13-semantic-preflight-private-no-dispatch.log) | `--test v0192_m5_semantic_fault_safety_smoke preflight_kill_switch_route_policy_guard_and_unsafe_inputs_never_dispatch -- --exact --test-threads=1`：exit0，1 PASS／0 FAIL；原 coordinator 拒绝与原 deterministic draft／零派发保护 |

GREEN 后仅删除 duplicate 函数留下的未使用 `ModelAttemptContext` import，最后一个集成目标在最终源码上编译执行；不因 import 整理重跑同一7项。没有重跑已通过且未改动的 Frontier／CLI／C07、真实模型矩阵或全量回归。

## 资格命令消费者

旧目标还有两处可执行命令消费者：`scripts/v0192-m6-qualification-common.ps1` 的 focused 列表，以及 `scripts/fixtures/v0192-m6-qualification-inputs.json` 的 `g1.23`。二者同步改为 `--lib session::workflow::semantic_fold::`；保持 gate id、顺序、jobs=1、其他命令、版本及历史绑定字段。

在原 `InventoryContract` 中增加“恢复旧目标必须拒绝”的负例，只运行该清单契约，不执行 full qualification／候选冻结／发布。首次 [pwsh 启动错误记录（据工具返回补记）](logs/t13-semantic-preflight-private-inventory.log)为 TOOL_ERROR，没有子进程退出码，不能因外层 shell 返回0记通过；默认隔离环境无法启动 Store alias。[同一清单契约重试](logs/t13-semantic-preflight-private-inventory-retry.log)实际 exit0、status=PASS。旧目标拼写只作为新增负例的故意坏输入保留，不能当作仍需执行的旧目标。

源码／日志 SHA256、最终结果（9项Rust核心场景及1项清单契约通过）、原场景与消费者见 [manifest](semantic-preflight-private-manifest.json)。保留历史文档和证据，不把这次清单通过变成旧版或当前版本的发布证明。作者自审按用户要求不使用子代理；M2-T1 尚有 memory snapshot、tool projection、service mapper 等消费者与完整出口核对，T4.4 继续延期，父任务完成计数不增加。
