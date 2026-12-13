# Zen ↔ Animation 兼容记录（v0.29.0）

每次升级任一端后采集并归档以下字段。记录只包含版本、digest 与计数，不含工具输出、凭据或配置正文。

```powershell
zen --version
zen mcp list --json
zen skills catalog list --json
```

| 字段 | 来源 | 用途 |
| --- | --- | --- |
| `zen_version` | `zen --version` | 两端兼容组合的 Zen 版本 |
| `mcp.config_digest` | `zen mcp list --json` | 配置变更检测 |
| `mcp.catalog_digest` | `zen mcp list --json` | 工具目录摘要，双方比对 |
| `mcp.tool_count` | `zen mcp list --json` | 工具数量 |
| `skill.name/version/digest` | `zen skills catalog list --json` | animation-cli 技能版本 |
| `animation.cli.version` | `anim --version` | CLI 版本 |
| `animation.contract.version` | `anim --json doctor` 输出 | 契约版本 |

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与本次发布证据目录（Zen 仓）。

## 采集验证备注

验证基准：`v0.29.0-animation-readiness` @ `229d4e9d`（2026-12-13），对照 `zen --help` 与 HEAD 源码。

- 采集需要本地 `zen-agent-service` 运行。本次编写时 `127.0.0.1:50051` 不可达，因此只记录字段来源与命令，不归档任何命令输出。
- `zen mcp list --json` 的 `servers[]` 逐项输出 `config_digest`、`catalog_digest`、`tool_count`；检查尚未完成时 `tool_count` 为 `null`。字段构造见 `bins/zen-agent-cli/src/dispatch/mcp.rs`（Task 4 已合入 `catalog_digest`）。
- v0.29.0 CLI 未实现 `zen --version`（clap 根命令未启用 version flag，执行报 `unexpected argument '--version'`）。`zen_version` 改从 `zen ops status --json` 的 `data.runtime.crate_version`（需服务）或发布包版本读取。
- HEAD 的技能目录命令为单数形式 `zen skill catalog list --json`。其 `entries[]` 提供 `identity.stable_name` 与生命周期摘要，不包含 `version`/`digest` 键；`version` 可用 `zen skill packages inspect <skill-name> --json` 补充，`digest` 需由技能包文件摘要或 Animation 仓技能包元数据提供。
- `animation.cli.version` 与 `animation.contract.version` 属于 Animation 仓命令，本仓无法验证。

服务恢复后按上表字段与本节修正后的命令重采，并只保留版本、digest 与计数字段。
