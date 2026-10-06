# v0.20.3 TUI/CLI 使用与验证说明

## 输出模式

全局 `--output json` 返回一个结果对象，`--output jsonl` 返回按序号递增的事件和最终结果，`--output quiet` 在成功时不输出正文。任务、知识库和调度器的结构化数据由服务快照产生，无需再添加子命令的 `--json`。

```text
zen --output json task list
zen --output json knowledge list
zen --output json scheduler status
zen --output json chat -m "解释 password 配置字段"
zen --output jsonl ask --stream -m "说明项目架构"
```

`ask --stream-limit` 限制一次读取的就绪事件数（1–256），不会截断整轮事件。订阅建立后才提交请求，提交尚未完成时即可显示增量。JSON 模式汇总最终回答，JSONL 模式即时输出事件。事件序号只描述当前 CLI 调用中的输出顺序，服务事件游标另见 `data.sequence_no`。

## 中断、连接与恢复

Ctrl+C 会中断客户端正在等待的请求和逐行批处理；退出类别保持 `CLIENT_CANCELLED` / 6。该操作不表示服务端任务已取消，需要取消任务时应使用现有任务取消接口。

同一运行时复用最多 32 个连接。默认连接等待上限为 5 秒、普通请求响应为 120 秒、事件订阅响应头为 10 秒；事件流正文的空闲判断由 watcher 单独处理。这些上限不是整轮模型运行时长保证。

TUI 显式轮询模式会保持轮询。流式订阅降级、重连和快照恢复共用有界重试预算；预算耗尽后使用现有的手动重连操作。恢复的快照不会单独重置预算，配置的流式或轮询模式恢复实际数据后才重置。

终端输入任务发生错误时运行结束。退出会先关闭队列接收端，再等待输入任务停止，终端保护器随后恢复终端状态。

## 对话显示与脱敏

普通 `password`、`api_key`、`secret` 字段名讨论可见。凭据赋值、JSON 凭据字段、Bearer 令牌、常见密钥前缀和带用户信息的 URL 会遮蔽实际值，终端控制字符会清理。尚未完整接收的 URL 地址主体会暂时遮蔽，完成后按完整文本策略显示。运维字段、错误与未知载荷继续采用较严格的保护策略。

该策略识别明确的凭据语法，不承诺识别所有未标注或经过任意编码的秘密。不要通过展示真实凭据来测试它。

## 性能与范围

流式尾消息只更新受影响的高度和索引；窗口宽度等全局布局变化仍允许完整重排。10,000 条历史记录的定向测试检查高度条目与索引节点访问量，并对照完整重排检查消息增长、缩短、清空及视口锚点。

部分历史命令仍通过显式 `data.text` 适配人类可读输出；本次未将整个命令树迁移为领域字段。验证使用 Windows 本地测试服务及伪 gRPC 服务，不包含真实模型提供方或其他平台的发布认证。Cargo 版本仍为 `0.20.0-alpha.1`，发布资格另行验证。

## 本地复验

Windows 下使用串行编译，避免大量测试目标同时链接导致内存不足：

```powershell
$env:CARGO_PROFILE_DEV_DEBUG = '0'
$env:CARGO_PROFILE_TEST_DEBUG = '0'
$env:CARGO_INCREMENTAL = '0'
$env:CARGO_BUILD_JOBS = '1'
cargo test --offline -p zen-agent-client -p zen-agent-presentation -p zen-agent-tui-app -p zen-agent-cli --tests --no-fail-fast -- --test-threads=1
if ($LASTEXITCODE -ne 0) { throw 'regression failed' }
& ./scripts/check-workspace-format.ps1
git diff --check
```

实际通过数量、失败及限制见 [实施证据](progress.md)。
