# M2-T1.3 C07 sandbox-init 登记迁移

日期：2026-11-20；起点 `54712b60`。在当前 master 顺序执行，无子代理、无全量回归；未重复 document worker 测试。本批没有修改生产 Rust、权限、平台打包或运行时逻辑。

## 调用链与登记

生产二进制 `bins/zen-agent-sandbox-init/src/main.rs` 仍调用公开 `run_bridge`；该入口将 `image_bundle=false` 委派给 `run_bridge_inner`。`run_image_bridge` 先限制 bundle 根为 `/opt/zen-agent/mcp`，再以 `image_bundle=true` 调用同一内部函数。两条路径先读并验证 Activate 帧、验证对应 bundle、调用 `WorkloadBundleManifest::command`，之后才配置进程树、清环境、配置 cwd／管道和 kill_on_drop，执行唯一 spawn。

`WorkloadBundleManifest::command` 保留逻辑 entry 匹配、受校验路径，以及直接执行／指定解释器两种构造分支，原登记的基数 2 不变。唯一 spawn 已迁到内部函数，旧 allowlist 仍登记在外层入口；因此只将 `enclosing_function` 和 `callsite_anchor` 从 `run_bridge` 更新为 `run_bridge_inner`。path、owner=module、constructor、基数 1、边界类型、操作类别、contract revision 和原动态测试目标全部保持。

新增 `sandbox_init_process_calls_match_exact_registered_boundary` 对实际 `lib.rs` 与恰好两个登记项做专门扫描；旧登记先触发反例失败，新登记后通过。原多余构造器、基数漂移、旧 owner／anchor 和未登记调用拒绝继续保留。

## 实际核心验证

共同 Cargo 参数：`--locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`；所有 harness 为 `-- --test-threads=1`。

| 记录 | 目标与实际结果 |
|---|---|
| [init-one-shot](logs/t13-init-one-shot.log) | `-p zen-agent-sandbox-init --test v0200_m2_init_contract one_shot_`：exit0，4 PASS。包含 3 项当前 Windows 真实受控子进程测试：并发 stdin/output 分帧、超限终止、等待 host 释放终止屏障；另 1 项是 quiesce→Exit→export 的源码顺序保护 |
| [init-registration-red](logs/t13-init-registration-red.log) | `-p zen-agent-adapters --test v0200_m5_source_closure sandbox_init_process_calls_match_exact_registered_boundary -- --exact --test-threads=1`：exit101，1 FAIL，旧 anchor 未匹配内部 spawn |
| [init-bundle](logs/t13-init-bundle.log) | `-p zen-agent-sandbox-init --test v0200_m2_init_contract bundle_manifest_`：exit0，2 PASS，验证 entry／解释器／依赖身份及路径逃逸、绝对路径、Windows 路径和未知字段拒绝 |
| [init-closure-final](logs/t13-init-closure-final.log) | `-p zen-agent-adapters --test v0200_m5_source_closure`：exit101，15 PASS / 1 FAIL。init 精确登记、document 专项和既有拒绝反例通过，全仓门禁继续发现下一个缺口 |

这些是当前 Windows 可执行的核心证据，**不构成 Linux 子孙退出／Team Docker／渠道现场通过**；T4.4 继续延期，未启动或修复 Docker。没有把源码顺序检查冒充 Linux 进程树验收，也没有为了登记迁移放宽停止或输出屏障要求。

## 当前缺口与下一步

全仓仍报 `source_closure.allowlist_drift: process::tokio::process::Command::new#1`，实际位于 `crates/zen-agent-adapters/src/bin/session_worker.rs`。已初查该 binary 为 image-only，`run` 要求 Linux、`/.dockerenv`、受控 cwd，并分别执行 shell 能力门禁、Git 或本地扩展分发。但通用 process 的 argv 来自这些调用者，不能沿用文档固定工具的结论直接登记。

下一步独立核对 `process`、`git_query`、`local` 和 repository bundle 的全部调用者、授权／路径／环境／输出预算／超时／终止及失败行为，再按具体调用点建立证据和登记；继续检查后续差异，不因“首个旧错误消失”宣称全仓闭合。M2-T1 与 C07 仍进行中，T2–T7 尚未启动。

作者按调用链、登记字段与测试实际分支自审，未派子代理。仅测试和 allowlist／文档变更，可单独回退，无数据处置。源码与日志身份见 [manifest](init-registration-manifest.json)。
