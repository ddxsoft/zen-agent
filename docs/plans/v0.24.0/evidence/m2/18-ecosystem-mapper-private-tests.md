# M2-T1 ecosystem mapper 私有测试与 RPC 保护

日期：2026-11-20；起点 `18b51c77`。主工作区顺序执行，无子代理。原 mapper 的跨包纯测试迁回实现模块，新增有限的字段映射及真实 RPC 保护后，删除唯一测试转发器和 grpc 根重导出。

## 消费者与保护范围

`grpc_smoke::grpc_maps_local_ecosystem_snapshot_without_client_side_truth` 原场景只有两处断言。输入、名称和两处断言完整迁至 `grpc/ecosystem_event_mappers.rs::ecosystem_tests`，直接调用 `pub(super)` 的真实 mapper。

新增私有单测 `ecosystem_mapping_preserves_unknown_metadata_and_optional_absence` 有12处断言：未知 source kind/state/reason/trust 和 tool visibility 原样保留；可选的 original reason/lifecycle/evidence 缺失映射为空字符串；凭据引用、上游原因、审批标记及 sandbox capability 列表保持。它只检查所列字段，不声称覆盖所有映射字段或所有枚举组合。

新增真实集成场景 `grpc_ecosystem_snapshot_preserves_server_truth_and_redacted_catalog` 使用原本地开发 profile fixture，实际创建会话、提交含唯一正文标记的 prompt，并调用 `GetSessionDiagnostics`。10处断言核对：

- `side_effects` 为 `none`，source/visible/hidden 计数与实际返回列表一致，不硬编码内置工具总数。
- `native.fs.read` 的 source、审批要求、sandbox capabilities 和可见性与同一回复中的服务端权威 tool catalog 一致。
- ecosystem 元数据不含提交的正文标记；范围仅限 `local_ecosystem`，不把包含会话事件的完整 diagnostics 回复误称为纯元数据。
- 查询不存在的合法 UUID 会话得到 `NotFound`，不伪造 ecosystem 快照。

真实 handler 仍使用 app `inspect_session` 的 `snapshot.local_ecosystem.map(map_local_ecosystem_snapshot)`。handler、app 权威目录及鉴权实现未改。权限检查范围是投影元数据一致性；本地开发 RPC 不证明 Team 认证、跨租户隔离或撤权执行。原安全集成场景保留，本批未重跑。

`map_local_ecosystem_snapshot_for_test` 原来仅有上述一项外部消费者；迁走后删除函数和 grpc 根 re-export。活动 crates/bins/scripts/packaging 的 Rust、PowerShell、JSON、manifest 中旧函数零引用；脚本／打包中没有原纯测试名称过滤消费者。真实 mapper 保持原可见性和算法，其他 gRPC 测试与 fixture 保持。

## 核心验证

命令共同参数：`cargo test --locked --offline -j1 -p zen-agent-service --target-dir target/v024-m1/win10-x64-rust1991/default`，harness 串行。

| 日志 | 目标与结果 |
|---|---|
| [unit RED](logs/t13-ecosystem-mapper-private-red.log) | `--lib grpc::ecosystem_event_mappers::ecosystem_tests::grpc_maps_local_ecosystem_snapshot_without_client_side_truth -- --exact --test-threads=1`；临时将真实 mapper 的 `side_effects` 改为空字符串，exit101，0 PASS／1 FAIL；准确失败于空字符串与 `none` 不等 |
| [RPC RED](logs/t13-ecosystem-mapper-rpc-red.log) | `--test grpc_smoke grpc_ecosystem_snapshot_preserves_server_truth_and_redacted_catalog -- --exact --test-threads=1`；同一变异保持，真实服务／会话成功初始化后，exit101，0 PASS／1 FAIL，同样发现 `side_effects` 丢失；不是编译或 fixture 失败 |
| [unit GREEN](logs/t13-ecosystem-mapper-private-green.log) | 恢复原 mapper 后，`--lib grpc::ecosystem_event_mappers::ecosystem_tests -- --test-threads=1`；exit0，2 PASS／0 FAIL／0 ignored |
| [RPC GREEN](logs/t13-ecosystem-mapper-rpc-green.log) | 删除旧转发导出后，运行上述 RPC 单例；exit0，1 PASS／0 FAIL／0 ignored，全部10处断言到达 |

最终3项独立核心场景通过，两个 RED 均观察到实际断言失败，变异已恢复。首次 service lib-test／集成目标需要编译开发依赖，但没有运行整个 service/grpc 回归；此前已通过且未变的测试、模型矩阵、Linux／Team 现场均未重复执行。

源码对照确认：原两处断言完整迁移；mapper 生产前缀与“原源码仅删除转发器并格式化”的参考一致；grpc 根只删除 re-export 及其属性；其余 gRPC 测试全文与原源码一致。新增代码定向格式化，保留根文件和旧布局断言的原格式以避免无关差异，whitespace 检查通过。源码／日志 SHA256 和对照结果见 [manifest](ecosystem-mapper-private-manifest.json)。已有编译 warning 保留。

按用户要求作者自审，无子代理。本项完成；M2-T1 保持进行中，下一步核对剩余导出的实际消费者及完整出口。未增加父任务完成计数，T4.4 延期，`implementation_complete`／`release_ready` 保持 false。
