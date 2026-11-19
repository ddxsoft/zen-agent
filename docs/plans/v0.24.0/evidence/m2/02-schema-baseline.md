# M2-T1.3 当前审批 schema 基线

日期：2026-11-20；起点 `beef42e5`。主工作区、顺序执行、无子代理。先前 T1.1/T1.2 已在该提交中落地，未推送。

## 根因与改动

M0 曾记录三项历史 schema 测试失败；本次在当前代码重新运行同三个场景，实际为 **2 PASS / 1 FAIL**，不沿用历史失败数。唯一失败为 `scoped_approval_requests_v1` 的精确列清单，遗漏当前四列：`approver_route target_project_id owner_id project_id`。

独立源码依据是 `sqlite/team_execution.rs::install_approval_routes` 安装 route/target，`install` 安装 owner/project；`approval_authority_store.rs` 的插入与行映射实际使用这些字段。当前项目没有历史发布兼容义务，因此对齐当前开发 schema，不退回旧 DDL 或移除权限列。

仅修改 `crates/zen-agent-adapters/tests/v0200_m3_sqlite_authority.rs`：保留精确表、所有列、索引、foreign_keys、WAL、独立 authority 安装和 fenced 路径断言；在原列清单加入四列。此外用真实临时 SQLite 插入原 fixture，验证默认 route 为 self、未绑定 owner/project/target 仍 NULL，改写审批路由或目标项目被 `approval.route_immutable` 拒绝。未猜测 owner，未修改生产 schema、触发器、迁移、策略或恢复逻辑。

## 核心验证

共同参数：`cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test v0200_m3_sqlite_authority schema_ -- --test-threads=1`。

- [变更前](logs/t13-schema-red.log)：exit101，2 PASS / 1 FAIL，确认为四列清单漂移。
- [变更后](logs/t13-schema-green.log)：exit0，3 PASS；非法摘要／prepared 配对、非规范 UUID／未知枚举／时间拒绝场景保留并通过，新增 route 不可改写断言已执行。

没有全量回归，未重复 app 已通过的核心测试；适配器已有 atomic fetch_update 弃用警告不属于本批改动。源码及日志身份见 [manifest](t13-manifest.json)。

另独立执行 `--test v0200_m5_source_closure repository_process_sources_match_the_closed_allowlist -- --exact --test-threads=1`：[原始记录](logs/t13-allowlist-audit.log) 为 exit101、0 PASS / 1 FAIL，仍报 `source_closure.allowlist_drift: ToolRunner::run::std::process::Command::new#1`。这与 M0 C07-WORKER 相同；未新增白名单项、未放宽扫描器，也不把 3 项 schema PASS 抵消此失败。后续先核对文档 worker 实际构造／消费者、正常／拒绝／执行错误及宿主禁止回退保护，再决定条目归属。

## 后续边界

本次只完成 T1.3 的 schema 差异处置；跨包源码门禁和 process allowlist 仍需逐项核对。未完成的 C01/C03/C07/C10–C35 保护按 [M0 映射](../m0/06-contracts.md) 保留，不将上述 3 PASS 当作所有门禁通过或审批恢复全验收。M2-T1 父任务继续进行中，T2–T7 尚未启动，T4.4 仍延期。
