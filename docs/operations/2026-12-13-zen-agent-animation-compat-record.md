# Zen ↔ Animation 兼容记录（v0.29.0）

每次升级任一端后采集并归档以下字段。记录只包含版本、digest 与计数，不含工具输出、凭据或配置正文。

```powershell
zen ops status --json
zen mcp list --json
zen skill packages inspect animation-cli --json
git -C <animation-repo> rev-parse HEAD
```

| 字段 | 来源 | 用途 |
| --- | --- | --- |
| `zen_version` | `zen ops status --json` → `data.runtime.crate_version` | 两端兼容组合的 Zen 版本 |
| `mcp.config_digest` / `mcp.catalog_digest` / `mcp.tool_count` | `zen mcp list --json` → `data.servers[]`（`tool_count` 在首次 check 前为 `null`） | 配置变更、目录摘要与工具数 |
| `skill.name` / `skill.version` | `zen skill packages inspect <skill-name> --json` | animation-cli 技能版本 |
| `skill.digest` | 技能包发布提交 SHA（`git -C <animation-repo> rev-parse HEAD`）或技能目录逐文件 SHA-256 清单；Zen CLI 当前不输出技能摘要 | 技能包内容比对 |
| `animation.cli.version` / `animation.contract.version` | Animation 仓的 `anim --version` / `anim --json doctor` 输出 | CLI 与契约版本（本仓无法验证） |

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与 `docs/plans/v0.29.0/`（Zen 仓）。

## 采集验证备注

验证基准：`229d4e9d` 为文档提交前基线（2026-12-13），文档本身提交于 `eb0f8394`；命令与字段均对照 HEAD 源码与 `--help` 核实。

- 采集需要本地 `zen-agent-service` 运行。本次编写时 `127.0.0.1:50051` 不可达，因此未捕获任何实时 JSON，只记录字段来源与命令。
- `zen mcp list --json` 的 `data.servers[]` 逐项输出 `config_digest`、`catalog_digest`、`tool_count`；首次 check 完成前 `tool_count` 为 `null`。字段构造见 `bins/zen-agent-cli/src/dispatch/mcp.rs`。
- v0.29.0 CLI 未实现 `zen --version`（clap 根命令未启用 version flag，执行报 `unexpected argument '--version'`）。`zen_version` 从 `zen ops status --json` 的 `data.runtime.crate_version` 读取（需服务）。
- 技能目录命令为单数形式 `zen skill catalog list --json`，其 `entries[]` 只提供 `identity.stable_name` 与生命周期摘要，不输出 `version`/`digest`。`version` 取自 `zen skill packages inspect <skill-name> --json` 的 `data.version`。
- Zen CLI 当前没有技能摘要命令，`skill.digest` 用以下两种替代之一（需在 Animation 仓技能包根目录执行，先取发布提交 SHA，或生成逐文件 SHA-256 清单并对其取摘要）：

  ```powershell
  $skillDir = 'animation-agent-cli/skills/animation-cli'
  Get-ChildItem -Recurse -File $skillDir | Sort-Object FullName | ForEach-Object { $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(); $rel = $_.FullName.Substring((Resolve-Path $skillDir).Path.Length + 1).Replace('\','/'); "$h  $rel" } | Set-Content skill-files.sha256
  (Get-FileHash skill-files.sha256 -Algorithm SHA256).Hash.ToLower()
  ```

  局限：提交 SHA 只标识发布快照，清单只覆盖本地技能目录，两者都无法与 Zen 服务端内部记录的技能状态直接比对。
- `animation.cli.version` 与 `animation.contract.version` 属于 Animation 仓命令，本仓无法验证，需在 Animation 仓采集后回填。

服务恢复后按上表字段重采，并只保留版本、digest 与计数字段。
