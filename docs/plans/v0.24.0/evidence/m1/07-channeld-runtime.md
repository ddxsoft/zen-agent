# M1-T4.2：daemon 运行时与 worker 生命周期

起点 `ed48ff32`。2026-11-19，在master主工作区顺序执行，无子代理/worktree；只运行核心用例，仅本地提交，不推送远端。

## RED → GREEN 与验证范围

新增v024_process_lifecycle目标先使用原公共run_channeld_runtime/run_email_poll_loop执行。`t42-red-01` **0 PASS / 4 FAIL**，实际证明原serve未监听、占用端口时仍等待shutdown、邮件循环在首个失败批次后退出，以及服务URL允许凭据/query被配置摘要和健康输出带出。没有用编译错误代替行为RED。首轮Windows TCP拒绝连接的默认等待使探测耗时偏长；随后给测试探测设置30ms connect_timeout，原断言和预期状态保持。

| 命令ID | 实际结果 | 核心范围 |
|---|---|---|
| t42-core-green-01 | 6 PASS / 0 FAIL / 0 ignored | 2个worker单元用例、4个公共runtime/轮询/真实端口/config用例 |
| t42-email-contract-01 | 1 PASS | 受影响的旧邮件循环用例，paused clock 125ms关停，失败批次不推进cursor |
| t42-supervision-contract-01 | 1 PASS | 既有立即关停与有界监督契约 |

共8项核心及直接相关用例通过，已通过项未重复运行，没有执行app/service/workspace全量回归。worker测试主动panic由JoinSet捕获，测试本身通过；日志中的synthetic worker panic属于预期故障注入。

## 运行时行为

lib的公共入口和CLI serve调用关系保持，新runtime负责真实装配：先验证配置并绑定全部启用socket，再创建健康HTTP、Feishu HTTP与服务连接监督worker。后一个bind失败时先前socket在返回前释放，无半启动worker。禁用能力不绑定、不连接、不轮询。

健康端点为loopback的/health与/healthz，读取共享运行状态。实际测试覆盖服务未监听时503/backing_off、服务启动后200/connected、健康RPC故障后503、恢复后200；webhook真实GET返回405，证实已有POST router实际监听。服务状态来自真正的HealthControl/Check RPC，校验service_name及SERVING/OK/READY，不以TCP连接或配置存在冒充就绪。health-snapshot命令继续只生成not_started配置快照，不伪装live状态。

连接使用既有initial/max指数退避，每个健康检查受request_timeout约束；请求取client clone，不让监督长时间占住转发锁。T4.1的逐请求凭据解析、敏感metadata、Team身份拒绝边界保留。观察到认证拒绝时健康进入credential_rejected，公开health成功不会清除此拒绝，必须有一次成功的认证转发才恢复。服务URL限制为不带userinfo/path/query/fragment的http(s) origin，健康JSON不输出凭据、正文或完整邮箱cursor。

监督捕获单worker正常意外退出、错误及panic，广播取消并join所有同级任务。正常关停优先于新请求/新poll；drain宽限为connect_timeout+request_timeout、上限30秒，超时后abort并join剩余任务，以channeld.shutdown_timeout明确失败，不宣称未确认操作已完成。故障注入断言其他worker确实收到取消、JoinSet清空、监听端口可重新绑定。root future被放弃时CancellationToken drop guard和JoinSet drop负责取消/释放。

保留Ctrl-C；Unix额外接原生SIGTERM，没有网络shutdown接口。此会话是Windows上的runtime验证，未运行Unix信号、真正binary进程或操作系统服务管理器测试；这些不能计作T4.4已完成。

## 邮件支持边界和 checkpoint

现有EmailChannelAdapter是fixture-backed pilot。本包不新增IMAP/SMTP，也不将该registry接入生产serve。生产配置启用邮件但没有真实backend时，poll_state=unavailable、原因channeld.email_poll.backend_unavailable，健康503；真实端口测试等待多轮间隔，断言没有ChannelControl请求、没有创建checkpoint文件，Feishu禁用时也不偷开listener。不会主动把fixture邮件提交给实际用户。

泛型run_email_poll_loop用于明确传入的transport/submitter：interval持续循环，MissedTickBehavior::Skip。paused clock验证失败重试至少两轮、成功后的空批次仍继续、正在提交时取消、停止后没有新调用。每次批次使用pending checkpoint副本，全部ACK并写文件成功后才替换内存进度；失败/取消保留已确认进度。旧测试的永久pending shutdown改为明确125ms shutdown，断言终态shutdown及不推进进度，没有削弱失败批次保护。

这里验证正常文件写入和进程内取消，不声称checkpoint已具备断电原子性。现有persist_checkpoint的原子替换/fsync、超batch_limit时不能越过未提交消息、重试去重和未知效果恢复仍属T4.3。生产真实邮件收发仍不可用；不能用本包合成传输的循环通过替代外部邮箱支持。

## 影响、回退与状态

仅增加channeld对已有workspace锁定tokio-util的直接依赖、测试对tokio-stream的直接依赖；Cargo.lock只更新本包两项引用，没有版本变化或下载。main、supervision/backoff、webhook router、registry接口已有所需能力，直接复用，不为匹配文件清单而机械改动；固定received_at留T4.3。

无schema/数据删除或对外业务协议变更。回退时保留T4.1认证、既有ACK及cursor事实，不将pilot邮件或“只等shutdown”的空serve重新宣称可用；未确认操作由已有持久事实/重试机制继续处置，不覆盖当前数据库。

最终t42-format-01检查9个改动Rust文件，exit0；5份命令记录的47份源码/config/lock快照SHA全部匹配，每条通过命令的快照与当前文件逐字节一致。对已通过测试不重复执行。

按requesting-code-review/verification-before-completion清单在主会话自查，遵守无子代理要求；这不构成独立审查。核对先bind后spawn、故障/取消的join与端口释放、健康HTTP200/503与实际依赖、逐请求桥接身份、mail pilot拒绝生产接入、文件ACK顺序及CLI调用关系，未发现阻断项。

T4.2完成。M1工作包9/16、父任务2/5、全版5/21；下一包T4.3。T1.2质量矩阵、真实邮件后端与T4.4进程/平台出口未因此完成，implementation_complete=false、release_ready=false。仅本地提交，不推送远端。
