# M0-T2.2 跨包契约门禁与等价保护

基线 `d8b73c7f`，产品源码仍与 `fa72497c` 相同；环境与配方见 01。按 app→adapters→CLI→TUI→service 顺序执行，默认 feature、test profile、专用 target-dir、`--locked --offline --no-fail-fast -j1 -- --test-threads=1`。本包登记现状和后续保护，不删除断言或调整 allowlist。

## 运行结果

| 批次 / 目标 | 实际状态 |
|---|---|
| t22-app / runtime_architecture_smoke | PASS：232 passed / 0 failed / 1 ignored；7.73s harness，25.507s 命令 |
| t22-adapters / v0200_m5_source_closure | FAIL：12 passed / 1 failed / 0 ignored；10.58s harness，14.843s 命令 |
| t22-cli / 三个指定目标 | PASS：canonical 3、dispatch 8、validator 1，均0 failed/ignored；命令685.249s |
| t22-tui / 两个指定目标 | PASS：crate boundary 2、retirement 1，均0 failed/ignored；命令278.841s |
| t22-service / grpc_smoke | FAIL：115 passed / 28 failed / 0 ignored；902.46s harness，941.154s 命令 |

app ignored：`legacy_core_runtime_method_bodies_are_removed_after_m2`，源码理由是等待 M2 coordinator switch 清除旧 core 方法体。另有42个测试在旧 facade 已删除时直接 return；当前 `src/session_runtime.rs` 确实不存在，它们的 harness PASS 不证明旧分支断言被执行。词法清单单独标记 `legacy_facade_early_return`，需结合 `legacy_facade_deleted()` 的存在检查理解。

## 全量定位与使用规则

扩展扫描 `rg -n 'include_str!|read_to_string|include_bytes!|allowlist' crates bins -g '*.rs'` 实际 exit0，881 行、274 个 Rust 文件。原始记录见 [t22-expanded-scan](logs/t22-expanded-scan.json)，[逐命中映射](logs/t22-expanded-map.json) 给出文件、行号、所在测试与 C 类保留规则。命中可能是运行时配置/安全资料读取、fixture、文件行为断言或源码门禁，不能统一判为脆弱测试。

[门禁词法清单](logs/t22-gates-inventory.json) 枚举指定 8 文件的 404 个测试函数和 1,926 处 assertion 起始位置，含源码 SHA256、函数行、断言行与下表 mapping_id。每个断言继承所属测试的映射；同一测试中的数值/布局与安全职责按下表拆开保护。C06/C22 是明确保留现有断言的默认项，不提供批量退役许可。词法扫描不是 Rust AST、条件编译分析或运行覆盖证明。

顺序要求：**新保护先加入并以真实失败/成功验证→同时运行新旧门禁和原行为集成目标→审查职责、feature、平台及旧消费者→才在归属任务调整对应布局断言**。安全、依赖方向和公共 API 的含义继续保留。任何尚未映射的新增命中按保留处理，不能据本表直接删除。

## 指定门禁的逐类映射

