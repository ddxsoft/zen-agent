# 子智能体 M2 验收记录

2026-12-30，基线 `34a0eb48` 加本地 M1、M2 改动。依据[最小升级方案](../architecture/2026-12-30-subagent-minimal-upgrade-design.md)第 5 节执行。

## 本地对照

`wait_replays_changes_and_collects_unknown_and_canceled_once` 在同一 SQLite 夹具中让两项任务进入运行状态。一项已派发，另一项请求取消，随后模拟重启恢复。两种等待观察同一组事件。

| 模式 | 外部等待调用次数 | 观察结果 |
| --- | ---: | --- |
| changes | 2 | 第一次按旧游标回放 CANCELLING，第二次读到两项终态 |
| all_terminal | 1 | 按指定顺序返回 UNKNOWN 和 CANCELED，未新增任务 |

此处计数为测试主动安排的工具调用次数。它验证了中间状态可以由运行时处理，不能据此推断云端一定减少模型轮次。

## DeepSeek 实测

使用配置的 `deepseek-flash`，每次均在独立临时工作区执行两个只读算术委托，无本地模型回退。

1. 首次运行只收到一份草案。验收器等待同时拿到两份再逆序审批，255 秒后超时，未进入结果等待。
2. 调整测试流程后，首份草案可单独审批。两份在 2 秒内到达时仍按逆序审批。本次逐份批准，父模型共 6 轮，从提交到汇总耗时 7.553 秒。轮次按父任务模型循环已返回的响应计数，不含子模型或底层传输重试。

父模型实际执行一次 `native.agent.wait`，参数如下。

```json
{"child_ids":["310e2271-2efe-482b-96da-d3a020b5f268","e6e8b744-03fa-4c2d-a7bb-b56a09891767"],"mode":"all_terminal","timeout_ms":120000}
```

返回 `all_terminal=true`，随后通过 `native.agent.result` 读到了两个已批准子任务的结果。子任务返回 493 和 421。父模型最终汇总如下。

> Both child tasks completed; results retrieved from each child.
>
> - **Alpha** (child `e6e8b744-03fa-4c2d-a7bb-b56a09891767`): `421`
> - **Beta** (child `310e2271-2efe-482b-96da-d3a020b5f268`): `493`

实测证明新模式被调用并成功返回。两项任务是否同时运行、相对旧模式能节省多少时间或模型轮次，本次没有测量。

实测后进一步收紧了验收器。现在按审批标题和子任务 ID 关联返回正文，并校验父报告中每个标题对应的答案。此变更只做了离线正反例验证，未再次调用云端。全套本地验证包含 131 项跨模块回归、6 项子智能体单测和 2 项判定测试，另有 1 项语料回放默认跳过。

## 复验

Windows 本地测试设置 `$env:RUST_MIN_STACK='16777216'`。执行 `cargo test --locked -p zen-agent-app --lib subagent` 和 `cargo test --locked -p zen-agent-service --test deepseek_subagent_live` 可验证本地逻辑。后者默认跳过付费测试。真实验收使用 `scripts/verify-deepseek.ps1 -RunLive`，会产生 API 费用。
