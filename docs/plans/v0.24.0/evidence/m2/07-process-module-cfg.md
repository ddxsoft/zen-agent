# M2-T1.3 C07 测试模块归属与进程门禁闭合

日期：2026-11-20；起点 `8fcb496a`。当前 master 顺序执行，无子代理；本批只修改扫描器及其专项测试，不改生产 Rust、allowlist、schema 或运行时权限。

## 根因及保护规则

`app/services/tool.rs` 明确以 `#[cfg(test)] mod tests;` 引入 `tool/tests.rs`；后者的 Windows junction helper 使用 cmd/mklink。旧扫描器分别解析源码文件，未传递父模块约束，因此误把此 helper 视为生产进程。另发现旧 `is_cfg_test` 使用字符串包含 test 判断，会错误排除 `cfg(not(test))`、`cfg(any(test,unix))`、`feature="test-fixtures"` 的生产候选。

新规则使用 syn AST 判断 cfg：只有 test 必须为真时才证明测试专属。all 只需任一项要求 test；any 的每项都要求 test 才可豁免。not、未知谓词和 feature 名中含 test 均不构成测试专属证明。

源码文件只在以下情况下排除：自身文件级 cfg 必须启用 test，或所有已发现的入向模块引用都明确要求 test／来自已证明测试专属的文件。沿已解析模块边迭代传递证明；未被引用的文件继续扫描，文件名叫 tests.rs 不构成豁免。普通生产模块、条件 path 或 include 引用阻止相应文件被误排除。

解析默认 name.rs／name/mod.rs、嵌套 inline 模块、字面量 path 和 cfg_attr(path) 的保守候选；显式 path 只按实际声明位置解析，不顺带豁免默认目录下的同名文件。路径越出仓库或绝对文件路径不能冒认仓库文件。include 支持字面量及 concat/env!(CARGO_MANIFEST_DIR)，不明确的 source/path 表达式报 unresolved_module_source，不能默默豁免。include 的局部 test block 本身不提供豁免证明。

这是针对发现文件的保守源码规则，不是完整 Rust 编译／宏展开／Cargo feature 解析器；原编译、依赖方向、拒绝反例与 allowlist 约束继续保留。没有按 tests.rs 文件名过滤，也没有给 cmd/mklink 新增生产白名单。

## RED→GREEN 与自审

共同参数：`cargo test --locked --offline -j1 -p zen-agent-adapters --target-dir target/v024-m1/win10-x64-rust1991/default --test v0200_m5_source_closure`，harness 为 `-- --test-threads=1`。

| 记录 | 实际结果 |
|---|---|
| [module-cfg-red](logs/t13-module-cfg-red.log) | 过滤 test_：exit101，2 PASS/3 FAIL，复现外部测试模块未继承、文件级 test cfg 丢失，以及 not(test) 被误排除 |
| [module-cfg-green](logs/t13-module-cfg-green.log) | 同过滤：exit0，5 PASS |
| [module-cfg-final](logs/t13-module-cfg-final.log) | 首次完整专项 exit0，25 PASS，包括全仓扫描；不是最终交付验证，因为随后自审发现下项边界问题 |
| [module-path-red](logs/t13-module-path-red.log) | 反例先失败：显式 fixtures.rs 声明错误地同时关联默认目录下的同名文件，可能漏扫孤立生产源码；exit101，1 FAIL |
| [module-cfg-final02](logs/t13-module-cfg-final02.log) | 修正显式路径关联并增加未知路径拒绝：exit0，27 PASS，49.94s harness；随后继续收紧绝对路径的失败行为 |
| [module-absolute-red](logs/t13-module-absolute-red.log) | 绝对模块源在本地没有对应文件时旧实现静默忽略；反例先 exit101，1 FAIL，要求 unresolved_module_source |
| [module-cfg-final03](logs/t13-module-cfg-final03.log) | 最终实现对绝对／越界模块源失败关闭：**exit0，28 PASS/0 FAIL/0 ignored**，51.69s harness；包含实际全仓生产源码与固定 allowlist 对照 |

最终场景覆盖 test 父模块／嵌套子文件、文件级 cfg、inline/all(test) 模块、混合生产引用、仅测试文件名、cfg not/any/feature、cfg_attr path、include/manifest concat、外部／越界路径、显式路径同名干扰、未知路径拒绝，以及原有 alias、macro、FFI、PTY、build.rs、基数／anchor／第三构造器拒绝。原 document、init、Session 通用及完整 Session 源码登记专项也通过。

仅因自审发现新的路径漏扫／静默忽略反例而补跑受影响专项，未执行全量 workspace 回归，也未重复未改动的 worker/init/schema 行为专项。新增图解析使全仓规则包含额外源码解析成本；本批只报告观察到的 harness 时间，不作性能改善承诺。

## 当前结论与下一步

**C07 当前源码的静态进程登记闭合通过**，不再有前几批逐个发现的未登记项。此前失败日志全部保留；此结论不代表 Linux 编译／容器执行／进程树清理／真实渠道或 T4.4 通过。

M2-T1 仍进行中。下一步按 [M0 契约映射](../m0/06-contracts.md) 核对 C01 依赖数量／snapshot 消费者和其余跨包布局保护，明确保留或替代去向；未建立等价行为／编译保护的断言不能删除，未验证目标不能记为通过。T2–T7 未启动，T4.4 仍延期、发布标志 false。

按用户要求由作者审阅，无独立子代理。可独立回退本次扫描器修正，不触及数据。最终源码与日志 SHA256 见 [manifest](process-module-cfg-manifest.json)。