| ID / 文件与具体函数或断言 | 类别与原职责 / 候选变更 | 等价保护的入口、输入与精确断言 | 归属 / 先后顺序 |
|---|---|---|---|
| C01 / app `runtime_service_dependency_counts_match_m1_design`；`channel_service_dependency_count_includes_transport_registry`；facade line_count/entry_convergence 系列 | 固定数字与布局；前者冻结 session=7、task=13、tool=23 等，后者字符串12；聚合 Port 后数字会改变 | 正常会话提交→工具调用→任务读取，计数仓储各业务写入恰好一次，事件顺序/任务结果一致；独立注入 memory/vector 替身仍可替换。跨服务共享句柄用身份与行为证明，不以新数字替换旧数字。行数只作为历史测量 | M2-T1/T3/T4；行为和事务保护先落地，数字/文件数随后逐条评估 |
| C03 / app `v0191_m2_frontier_planner_is_pure_and_not_product_wired` | 混合：planner/materialize 禁 `.await`、模型、时钟、UUID 是纯函数边界；submit/tool_loop 禁 plan_frontier 字符串是历史接线冻结 | 相同冻结历史和参数两次规划得到相同结果，不调用模型/存储/时钟；R01 的真实 submit 与 tool-loop 阈值前后捕获实际模型上下文，早期约束/P314/受保护后缀保留。新接线允许改变历史否定字符串，纯函数保护继续 | M1-T1、M2-T1；R01 先通过，再调整接线冻结部分 |
| C03 / app `v0191_m3_frontier_commit_is_bounded_and_not_product_wired` | 混合：不依赖模型/随机时钟、MAX_CONFLICT_RECOMPUTES=2 是有界恢复；生产禁 commit 字符串是历史布局 | 两次冲突后停止重算、胜者已覆盖 frozen target 时不再加载；提交失败保持原上下文，隔离 SQLite 校验原子提交/恢复。R01 实际入口覆盖成功/降级/重启 | M1-T1、M2-T1；保留有界语义，接线断言随新行为测试调整 |
| C04 / app coordinator 禁 store import、`v0231_s1_app_services_and_workspace_do_not_depend_on_sqlite_runtime_state_store`、`sqlite_dependency_guard_checks_submodules_after_root_tests` | 依赖方向；防止领域服务反向读具体 SQLite/完整容器 | Cargo metadata 按 target/feature 检查允许边，源码递归检查子模块，加入嵌套 SQLite 引用反例仍被拒；事务回归使用实际 SQLite 注入故障并检查无部分写。聚合接口不让业务层获取具体 pool | M2-T1/T3/T4；保留方向门禁，不能以行为测试替代禁止依赖 |
| C05 / app object-safe traits、Send-safe executor、public API 禁旧 facade | 公共 API、可替换性及并发边界；既有编译契约 | 对支持配方编译 dyn Port/替身实现与 spawned submit future；原公开会话/任务/工具入口集成测试继续编译运行，禁止重新引入旧 facade。API 兼容变化须有消费者迁移表 | M2-T1/T3；编译契约和消费者先迁移，不直接隐藏仍被 integration 使用的 API |
| C06 / app 其余架构测试，含 `turn_service_has_bounded_prompt_context_sources_dependency`、`runtime_services_store_shareable_arc_handles` 与大量 session/service forwarding 断言 | 默认保留；其中含委派布局、真实装配、只读来源、权限与事件职责，不能按 contains 一概删除 | 触及某符号时，以原函数/断言行清单为核对单位：输入授权/越权/缺失 session，检查只读源无写、外部模型/工具未被误调用、调用计数一次、结果/错误/事件保持；涉及原子性另外用实际 SQLite 回滚。未受影响断言原样保留 | M2-T1/T3/T4；先按方法核实共同消费者/事务/生命周期，03 未确认的聚合不获授权 |
| C07 / adapters source_closure 全13函数；process allowlist 的 path/owner/function/anchor/cardinality | 安全闭合及扫描器反例；路径可变，未注册进程不可放行 | 保留 direct/multiline/alias/macro/FFI/PTY/build.rs/第三构造器等拒绝反例；移动后按真实函数与调用数量重建条目，生产 descriptor→admission→正常/拒绝/执行错误回归同时检查，无后端零执行且无宿主回退 | M2-T1/T2/T7；动态保护与完整闭合检查先通过，才更新精确 path/anchor |
| C10 / CLI dispatch 除 C11/C12 的函数；main facade、无 format helper/RPC、canonical chain | 混合：derive/main 文件归属是布局；output 不发 RPC、dispatch 不乱改输出是职责 | 相同 canonical 请求经 fake client 只发送一次 RPC；format/output 单测用禁止 RPC 的计数替身并检查零调用；root 长短帮助、结构化输出和退出码一致。只调整具体文件/符号布局 | M2-T1/T7；保留职责，迁移入口消费者后改路径冻结 |
| C11 / CLI `only_root_input_capture_may_probe_terminal_or_read_stdin` | 输入边界及阻塞风险，非纯布局 | 实进程提供管道/TTY 输入、EOF、each-line、无输入；请求数/顺序正确且退出有界；递归源码 guard 仍拒绝 handlers 私读 stdin/IsTerminal | M2-T1、M3-T6；管道/TTY 与源边界同时保留 |
| C12 / CLI `m2_root_responsibilities_match_fixture` 的 root-boundary.txt | fixture 同时冻结 `entry.rs`、Cli::parse、Command::Completions、`zen-cli-runtime` 等 | 实进程 root/nested help、补全、配置错误、serve/shutdown、工具循环；支持平台/profile 下检查退出码/内容/崩溃。栈实验需比较当前16MiB与默认栈并具备回退；fixture 其余输入/输出职责保留 | M2-T1、M3-T6；默认栈证据充分后才修改字符串，不在 M0 移除配置 |
| C13 / CLI canonical_execution 三函数 | 无旧根命令回退，防止双重规范化/重复调度 | 对 conversation/session/task/resource/ops/config 代表命令捕获 canonical enum 和一次 dispatch/RPC；废弃 root spelling 按既有兼容契约返回明确错误，不进入第二套业务路径 | M2-T1/T7；新行为断言先行，负向禁回退继续保留 |
| C14 / CLI `validator_preserves_the_required_serial_gate_contract` | 发布流程：14条命令顺序、jobs=1、非零发现、7项检查/restore_failure；版本/脚本文本是布局 | 实际校验器对少量受控 fixture：零发现失败、任一检查失败整体失败、restore_failure可见且退出非0；结构化记录串行顺序，禁止并行执行；保留安全/产物身份/PTY恢复检查 | M2-T1/T2；校验器有行为覆盖后调整文本/版本冻结 |
| C15 / TUI `workspace_contains_one_way_tui_app_crate_dependency`、`library_launch_delegates_once_without_embedding_terminal_or_subprocess_internals` | 混合包路径/manifest 字符串与单向依赖、单次启动 | Cargo normal 图拒绝 TUI app→service/app/adapters/core/CLI/transport 的反向边，dev fixture 单列；同一 launch 请求只进入一个 TUI runtime，异常/退出均还原终端，无额外子进程 | M2-T1/T2；先图规则与启动/恢复，包路径后改 |
| C16 / TUI `library_is_a_single_app_facade_and_legacy_runtime_is_absent` | 退役兼容入口与目录冻结 | 旧 `--ui/--view` 仍 usage exit2、stdout空；支持入口只启动一次、退出还原 raw/alternate screen，不重新引入旧运行时。合并包时仅调整目录归属项 | M2-T1/T2；消费者与真实终端回归先于包退役 |
| C20 / service `v0231_s1_grpc_modules_stay_under_line_ceiling` | root/子模块<2200行且子模块≥8，纯布局数字 | 公共 RPC 集逐项保留 route、身份/owner、状态码、分页/游标/取消/流、Wire 脱敏与未知值；在相同支持配方运行 grpc_smoke 与 Team/Mobile 集。模块数量不成为业务质量目标 | M2-T1、M3-T4；协议/授权门禁先保留，布局限制可单独退役 |
| C21 / service grpc 的 mapping_only 类函数 | transport 不 inline SQL/业务/模型，字段映射有界 | Fake app 输入快照与调用计数，RPC调用一次正确 owner/use case、字段/错误码完整；未知枚举保留、敏感正文不出 operator Wire；Cargo/源码方向约束继续阻止 transport 绕过 app | M2-T1、M3-T4；不能只为合文件删除业务隔离保护 |
| C22 / service 其余 RPC 行为测试 | 默认保留全部已有输入/输出断言；不作为源码冻结退役候选 | 文件拆合后按原函数继续执行实际 RPC/存储/fixture场景；保留拒绝、幂等、错误/取消/分页和权限断言；fixture 初始化失败须先修前置，不能把未到达断言称为覆盖 | M2-T1、M3-T4/T5；整条调用链仍需原集成目标 |

