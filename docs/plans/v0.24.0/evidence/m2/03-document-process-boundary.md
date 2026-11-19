# M2-T1.3 C07 文档 worker 进程边界

日期：2026-11-20；起点 `ff64e724`。主工作区、顺序执行、无子代理；仅定向核心测试。此包修复文档 worker 登记缺口，**C07 全仓门禁与 M2-T1 仍未完成**。

## 生产消费者与最小改动

`zen-agent-document-worker/src/main.rs` 创建 `ProcessRunner` 并调用 `render`；文档镜像将 typst/Poppler 和字体装入 `/opt/document`，以非 root、固定 worker 入口运行。`document_delivery/engine.rs` 仍通过执行 Port，先校验输入和引擎身份，取消／审批等待不调度 worker，不可信产物不发布，未知清理结果保持阻塞。未修改这些执行或授权边界。

原 `ToolRunner::run` 内有固定命令构造与 spawn，但旧 allowlist 只覆盖 Docker control 和 sandbox-init，漏了文档 worker。将已有命令构造提取到私有 `document_tool_command`，清环境动作提取为私有 `configure_document_environment`；无新增生产公开 API、manifest 依赖、可执行程序、参数选项或宿主回退。`Tool` 仍只有五类：typst、pdfinfo、pdffonts、pdftotext、pdftoppm。绝对程序路径、独立参数、清环境后三个允许变量、stdin=null／stdout+stderr 管道、页码 1..20 保持。30 秒总 deadline、64KiB 日志限制、Unix 进程组、终止及回收逻辑原样保留。

新 allowlist 只登记 `render.rs` 两个调用点：module 的 `document_tool_command::std::process::Command::new#1`、ProcessRunner 的 `ToolRunner::run::std::process::Command::spawn#1`，基数均 1；绑定 `document_worker / fixed_document_conversion / v0.24.0-m2-document-fixed-tools-v1` 和实际测试目标。未登记任意路径或额外构造器。

## 等价保护与实际结果

共同参数：`cargo test --locked --offline -j1 --target-dir target/v024-m1/win10-x64-rust1991/default`；所有 harness 使用 `-- --test-threads=1`。

| 记录 | 目标与实际结果 |
|---|---|
| [worker-red](logs/t13-worker-red.log) | 新私有命令边界测试先加入，缺少函数导致编译 exit101；不是行为失败 |
| [worker-green](logs/t13-worker-green.log) | PowerShell Stop 模式把 Cargo 编译 stderr 当异常，命令中止；不计测试结果 |
| [worker-green02](logs/t13-worker-green02.log)、[green03](logs/t13-worker-green03.log) | 测试曾依赖 Command 的 Debug 显示环境清除，Windows Debug 不显示；该断言已由真实子进程检查替代，未放宽环境要求 |
| [env-red](logs/t13-worker-env-red.log) | 临时删除 env_clear，真实子进程继承秘密／PATH 导致父测试失败，exit101；随后恢复生产实现 |
| [worker-final](logs/t13-worker-final.log) | 一次恢复后的子进程检查仍失败；当时父断言未打印 stderr，不能确定根因，不计通过 |
| [env-diagnostic](logs/t13-worker-env-diagnostic.log) | 补充子进程 stderr 诊断并重新编译，真实子进程检查 PASS；生产环境配置未进一步修改 |
| [worker-final02](logs/t13-worker-final02.log) | `-p zen-agent-document-worker --lib --test v0222_worker_render --test v0222_worker_contract`：exit0，4+3+5 harness PASS。四项单测包含一个普通 harness 下直接返回的子进程 probe，不能将其单独算有效覆盖；真实父测试要求子进程成功及验证标记 |
| [closure-final](logs/t13-closure-final.log) | 旧扫描器将所有方法 spawn 标记为 Tokio，导致登记 std spawn 后仍失败，12 PASS/1 FAIL |
| [spawn-identity-red](logs/t13-spawn-identity-red.log) | 显式 std Command 导入反例先 FAIL，证明扫描器标签错误 |
| [closure-final02](logs/t13-closure-final02.log) | 修正显式 std Command 导入的 spawn 标签后：13 PASS/1 FAIL。既有 alias／macro／FFI／PTY／build.rs／第三构造器／基数漂移拒绝仍通过；全仓扫描推进到下一个未登记点 |
| [document-closure](logs/t13-document-closure.log) | 仅截取文档 worker 的两个真实登记项，对实际源码执行 scanner：1 PASS，无多余／缺失调用点 |

固定 argv 测试覆盖五类命令及带分号的路径，验证路径仍是单个参数；页码拒绝覆盖 0、21、u16::MAX，并保留 1 和 20。真实测试子进程验证预先注入的秘密及不可信 PATH 被清除。渲染集成使用受控 ToolRunner，覆盖成功调用顺序、转换失败／缺失预览、半成品清理及已验证 PDF 保留；不冒充真实 typst／Poppler 执行或 Linux 子孙退出覆盖。

## 扫描器与未完成项

扫描器仅修正文件显式 `use std::process::Command` 时的方法 spawn 标签；不删除任何被发现的调用点，不放宽 owner/path/anchor/cardinality 检查，也不将其称为完整 Rust 类型／feature 分析。无可证明类型的原保守扫描规则继续保留。

本次全仓仍 FAIL，当前首个差异变为 `run_bridge_inner::tokio::process::Command::spawn#1`，位于 sandbox-init。`run_bridge` 已委派给内部函数，旧登记仍锁定旧函数名。下一步须独立审阅该调用链、现平台与动态测试后迁移登记；还须继续发现后续差异，不能把“首个旧错误消失”称为全仓闭合。T4.4 仍延期，未启动 Docker、未作 Linux／Team／真实渠道可用声明。

作者自审程序／argv／环境迁移和实际入出调用者；生产默认权限与故障回退不变。可回退本批代码／登记，无数据迁移。最终源码及原始日志 SHA256 见 [manifest](document-process-manifest.json)。
