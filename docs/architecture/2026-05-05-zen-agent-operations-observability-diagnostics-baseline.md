# Zen Agent Operations Observability Diagnostics Baseline

## 目的

冻结 `P5-M2` 已成立的运维、观测与诊断 contract，使后续 `P5-M3+` 可以继续做 packaging、deployment、compatibility retirement，而不需要重新打开 service-owned runtime diagnostics 的基本假设。

## P5-M2 已成立范围

- `HealthControl` / `RuntimeControl` / `GetSessionShell` 继续提供基础状态面
- `DiagnosticsControl` 提供正式的 session/task diagnostics 读取入口
- persisted `runtime_events` / `task_events` 成为产品级日志 inspection 面
- approval / background jobs / tool calls / budget usage 被收口为正式 diagnostics 读取 contract
- CLI / TUI 提供只读 diagnostics 入口

## 执行合同

- diagnostics 只读取 service-owned runtime facts，不拥有或重写运行时
- runtime logs 以 persisted event streams 为准，不引入平行日志真相源
- budget / event counts / latest states 作为 `P5-M2` 的最小指标面
- diagnostics 不替代现有控制 RPC，只补齐检查和解释面

## 明确延后项

- Prometheus / OpenTelemetry / 外部日志 sink
- 浏览器端运维控制台
- 多节点部署诊断、告警路由、SLO 管理
- 企业治理和 operator cockpit