## 当前 allowlist 失败与阻塞

`repository_process_sources_match_the_closed_allowlist` 在 test:236 实际报 `source_closure.allowlist_drift: ToolRunner::run::std::process::Command::new#1`。扫描器按路径/函数/constructor 建组，未登记项立即报错；它只报告首个差异，不证明其余路径已闭合。

定位为 `bins/zen-agent-document-worker/src/render.rs:245` 的 `impl ToolRunner for ProcessRunner::run`，约260行构造 `/opt/document/{typst,pdfinfo,pdffonts,pdftotext,pdftoppm}` 进程并清空环境、使用固定参数。当前 allowlist 仅列 Docker control 与 sandbox-init，未覆盖该 worker 路径。`ToolRunner` 是扫描器表示 impl trait 的 owner 名称，不等同于文件中存在 `struct ToolRunner`。

**风险 C07-WORKER：未完成进程闭合审查。** 固定路径/参数是静态事实，不证明镜像/descriptor/admission/资源限制及失败路径已验证。M2-T7 必须核对实际 worker 镜像、验证入口、拒绝/超时/输出预算/进程树收束，再以准确边界登记；不得仅添加 allowlist 条目消除红测。M0 保留完整失败与现有扫描器。

## 扩展扫描发现的相关门禁

| ID / 相关文件与断言 | 含义与处理 / 新保护 | 归属 |
|---|---|---|
| C30 / ACP boundary_smoke 及 v0_15_2_m1…m5、v0_15_3；TUI-app/presentation dependency_boundary_smoke | normal/dev 依赖、SDK transport、无直接存储/原始 payload、bounded queue、纯呈现保留；替换 manifest 文本时先用 normal/all/feature 图规则及嵌套源码反例。队列超载/背压/取消、输出脱敏/可见区渲染仍需行为测试 | M2-T1/T2、M3-T6 |
| C31 / CLI cli_output_boundary_smoke、cli_v0_18_4_source_contract、tui_retirement_contract、presentation_security | stdout/stderr/exit 归入口、canonical 输出、旧UI flags拒绝与安全投影不能删除。新入口统一 OutputSink 与一次 exit转换；管道/JSON/错误输出必须保持，旧flag实进程仍exit2 | M2-T1/T7、M3-T6 |
| C32 / sandbox-init v0200_m2_init_contract；adapters Docker control/prepare/seam/snapshot contracts | ELF架构/依赖、bundle入口/解释器、路径逃逸与未知字段拒绝、protocol v2 exit2、无 docker/sh-c、quiesce→Exit→export barrier 顺序保留。替换 source contains 必须有镜像内真实进程/子孙退出和导出屏障断言，Windows静态测试不代替Linux执行 | M2-T1/T2/T7 |
| C33 / service v0200_m0_artifact_identity、v0192_m6/phase1/phase5/release_closure 各历史目标；CLI workspace_format_gate_contract | 包/lock/脚本/部署身份冻结先判断历史资料与当前发布职责；M0保留0.20.0-alpha.1。发布时逐成员/产物/镜像身份一致，非零发现与格式失败仍阻止发布；历史文档不自动成为当前支持承诺 | M2-T1/T2；版本升级须独立授权与验证 |
| C34 / app docs_contract、unified_ingress_contract；CLI skill_authoring/skill_daily 边界；domain Wire/security contracts | 存在路径可能是布局，授权/无宿主执行/正文脱敏/未知值/预算均保留。用真实调用入口、计数替身和坏输入证明拒绝/无副作用，再改文本；不按文本测试统一归脆弱 | M1-T1/T2、M2-T1/T5/T7 |
| C35 / 其余配置/SQL/安全资源 include_str/include_bytes、fixture、实际文件读写断言 | 配置解析/schema/签名/安全资料不是源码布局；保留格式验证和拒绝。fixture是输入，文件内容相等是行为。扩展扫描只是定位，不授权删除生产读取与资源 | 对应原领域任务；受影响前逐项审阅 |

