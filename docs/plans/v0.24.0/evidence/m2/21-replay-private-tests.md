# M2-T1 replay 纯测试归属

日期：2026-11-20；起点 `f79003ee`。主工作区顺序执行，无子代理。本批迁回 replay frame／projection 的11项原纯场景，保留组合消费者所需类型和实际生产调用。

## 场景、消费者与导出

| 原位置 | 新归属与等价检查 |
|---|---|
| `replay_frame_builder_smoke` 的6项场景 | `replay_frames.rs::tests`；原18处assert和3个fixture函数保持，覆盖原子分组、缺口／保护下限、重叠／非法范围／origin不匹配、空输入／饱和计量、可折叠前缀资格 |
| `replay_projection_contract_smoke` 的4项场景 | `replay_projection.rs::tests`；原7处assert和2个fixture保持，覆盖Absent／基线Legacy编码、不猜测JSON、畸形payload携可信token隔离、非法元数据拒绝、非法typed schema隔离 |
| `v0191_m5_resilience::malformed_projection_payload_is_quarantined_without_guessing` | `replay_projection.rs::resilience_tests`；原wrapper／helper的1处assert保持，另复制该场景使用的3个小型共享数据fixture，session／workspace／时间值及畸形payload原样保留 |

共11项原场景、26处assert。完整符号检索发现decoder别名除原contract目标外，还被resilience的这一个纯场景使用，所以一并内聚后才删除别名。resilience其余4项并发写入／重启／中断追赶／失败保持truth集成场景及共享fixture继续保留；本批没有重跑它们，也没有宣称新的重启／并发验证。

迁移后删除两个旧纯测试目标和7个无剩余外部消费者的根导出：

- `build_replay_frames_for_test`、`validate_frontier_prefix_for_test`、`decode_replay_projection_for_test` 三个函数alias。
- `ReplayAtomicGroupKey`、`ReplayFrameBuildError`、`ReplayFrameBuildResult`、`ReplayFrameSeed` 四个根类型重导出；类型及真实实现仍在所属模块。

`ReplayProjectionDecodeStatus`／`ReplayProjectionPayload` 仍供Frontier组合测试和support使用，保留根导出。真实prefix validator仍由 `frontier/selection.rs` 调用；真实decoder仍由 `replay.rs::prepare_bounded_submit_frontier` 调用。frame builder本身本次未检索到生产调用者，不把其纯单测解释为已接入生产重放。

活动crates/bins/scripts/packaging的Rust／PowerShell／JSON／TOML／TXT中，三个旧函数alias零引用，四个frame类型只在所属模块出现。脚本／打包清单没有两个旧目标或迁移的resilience单例过滤消费者，因此无需修改命令清单。消费旧[审计probe](probes/audit-test-export-consumers.ps1)得到当前M0候选名称计数：36项无引用、212项tests路径命中、11项仅源码命中；后11项的处置已在[证据20](20-source-only-consumer-review.md)说明。所列计数是名称定位资料，仍不等同于应删除的接口数或Rust名称／cfg解析。

## 核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-app --target-dir target/v024-m1/win10-x64-rust1991/default`；harness串行，单例另加 `--exact`。

| 日志 | 目标、结果与证明范围 |
|---|---|
| [frame RED](logs/t13-replay-frames-private-red.log) | `--lib session::workflow::replay_frames::tests::frontier_prefix_validation_accepts_only_contiguous_durable_foldable_frames`；临时跳过真实eligibility检查，原 `expect_err("protected must fail")` 发现错误放行返回Ok；exit101，0 PASS／1 FAIL |
| [decoder RED](logs/t13-replay-projection-private-red.log) | `--lib session::workflow::replay_projection::tests::deterministic_json_decodes_and_invalid_metadata_fails_closed`；临时跳过真实row metadata校验，原invalid workspace的 `is_err` 断言失败；exit101，0 PASS／1 FAIL |
| [frame GREEN](logs/t13-replay-frames-private-green.log) | 恢复真实算法后，`--lib session::workflow::replay_frames::tests`；exit0，6 PASS／0 FAIL／0 ignored |
| [decoder GREEN](logs/t13-replay-projection-private-green.log) | `--lib session::workflow::replay_projection::`；exit0，5 PASS／0 FAIL／0 ignored，包含resilience迁回场景 |
| [bounded submit component](logs/t13-replay-submit-component.log) | `--test v0191_m4_submit_prompt_e2e bounded_submit_freezes_pre_user_target_without_unbounded_replay`；exit0，1 PASS；实际prepare函数经decoder的Absent分支冻结pre-user target，summary调用一次、无全历史读取，后续append不改变冻结target |
| [保留resilience目标编译](logs/t13-replay-resilience-build.log) | `--test v0191_m5_resilience --no-run`；exit0，实际生成可执行目标，检查移走纯场景和清理import后其余4项仍可编译；未运行这4项，不增加测试通过数 |

最终12项独立核心场景通过。两次RED均为实际断言失败，变异已恢复；组合场景使用Port spy，不宣称完整模型／数据库／RPC现场，也不扩大为所有payload的端到端隔离证明。原生产算法全文保持，selection与bounded submit生产调用未改，所以不重复此前未变的Frontier／mapper／C07／HTTP fixture等验证，不运行全量回归。

原函数体／fixture与迁移参考逐条对照；两个实现文件的生产前缀与原源码相同；resilience其余全文与“只删除该纯场景／helper并清理对应import”的格式化参考相同。定向rustfmt及whitespace检查通过。移除根导出后暴露的frame builder未使用warning保留，未增加虚假读取或隐瞒未接线现状。源码、日志、消费者去向及SHA256见 [manifest](replay-private-manifest.json)。按用户要求作者自审，无子代理。

本项完成，T1仍进行中。下一步审阅Frontier store／semantic breaker的纯测试消费者，再核对其余归属与完整出口；未替代布局／跨包门禁保留，T2未开放。T4.4延期，`implementation_complete`／`release_ready`保持false。
