# M1-T4.3：接收时间、checkpoint 与持久回执

起点 `587ae4824b9c18ad6c7ce15b61ccd7894e000878`。2026-11-19，在master主工作区顺序执行，无子代理/worktree；按用户要求只运行核心测试，仅本地提交，不推送远端。

## 已观察到的 RED

| 命令 ID | 实际结果 | 违约 |
|---|---|---|
| t43-channeld-red01 | 0 PASS / 2 FAIL | batch_limit 截断后提交整批结束游标；覆盖写改变已打开文件的内容 |
| t43-time-red01 | 0 PASS / 1 FAIL | HTTP 收到时间仍是固定2026-07-07，超出请求前后实际时间区间 |
| t43-service-red01 | 1 PASS / 2 FAIL | 存储冲突返回未落库的新UUID；重复消息返回会话最新任务，非原任务 |
| t43-feishu-red03 | 0 PASS / 1 FAIL | 已有验签回执、尚无接收决定的文本回调，被直接标记为duplicate成功确认 |

这些都是实际运行断言失败，没有编译或夹具错误冒充产品RED。service基线已通过checkpoint失败后重建服务再重试；本包进一步收紧其回执与去重保障。

保留中间失败：t43-channeld-green01的batch用例通过，但Windows替换已打开文件时返回error 5；本机拥有路径上的原生探针确认MoveFileEx失败、ReplaceFile成功。最终Windows实现采用ReplaceFileW覆盖已存在文件，首次创建用同目录atomic move；没有delete→rename空窗。t43-feishu-red01误用private模块导致编译错误，red02的memory库缺少approval authority配套表，均不是产品RED；改为公开RuntimeBuilder和当前fenced数据库基线后，red03才观察到上述行为违约，没有为了测试新增生产导出或hook。

## 实现边界

接收时间在HTTP handler进入后、等待forwarder锁之前取UTC当前时间。provider事件时间继续属于验签/规范化来源证据，不能替代接收时间。

transport只提供批次结束游标，无法从消息ID推导任意前缀游标。因此超过batch_limit时整批在提交前明确失败，旧cursor保留，需供应商分页或调整批次预算；不能静默截断，也不能忽略预算。部分批次失败同样不推进cursor，重试使用原provider消息ID。

checkpoint保留opaque cursor原始字节，空文件表示无游标。同目录临时文件写入、flush、sync_all完成后才替换正式文件；Unix同步父目录。失败向调用方返回错误，loop不报告持久确认；未提交临时文件不参与恢复。此处不声称已经验证整机断电或所有文件系统行为。

服务端沿用既有(channel_id, external_message_id)唯一键，以真实落库的IngressEvent UUID作为执行领取凭证。INSERT冲突返回已存在的事件，只有领取者可以创建任务；并发失去领取权的调用返回recovery_required。已有接收记录或规范化诊断而无任务事实，同样不ACK、不自动重跑未知效果。

Feishu验签回执只证明来源验证，不能单独证明任务接收。文本重试重新经过既有verifier和服务端身份解析，再进入同一持久ingress消费路径；同event key映射到另一message key拒绝，已存在回执不重复插入。无法提供规范化消息的opaque Duplicate返回recovery_required。只有canonical Task或持久审核决定能形成重复成功响应，accepted_from_ingress保留duplicate结果。审批卡片仍使用其独立审批回执处理，不改为文本流程。

重复任务回执从已授权的canonical Session内的ChannelPromptEvidenceRecorded.source_ingress_event_id精确定位，再读取Task并核对Session/workspace。查询使用现有Session索引，仅返回TaskId，不反解析已脱敏的运维投影，不跨会话物化全部历史。多任务冲突、lookup不支持、绑定停用、Session重绑或来源/正文冲突均失败关闭。不同adapter的同名provider消息独立。审核/拒绝决定及本地控制命令保留自身持久决定的重复响应语义。