这组扩展目标本包做源码审阅与映射，没有全部追加运行；指定8目标的实际执行见首表。后续改动哪个目标就运行该目标和对应领域集，不把未运行扩展集宣称通过。

## *_for_test 消费者与迁回位置

[259个候选符号清单](logs/t22-test-exports.json) 按符号名称聚合声明/alias位置、每个命中文件/首行/次数、integration消费者与待cfg审阅的src引用。同名符号还需按模块解析，引用清单不是Rust语义解析结果。别名候选不等于新增public API，src引用可能是重导出/单元测试/生产调用；必须检查cfg与父模块，不能由命中数量推断生产零消费者。alias 的 unit_test_owner 留空，由下表定位真正实现。

| 符号族 / 现有 integration 消费者 | 迁回 cfg(test) 的后续位置及保留集成验证 |
|---|---|
| reduce_tool_output_projection_for_test / compression_recovery_smoke | app/session/reduction 模块单元测试；投影策略实际在 adapters/tools/output_compactor，纯投影反例放该模块单元测试。保留 compression 与实际工具循环，经公共提交入口验证上下文/原文分离 |
| recall_memory_on_demand_for_test / memory_context_smoke、tool_registry_runtime_smoke、v0223_semantic_memory | memory workflow/projector 单元测试可同模块调用；当前 facade wrapper 在 memory/service.rs。保留模型工具入口与可信 session 的 integration，授权正文/引用、跨owner/workspace、撤权拒绝由 M1-T2 补齐 |
| runtime_architecture_snapshot_for_test / runtime_architecture_smoke、runtime_wiring_smoke、session_skill_state_smoke、service mobile_http_smoke | app/runtime.rs 的结构快照单测；跨HTTP/gRPC共享 runtime 与单 gate 的集成断言先改为公共可观察行为/共享装配证据。不得为了 cfg(test) 丢掉跨 crate 消费者 |
| plan_frontier_for_test / frontier_planner_smoke、frontier_candidate_validation_smoke | 真正实现 session/workflow/frontier/planner.rs；纯规划/候选反例转模块单测，保留 R01 公共 submit/tool-loop/重启 integration |
| prepare_semantic_request_for_test / v0192_m5_semantic_preflight_smoke | session/workflow/semantic_fold/preflight.rs 单元测试；保留真实入口隐私/预算/失败降级集成，模型 mock/live 等级分列 |
| build_memory_quality_snapshot_from_rows_for_test / diagnostics_runtime_smoke | app/services/memory.rs 的 pure snapshot 单元测试；保留 operator RPC metadata-only 与脱敏 integration |
| map_local_ecosystem_snapshot_for_test / service grpc_smoke | grpc/ecosystem_event_mappers.rs 模块单测；grpc_smoke 经实际 RPC 保留映射/错误/未知字段与安全断言 |
| 清单中其余函数候选 | 实现文件的 cfg(test) 子模块作为单元归属；每个 consumers 文件逐一迁移或改用公共入口。alias先找真实实现；有src正常消费者或跨crate集成尚未替代时，保留当前能力，不先隐藏导出 |

