# M1-T5.2：生产维护 worker 与调度生命周期

执行基线 `dc9aa16349d36bc1793eabba9d5fa43e86c0de20`，Windows x64、Rust 1.99.1、默认 feature。主工作区 master 顺序执行，无子代理或额外 worktree；仅本地提交，不推送。按用户约束只运行新增核心及直接受影响的用例，不做全量回归。

状态：T5.2 核心验收完成；12 项通过，无失败或忽略。不运行全量回归。

## 行为与装配

`RuntimeBuilder` 默认将同一实际 SQLite 运行库的 `MaintenanceJobStorePort`、`MemoryFtsMaintenancePort` 注入新 `MaintenanceService`，由既有 service 启动入口创建的 scheduler supervisor 自动运行；不调用 adapter 手动 tick helper，app 不含 SQL。显式 `with_maintenance_deps(None)` 保持后端缺失，不静默回填默认依赖。依赖存在可由 runtime options snapshot 观察。

新增独立 `Maintenance` worker。生产默认 enabled=true、interval=1s、batch_limit=10、max_concurrency=1、lease_ttl=30s、execution_timeout=5min，服从总 scheduler enabled 和 shutdown_grace。profile 的 `scheduler.maintenance` 与 `ZEN_AGENT_SCHEDULER_MAINTENANCE_{ENABLED,INTERVAL_MS,BATCH_LIMIT,MAX_CONCURRENCY,LEASE_TTL_MS,EXECUTION_TIMEOUT_MS}` 经同一配置解析与校验。原 background/stewardship 两类配置及三类 worker 默认行为保留；手动 background/automation 构造器的维护 worker 默认为关闭，避免扩大既有手动入口的执行范围。

禁用呈 `Disabled`；已启用但缺后端呈 `Unavailable`（协议 enum=8，`maintenance.backend_unavailable`），零 tick/零领取，服务端与 client/CLI 映射同步。正常周期先恢复过期 claim，再按剩余批次预算及即时并发槽领取；不预领尚无执行槽的任务，不抢活跃租约。每个执行复用 scheduler heartbeat，以实际当前时间续租和 fencing 完成。

真实 FTS backfill 未 ready 时原子保存 `CONTINUED` 与下一段；只有 ready 才计成功。`continued_count` 独立穿过 app tick/worker/process snapshot、RPC（process field=11）及 client，不能合并到 executed_count。执行超时/后端故障属于已知幂等回填的 `RetryableDependency`，由 T5.1 规则排到未来；非法输入、未知类型有明确失败，基础设施或 fencing 错误不伪造成功。

停止信号在下一次领取前检查，当前项可在 grace 内完成；超时由 supervisor 根任务 abort 并等待其 worker 退出，未完成 claim 保留 RUNNING/租约，过期后才恢复。handle 丢弃也发停止和强制取消信号，由根任务回收，避免取消调用方后留下持续运行的 scheduler。取消嵌套 JoinSet 会终止其自有维护执行；测试核对实际 backend 活动归零、旧 worker 不再调用、新 supervisor 恢复持久队列。

## 核心证据

每个命令的 JSON 记录原 commit、UTC、参数、实际退出码、耗时、日志和未提交源码 SHA256 快照；不同运行使用新 ID，不覆盖失败记录。

| ID | 实际结果 | 验证内容 |
|---|---|---|
| [t52-baseline-red01](logs/t52-baseline-red01.json) | 0 PASS / 2 FAIL | 既有生产 builder/supervisor 不会修复 FTS，维护 disabled 状态缺失；行为 RED，无编译或 fixture 错误 |
| [t52-app-green01](logs/t52-app-green01.json) | 5 PASS / 0 FAIL | 自动真实 FTS 三段产物（success=1/continued=2）、至少两个周期；总/单 worker 禁用及显式缺后端；并发上限与持续续租；停机保留租约及过期恢复；超时重试；drain 不继续领取 |
| [t52-service-green01](logs/t52-service-green01.json) | 2 PASS / 0 FAIL | 实际 service serve 入口保留默认配置、四类独立 worker，至少两个维护周期、真实 FTS=3、RPC success=1/continued=2，正常 shutdown；profile 禁用、参数映射及非法并发校验 |
| [t52-supervisor-core01](logs/t52-supervisor-core01.json) | 3 PASS / 0 FAIL | 既有 shutdown filter：drain 不开启下一 tick、超时保留所有权、无停机权限的快照 reader 能观察累计指标；另 5 项不重复运行 |
| [t52-profile-core01](logs/t52-profile-core01.json) | 1 PASS / 0 FAIL | 统一 scheduler profile 序列化往返；另外 9 项过滤 |
| [t52-cli-core01](logs/t52-cli-core01.json) | 1 PASS / 0 FAIL | 既有 scheduler 展示与未知状态兼容的定向用例；另外 125 项过滤 |
| [t52-leaf-format01](logs/t52-leaf-format01.json) | exit 0 | 11 个新增/修改叶文件 rustfmt check；大文件仅作局部接线，不宣称全仓库格式检查通过 |

合计 **7 项新增 + 5 项直接相关 = 12 PASS / 0 FAIL**。service 总耗时 539.556s，含协议及其现有依赖重编译；实际新增 harness 运行 4.64s。CLI 独立命令的 feature 组合触发依赖重编译，总耗时 640.897s，实际只执行 1 项用例。既有 `fetch_update` 弃用警告保留；CLI 构建另提示 service 增量缓存目录拒绝访问、下次不能复用该增量 session，本次编译与测试仍 exit 0；不修改权限或清理缓存来掩盖提示。

7 份命令记录、150 份源码快照的 SHA256 全部核对一致；最终 25 个 Rust/proto 输入与最后快照逐字节一致。应用层首次 GREEN 后未再改其逻辑；CLI 的 exhaustive `Unavailable` 分支在 service GREEN 前加入，此后所有源码冻结。未为统一构建缓存而重复测试。

## 审查与范围

遵从用户无子代理要求执行作者自审，按 requesting-code-review 与 verification-before-completion 检查计划出口、领取/续租/完成时间、停止所有权、配置及协议所有消费者。使用 RuntimeOptions 直接持有服务，避免为本任务在 TaskService/contracts 增加纯透传；不重写整个 RuntimeBuilder，不增加 DDL 或依赖。

本包验证当前进程的调度和实际 service serve 生命周期；子进程强制中断、新 schema 保全恢复演练留 T5.4。process counters 是当前进程累计值，既有 durable queue 操作仍针对原队列，不将其冒充维护队列的持久 backlog。T5.3 的 summary/rescore 结果契约尚未实现。T1.2 质量矩阵及 T4.4 Linux/Team 现场证据仍待补，不能据此宣称 M1 或全版完成。

M1 工作包 **12/16**、父任务 **2/5**、全版 **5/21**；`implementation_complete=false`、`release_ready=false`。下一包 T5.3，保持仅本地提交、不推送远端。
