# M2-T1 剩余消费者首轮审计与无用根导出

日期：2026-11-20；起点 `a17e90d4`。主工作区顺序执行，无子代理。本批只删除 app 库根13行无消费者的别名声明，未删除底层实现、类型或测试。

## 检索与处置

输入为 M0 的 [259个候选名称](../m0/logs/t22-test-exports.json)。本批对 crates/bins/scripts/packaging 中的 Rust、PowerShell、JSON、TOML、TXT 做 whole-word 检索；范围包括定义、重导出、注释及字符串。259是候选名称数，不是259个应删除的公开接口，同名方法也可能属于不同类型。

修改前13个名称已无引用，另13个名称各只出现于 app 根文件的 `as ..._for_test` 声明，没有调用者。删除后，清单为26个名称无引用、215个名称在 tests 路径中出现、18个名称只在源码中出现。后两类仍须结合 cfg、实际调用和归属判断，不能解释为233个待删除接口，也不能当成所有场景已完成审阅。

| 本批删除的别名 | 保留的实现归属 |
|---|---|
| `build_invalid_mcp_server_static_readiness_input_for_test`、`build_mcp_server_static_readiness_input_for_test` | `readiness/workflow.rs` |
| `build_path_readiness_check_for_test`、`build_prompt_context_readiness_check_for_test`、`build_shell_readiness_check_for_test` | `readiness/workflow.rs` |
| `build_skill_lifecycle_readiness_check_for_test`、`build_skill_package_catalog_readiness_check_for_test`、`build_skill_readiness_check_for_test` | `readiness/workflow.rs` |
| `run_tool_loop_bounded_frontier_for_test` | `app/services/model_loop_context.rs` |
| `run_bounded_frontier_for_test` | `session/workflow/bounded_frontier.rs` |
| `run_submit_bounded_frontier_for_test`、`resolve_llm_compaction_pressure_state_for_test` | `session/workflow/submit_prompt.rs` |
| `checkpoint_record_from_reactive_retry_decision_for_test` | `session/workflow/compression.rs` |

逐行对照确认 app 根源码恰好只删除这13行。底层函数和有消费者的输入类型／组合接口保持，未为压制 warning 增加虚假读取。移除别名后暴露的部分未使用实现 warning 留待归属审阅，不据此顺带删除实现。

一个须保留的反例是 `normalize_resource_uri_for_test`：它已经位于 `mcp/resource_read.rs` 的 cfg(test) 中，由本模块单测调用；`runtime_architecture_smoke` 仅把其名字用作源码切分边界。检索到 tests 路径不等于存在跨包函数调用。本批保留函数和该门禁。

完整当前引用及行号见 [inventory](test-export-consumer-inventory.json)，可复跑 [probe](probes/audit-test-export-consumers.ps1)：

```powershell
powershell.exe -NoProfile -ExecutionPolicy Bypass -File docs/plans/v0.24.0/evidence/m2/probes/audit-test-export-consumers.ps1 -OutputPath docs/plans/v0.24.0/evidence/m2/test-export-consumer-inventory.json
```

该命令仅为子进程指定执行策略，不修改系统设置。初次直接加载被本机执行策略阻止；一次显式启动又因 PowerShell 7 的 `$PSHOME` 下没有 `powershell.exe` 而未启动。改用 Windows PowerShell 绝对路径后 exit0，实际生成清单；这两次启动错误不计为审计或测试通过。见 [启动记录](logs/t13-unused-root-exports-launch-notes.log)。Probe不做Rust名称解析／cfg展开，也不发现M0名称集合以外的新候选。

## 核心验证与剩余出口

[修改前检索](logs/t13-unused-root-exports-before.log)记录13个无消费者根声明；[修改后检索](logs/t13-unused-root-exports-after.log)确认它们全部零引用，并核对清单分组及仅13行删除。这里是引用审计前后结果，不冒充运行时 RED→GREEN。

执行 `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default --lib --test diagnostics_runtime_smoke --no-run`，[编译日志](logs/t13-unused-root-exports-build.log) exit0，实际产出 app 单测与 diagnostics 集成两个可执行目标。这证明当前 feature/target 下这两个目标仍能编译；本批没有运行测试用例，不将编译目标数称为测试通过数。删除的是无消费者别名，底层行为／测试未改，故不重复执行此前通过的运行时场景，也不运行全量回归。

按用户要求作者自审，无子代理；删除范围、引用清单、源码／日志 SHA256 见 [manifest](unused-root-exports-manifest.json)。本批只完成第一轮候选检索和13项明确处置，T1不记完成。

下一步先审阅清单中18个仅源码命中的名称：区分 RuntimeTestBuilder 间接使用的 MCP／approval fixture、cfg(test) 内部调用，以及 metrics／skill／approval builder 的无调用包装；再按215项实际测试引用的归属族核对纯测试与组合入口，已迁移且实现未变的核心证据沿用原范围。未替代布局／跨包门禁继续保留；T1完整出口通过前不开放T2。T4.4延期，发布标志保持false。