M2-T1 每次迁移同时跑 `cargo test -p <原包> --lib <对应模块过滤>`（确认非零用例）及清单里的原行为 integration targets；跨crate消费者也必须继续编译/运行。M0没有移动测试、扩大公开API或把既有红测改绿。

## 核对与限制

inventory 首次因 CommonJS 的 `exports` 已有绑定报语法错误；改名后语法检查及运行成功，原 t22-inventory 日志保留为 TOOL_ERROR。后续清单补入映射ID、alias归属未定与 facade早退标记；最终记录以最后一版 inventory 命令为准。源码清单用于定位，退役决策由上表及归属任务的实际新保护决定。

最终清单由 [t22-inventory-final](logs/t22-inventory-final.json) 生成，包含脚本 SHA256。原始命令均保存在同名 JSON/log；各批 default 配方分别采集，不把 workspace feature 统一结果当作独立发包验证。

## 全部失败的观察与处置

[t22-failures.json](logs/t22-failures.json) 逐名保存全部29项的原始错误和分类；这些都是实际 FAIL。下表分组用于定位，不将未到达的业务/安全断言算作已验证。

| 类别 / 数量 | 实际错误与源码核对 | 后续保护与归属 |
|---|---|---|
| process_closure_review / 1 | document worker 的未登记构造器，见 C07-WORKER | M2-T1/T7；先闭合实际执行安全边界，保留扫描拒绝 |
| fenced_path_fixture / 18 | SQLite code526 unable to open database file；涉及 memory、canary、channel、approval restart、diagnostics 等。service 已将 configured file 变为 fenced 目录，测试随后仍按普通 SQLite 文件连接 | M2-T1/T6、M0-T3.2；通过已初始化的真实仓储/服务入口准备数据，或明确解析受校验的 fenced layout，保留 epoch 和所有权检查。不得把目录路径问题概括成权限缺失，或恢复无 fencing 的产品连接 |
| explicit_auth_config_fixture / 6 | auth.mode must explicitly select team_enforced or local_dev_single_user；旧 fixture 重写 service.json 没有 auth 字段，如 spawn_service_with_openai_compatible_profile | M2-T1/T7、M3-T5；测试显式选择所测模式、提供对应身份，继续保留缺失模式拒绝。不能改默认鉴权取得通过 |
| bridge_auth_precondition / 1 | channeld_feishu_callback_bridge_rejects_oversized_body_without_logging_payload 返回 Unauthenticated / channel bridge credential unavailable | M1-T4、M2-T7；先提供受控桥接身份再验证 oversized 拒绝/不泄露；无凭据仍必须拒绝，现有 oversized 断言尚未到达 |
| no_verified_backend / 1 | grpc_approval_safety_and_remembered_approvals_smoke 返回 Internal / sandbox.backend_unavailable | M2-T6/T7；分开无后端拒绝与已验证后端审批路径。保留无宿主回退，不能宣称本用例已证明 remembered approval 行为 |
| catalog_cardinality_freeze / 1 | grpc_session_diagnostics_returns_tool_catalog_metadata:7770，registered_tool_count 实际25、期望21 | M2-T1/T7；校验数量与唯一目录项一致、配置允许的 descriptor 集、model_visible/availability/visibility_reason 关系；保留 setup_needed Git 工具不可见、安全字段和禁宿主回退断言。不能仅改21为25 |
| health_startup_unresolved / 1 | mcp_registry_apply_maps_redacted_cas_conflict 返回 grpc test server did not become healthy in time；尚未到 CAS conflict/脱敏断言 | M2-T1/T7；保留未验证状态。启动 helper 应在后续任务有总 deadline、每次连接/RPC deadline，并传播 server_task 的初始化错误；本包不猜测完整根因，不延长时间或忽略目标 |