没有新增DDL、迁移或历史兼容分支；没有删表或回滚权限撤销。沿用既有投递状态和UNKNOWN恢复规约，不承诺外部系统exactly-once。真实邮件后端仍明确unavailable；测试合成源不进入生产配置。真实binary/OS停止/平台验收留T4.4。

直接依赖复用锁定的tempfile 3.27.0、workspace time及Windows windows-sys 0.61.2；只更新本包依赖引用，没有升级版本或下载。Port新增的精确receipt lookup默认报不支持，私有Task reader按ID读取；运维脱敏投影保持原样。delivery.rs、ingress_facade.rs和channel_trace_store.rs没有本包必需的消费者修复，未机械改动。旧http监听器清理仍留M2-T7。

## 验证与出口

| 最终命令记录（含完整参数、UTC、exit code和源码SHA） | 结果 | 范围 |
|---|---|---|
| [t43-channeld-green02](logs/t43-channeld-green02.json) | 3 PASS | batch_limit拒绝跳过消息；旧读取句柄/opaque游标/孤立临时文件/失败路径；真实HTTP接收时间 |
| [t43-feishu-green01](logs/t43-feishu-green01.json) | 1 PASS | 当前fenced基线库，模拟验签回执后中断；重试落库REVIEW_NEEDED决定，再次重试才返回duplicate |
| [t43-service-green02](logs/t43-service-green02.json) | 3 PASS | 实际gRPC/SQLite部分批次重试、checkpoint失败后服务重建、无执行证据拒绝ACK |
| [t43-closedloop-01](logs/t43-closedloop-01.json) | 1 PASS | 原Feishu webhook→实际service→持久Task→ticker投递闭环，供应商HTTP为脚本夹具 |
| [t43-controls-01](logs/t43-controls-01.json) | 1 PASS | 原本地控制命令优先路由及重复响应 |
| [t43-format-01](logs/t43-format-01.json) | exit 0 | 10个修改leaf Rust文件；三个大型Port/私有reader根文件只作必要接口编辑 |

共7项新增核心、2项直接相关用例，**9 PASS / 0 FAIL / 0 ignored**。最终消费者改动后才重跑相关核心，未执行完整smoke目标、app/service/workspace全量回归或容量压测。编译保留原有fetch_update弃用警告，无本包新增编译错误。

部分批次用例在mail1确认、mail2注入RPC前失败后保留旧cursor；再创建另一条会话消息，重试mail1仍精确返回最初Task，而非最新Task。mail2仅创建一次，随后另一adapter的mail1独立创建Task，最终4个Task/4条投递排队；相同ID改变来源用户或Session重绑均拒绝，计数不增加。这里观察真实Task和outbound队列持久计数，没有将RPC调用次数当作效果证明。

checkpoint故障用例让服务已确认两条消息、文件父目录缺失导致持久化失败，然后关闭并重建ControlPlaneGrpc（同一当前fenced数据库），补齐路径后重试。最终Task ID集合保持原来的2个、投递仍2条，cursor才持久为mail-3。它是实际服务实例/客户端重连演练，未伪称OS进程kill或整机断电；这些属于T4.4。另有实际落库claim无诊断、以及已有规范化诊断但无Task两条路径，均拒绝执行/成功ACK。

[完整性审计](logs/t43-audit.txt)核对14份命令记录、176份不可变源码快照SHA；最终六项通过命令的15份源码/config/lock输入逐一与当前字节一致。RED及中间失败记录均保留，没有覆盖。按用户不使用子代理要求，由执行者审查整个改动范围；没有派发独立审查代理，未发现本包阻塞问题。

T4.3核心出口完成。M1工作包**10/16**、父任务**2/5**、全版**5/21**；下一包T4.4真实binary、服务入口与平台验收。T1.2质量矩阵仍待补，implementation_complete=false、release_ready=false。仅本地提交，不推送远端。
