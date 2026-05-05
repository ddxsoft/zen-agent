# Zen Agent Packaging And Single-User Deployment Baseline

## 目的

冻结 `P5-M3` 已成立的最小发布合同，使后续 `P5-M4+` 可以继续做 compatibility retirement 和 `v0.1` release closure，而不需要重新打开 binary roles、profile layout 与本地 self-host 启动方式的基本假设。

## P5-M3 已成立范围

- workspace-local `.zen-agent/` profile layout
- `service / cli / tui` 共享的配置优先级 contract
- `zen-agent-service` 的 `serve` / `init-profile` 产品入口
- 单用户本地 self-host deployment smoke
- 可执行的 quickstart / install runbook

## 执行合同

- `zen-agent-service` 仍是唯一 runtime owner
- CLI/TUI 只消费 control-plane，不直接读写 runtime state
- profile/config 只服务单用户本地部署，不引入团队/租户语义
- 配置优先级固定为：CLI > env > profile file > defaults

## Profile Layout

- `.zen-agent/service.json`
- `.zen-agent/client.json`
- `.zen-agent/state.sqlite3`

`service.json` 的 `database_url` 允许为 `null`。当其为空时，service 会从当前 profile layout 推导 `sqlite://.../.zen-agent/state.sqlite3`。

## 明确延后项

- OS-specific installer / package manager integration
- Docker / systemd / launchd / Windows Service
- 多节点部署与远程 config management
- 自动升级与 release channel