数据库代表用例 `grpc_memory_quality_round_trip_is_metadata_only` 的 `RUST_BACKTRACE=1` 复跑见 [t22-grpc-db-r01](logs/t22-grpc-db-r01.json)：0 passed / 1 failed / 142 filtered，堆栈为普通 `SqliteRuntimeStateStore::connect`→runtime_builder→RuntimeTestBuilder::build_with_chat_model→build_memory_aware。源码 runtime_builder:1405 在显式 test handoff 存在时使用普通 connect；test builder:427 注入独立内存审批替身。该测试装配不能直接把生产 fenced 配置路径当旧文件打开，也不等于真实 embedding 或 quality projector 已失败。

进程闭合独立复跑 [t22-closure-r01](logs/t22-closure-r01.json) 仍 0/1、12 filtered；就绪用例在全新测试进程的 [t22-grpc-health-r01](logs/t22-grpc-health-r01.json) 仍 0/1、142 filtered，harness83.43s。后者并非只在大套件内出现的瞬时失败，完整原因仍待定位。原始404例统计不累加这三次复跑。

## 本包验收

[verify-contracts.ps1](probes/verify-contracts.ps1) 重新读取8个目标的实际汇总，逐文件核对发现数量与SHA256，结果见 [t22-results-audit.json](logs/t22-results-audit.json)；[t22-verification](logs/t22-verification.json) exit0。结果为 **374 passed / 29 failed / 1 ignored，共404例**，另记42个历史 guard 早退，不以静态1,926处断言数量冒充执行覆盖。

指定门禁、扩展命中、测试导出消费者与后续保护已建档；当前旧保护全部保留。C07-WORKER和未完成的RPC/迁移/鉴权场景继续作为受影响实现的前置风险；文档交付不解除这些风险，也没有全平台通过结论。
