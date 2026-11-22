# M1-T4.4：真实进程与平台验收

起点 `63c9286527ce9f4b1bfc8bfda602b83c6ba03bf6`，2026-11-19。主工作区master顺序执行，无子代理/worktree；只做核心测试，仅本地提交、不推送。

**状态：实现及Windows核心验收通过；Linux与Team现场出口待补，T4.4和M1-T4父任务不计完整完成。** M1完成工作包仍10/16、父任务2/5、全版5/21；implementation_complete=false、release_ready=false。下一独立开发包T5.1，T1.2质量矩阵与本包现场验收继续保留。

2026-11-22，Linux x86_64 原生停止和持久化闭环补验通过，Team 试点现场仍待验收。以下为 2026-11-19 历史记录。 [Linux补验](../2026-11-22-linux-follow-up.md)

## 实际命令与结果

| 记录（完整命令/参数、UTC、exit code、输入源码SHA） | 结果 | 结论 |
|---|---|---|
| [t44-binary-core03](logs/t44-binary-core03.json) | exit 0，1 PASS | Cargo实际binary、协议服务、健康/转发/重连、原生停止和邮件诚实降级 |
| [t44-service-core03](logs/t44-service-core03.json) | exit 0，1 PASS | 实际binary→真实配置service入口→当前fenced库→Task/投递→服务重建与重复消息 |
| [t44-format-01](logs/t44-format-01.json) | exit 0 | 3个修改Rust测试文件 |
| [t44-linux-capability-01](logs/t44-linux-capability-01.json) | exit 42，环境BLOCKED | Ubuntu-26.04可运行，Linux 6.18.58.1 WSL2 x86_64；cargo_missing、rustc_missing |
| [t44-docker-capability-01](logs/t44-docker-capability-01.json) | exit 1，环境BLOCKED | Docker CLI存在，dockerDesktopLinuxEngine daemon管道不存在 |

2项核心测试通过，0 ignored；没有执行原T4.2组件用例、七个完整smoke或全量回归。只有编译错误/定位停止问题后的失败项重跑，通过后未重复。原有fetch_update弃用警告保留。

这是已有T4.1–T4.3行为的进程验收，没有为了制造RED改坏产品代码。core01在测试helper中误写cfg属性导致编译失败；修正后core02两项均走到原生停止，却到达shutdown deadline。它们不是“未实现真实serve”的RED，也没有据此放宽退出断言。

定位后确认非交互runner将忽略Ctrl+C的状态继承给测试进程。最终仅在独立测试launcher中重置该状态，再创建隐藏私有控制台；控制事件helper核对控制台只有目标PID与自己，才发原生CTRL_C_EVENT。未修改产品代码、开发者终端或其他进程的控制台状态。core03两项保持原断言通过；超时强杀只用于失败清理，core02未计优雅停止。

## 协议进程边界

`v024_t44_binary_reconnect_delivery_and_shutdown` 使用CARGO_BIN_EXE_zen-agent-channeld，先执行check-config再serve。健康在服务缺失时503/backing_off，真实协议服务启动后200/connected；通过真实HTTP POST解码到gRPC，核对唯一bridge metadata、原始payload、allowlist头及接收时间区间。关闭协议服务后健康降级、POST失败；同端口恢复后重新转发成功。

发起延迟RPC后执行原生停止，请求最终503或连接关闭；进程必须exit 0且日志包含shutdown_requested=true，随后两个监听端口均能重新绑定。没有将仅child存活、TCP可连、future取消或强制kill算作进程通过。单独启用邮件的第二个binary报告503/unavailable，等待多个配置周期仍无checkpoint、无试点邮件RPC、无Feishu监听。

该协议fixture仅验证客户端协议/元数据/故障行为，不证明服务端Task或外部供应商效果。它与下面的实际服务测试分别计证据。

## 实际服务与持久结果

`v024_t44_actual_service_persists_authenticated_ingress` 启动本次target目录的channeld binary；service在测试进程内使用真实配置及生产serve入口、真实gRPC和当前fenced SQLite，不是手调handler。先证明无bridge请求被拒绝且Task为0，再通过binary证明错误来源token被拒绝。正确合成Feishu文本产生1个真实Task、1条由service ticker完成的SENT投递。

同消息重试后Task/投递仍各1。关闭service后binary报告503；重新打开同一数据库，在原端口启动service后binary自行重连，重试仍返回duplicate，Task ID、delivery ID及SENT状态保持。重启后的供应商fixture没有预置成功响应，额外投递无法冒充成功。最后实际Ctrl+C退出，端口释放，日志断言不含测试凭据、来源token和正文。

这是Local dev配置的实际service入口证据。Feishu供应商HTTP仍为测试脚本，模型为该开发配置的测试实现；不是已验证Team用户/容器、真正service子进程或真实Feishu外部账号的现场验收。生产邮件后端仍不存在，未新增默认fixture源、协议或shutdown接口。

## 支持矩阵与剩余出口

| 范围 | 状态 | 必须保留的边界 |
|---|---|---|
| Windows真实channeld + Console Ctrl+C | PASS | 3个自有binary PID 10548、10508、13776均exit 0、完成标记存在、端口释放 |
| 实际service配置入口/持久库/重启重放 | PASS | 运行在测试进程中，Task=1、SENT=1、原ID保留 |
| Windows SCM/第三方服务管理器停止 | NOT_VERIFIED | 未新增或声明服务管理器集成 |
| Linux SIGINT/SIGTERM | BLOCKED | 测试代码分别走INT/TERM，未有Linux Rust工具链，不能用WSL shell存活代替binary信号验收 |
| Linux Team Docker/可信镜像/配置/真实渠道现场 | BLOCKED / NOT_VERIFIED | daemon不可达；本会话无试点节点与真实渠道配置的验收证据 |
| 真实邮件收发 | UNAVAILABLE | 没有生产backend，binary必须报告降级 |

只读能力检查未安装工具链、未启动Docker、未拉取镜像或索取/输出真实渠道凭据。[部署说明](../../../../../packaging/team/README.md)给出Linux补验命令；T4.4平台和现场checkbox保持未完成，不因Windows核心通过而提前关闭父任务。

[binary绑定](logs/t44-binary-binding.txt)记录本次Cargo输出路径、大小与SHA256，service测试使用同target debug sibling，不使用安装目录的旧binary。[完整性审计](logs/t44-audit.txt)核对9份命令记录、45份源码快照SHA；最终3个通过命令的5项source/config/lock字节与最终工作区一致。早期失败和环境非零结果全部保留。按用户禁止子代理的要求由执行者审查改动，无独立代理审查；未发现本包代码阻塞问题，平台/现场缺口不隐去。
