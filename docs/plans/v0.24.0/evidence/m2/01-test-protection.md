# M2-T1 首批测试保护

执行起点 `a55d9019`。当前主工作区顺序执行，无子代理；仅核心测试。M2-T1 **进行中**，T1.1/T1.2 已交付；T1.3 的其余门禁、历史 schema fixture 差异尚未处理，不开放 T2。M1 T4.4 仍延期。

## 旧断言、消费者与替代保护

| 输入／消费者 | 本批处理 | 保留范围 |
|---|---|---|
| `diagnostics_runtime_smoke::context_diagnostics_do_not_expose_raw_secret_like_values` | 原秘密字符串与 REDACTED 断言迁至 `session/workflow/prompt_sanitization.rs::tests`，直接调用私有函数 | 诊断公共入口 `context_planning_shadow_diagnostics_expose_only_bounded_summary` 实际执行 |
| `v0201_memory_reliability_smoke` 的 bearer 幂等、structured/spaced 纯测试 | 八种 JSON／空白／引号／Unicode 输入、幂等和普通文本保留断言原样迁回同模块 | 三项 `redaction_` 公共调用场景保留并实际执行，包含历史正文读取、写入／证据／模型边界 |
| `sanitize_context_diagnostic_note_for_test` | 两个测试文件是全部消费者，迁完后删除 wrapper 与 lib 重导出；全仓 crates/bins 引用为零 | 生产私有脱敏调用链与函数签名不变 |
| C04 SQLite 依赖方向 helper | 从 composition 直接子文件扫描扩展为所属模块递归扫描，覆盖 `name.rs` 与 `name/mod.rs`；深层别名引用反例先红后绿 | 原根文件、workspace、服务约束继续执行；未删旧断言 |
| C04/C05 service→facade／完整容器 | 新增扫描所有 services 模块的专门规则，拒绝 ZenAgentApp、SessionRuntimeAppService、RuntimeDependencyHandles、RuntimeCoordinator、RuntimeServices；嵌套 alias 反例 | 原 object-safe、Send-safe、公共 API、显式服务列表约束保留 |
| C01/C03/C06/C07/C10–C35 其余门禁 | 沿用 [M0 映射](../m0/06-contracts.md)，本批不退役 | dependency_count 及 snapshot 仍有消费者；CLI/TUI/allowlist/RPC/渠道平台规则原样保留，不能由本批测试推定其已通过 |

## 实际命令与结果

命令共用 `cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`，追加下表目标及 `-- --test-threads=1`；单例命令另有 `--exact`。日志为 PowerShell 重定向的 UTF-16LE。

| 日志 | 追加目标／过滤 | 实际结果 |
|---|---|---|
| [t11-red](logs/t11-red.log) | `--lib session::workflow::prompt_sanitization::tests` | exit101，0/3；临时将私有 sanitizer 替换成 `value.to_owned()`，三项断言均捕获泄露／错误；随后恢复，未提交变异实现 |
| [t11-unit-green](logs/t11-unit-green.log) | 同上 | exit0，3 PASS |
| [t11-memory-green](logs/t11-memory-green.log) | `--test v0201_memory_reliability_smoke redaction_` | exit0，3 PASS |
| [t11-diagnostics-green](logs/t11-diagnostics-green.log) | `--test diagnostics_runtime_smoke context_planning_shadow_diagnostics_expose_only_bounded_summary` | exit0，1 PASS |
| [t12-guard-red](logs/t12-guard-red.log) | `--test runtime_architecture_smoke v024_sqlite_dependency_guard_rejects_deeply_nested_production_modules` | exit101，1 FAIL；旧 helper 未拒绝深层 SQLite 引用 |
| [t12-guards-green](logs/t12-guards-green.log) | `--test runtime_architecture_smoke dependency_guard` | exit0，3 PASS；中间结果 |
| [t12-services-green](logs/t12-services-green.log) | `--test runtime_architecture_smoke v024_app_services_do_not_depend_on_facade_or_full_container` | **exit101**，最初 fixture 错把目录模块当 services.rs；实际为 services/mod.rs，已修正，不计通过 |
| [t12-new-guards-green](logs/t12-new-guards-green.log) | `--test runtime_architecture_smoke v024_` | exit0，3 PASS；中间结果 |
| [t12-sqlite-green](logs/t12-sqlite-green.log) | `--test runtime_architecture_smoke sqlite_` | **exit101**，2 PASS/1 FAIL；递归将明确 cfg(test) 声明的 tool/tests.rs 当生产，已修正 |
| [t12-sqlite-final-green](logs/t12-sqlite-final-green.log) | 同上 | exit0，3 PASS：旧反例、深层反例、原生产 SQLite 约束 |
| [t12-v024-final-green](logs/t12-v024-final-green.log) | `--test runtime_architecture_smoke v024_` | exit0，4 PASS：真实服务边界、嵌套 alias、深层 SQLite、test sidecar 声明规则 |

最终去重有效核心场景 **13 项**：脱敏 7 项、依赖保护 6 项；重复过滤命中的深层 SQLite 不重复计数。未运行全量回归或 Linux／Docker。

## 范围、审查与下一步

依赖规则沿用保守文本检查，不是 Rust AST／名称解析。每个文件的尾部 `#[cfg(test)]` 模块及根模块显式声明的测试 sidecar 不参与生产扫描；仅名为 tests.rs 不获豁免。反例证明测试 sidecar 排除后深层生产文件仍受检查。复杂 cfg、宏生成引用或后续命名变化须扩展规则，不能据此移除现有编译／Cargo 保护。

作者按原输入、断言、消费者和生产差异自审；依用户要求未派独立审查代理。本批没有生产行为、schema、依赖 manifest、协议或默认开关变更。可逐提交回退测试组织变化，不触及数据。

下一步 T1.3：处置 `v0200_m3_sqlite_authority` 三项基线差异及跨包门禁消费者；保护未等价接替前不删除布局／计数断言，不将本批记为 M2-T1 完成。源码／日志身份见 [manifest](manifest.json)。
