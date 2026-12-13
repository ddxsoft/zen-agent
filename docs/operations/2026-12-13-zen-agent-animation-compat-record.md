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
| `skill.digest` | 主来源：`zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` → `content_hash`（服务端记录的技能版本摘要，覆盖 name + version + SKILL.md，不含链接文件）；本地包内容回退：技能目录逐文件 SHA-256 清单 | 技能包内容比对 |
| `animation.cli.version` / `animation.contract.version` | Animation 仓的 `anim --version` / `anim --json doctor` 输出 | CLI 与契约版本（本仓无法验证） |

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与 `docs/plans/v0.29.0/`（Zen 仓）。Zen 侧该目录当前不存在，先执行 `New-Item -ItemType Directory -Force docs/plans/v0.29.0`，或改用已有的发布证据目录（如 `docs/plans/v0.28.2/`）。

## 采集验证备注

验证基准：`229d4e9d` 为文档提交前基线（2026-12-13），文档本身提交于 `eb0f8394`，第一轮修正为 `455fde81`；命令与字段均对照 HEAD 源码与 `--help` 核实（本轮修正对照 `455fde81`）。

- 采集需要本地 `zen-agent-service` 运行。本次编写时 `127.0.0.1:50051` 不可达，因此未捕获任何实时 JSON，只记录字段来源与命令。
- `zen mcp list --json` 的 `data.servers[]` 逐项输出 `config_digest`、`catalog_digest`、`tool_count`；首次 check 完成前 `tool_count` 为 `null`。字段构造见 `bins/zen-agent-cli/src/dispatch/mcp.rs`。
- v0.29.0 CLI 未实现 `zen --version`（clap 根命令未启用 version flag，执行报 `unexpected argument '--version'`）。`zen_version` 从 `zen ops status --json` 的 `data.runtime.crate_version` 读取（需服务）。
- 技能目录命令为单数形式 `zen skill catalog list --json`，其 `entries[]` 不含 `version`/`digest` 字段，但包含 identity、display、category、readiness、effectiveness、lifecycle 等元数据。`version` 取自 `zen skill packages inspect <skill-name> --json` 的 `data.version`。
- 字段源码位置（表中字段名不变）：`crate_version` ← `bins/zen-agent-cli/src/output/mod.rs`（`status_json_value` 的 `data.runtime.crate_version`）；skill `version` ← `bins/zen-agent-cli/src/dispatch/skills.rs`（`skill_package_inspect_data` 的 `version`）；`content_hash` ← `bins/zen-agent-cli/src/output/mod.rs`（`format_skill_package_export`），其文本行经 `dispatch/mod.rs` 的 `rendered_outcome` 在 `--json` 模式下包进 `data.text`。
- `skill.digest` 的主来源是 `zen skill lifecycle export-package <skill_registry_entry_id> --note <text>`：文本模式打印 `content_hash: …` 行，`--json` 模式下该行位于 `data.text`。该摘要由服务端记录，覆盖 name + version + SKILL.md，**不含链接文件**（如 `references/common.md`）。catalog/inspect 的 JSON 仍没有 digest 字段；`skill_registry_entry_id` 需先由 `zen skill lifecycle list` 取得。该命令会把技能包导出到 workspace skills 目录，属生命周期操作，不只是读取。
- 仅在服务端不可达、或需要核对本地包内其余文件时，才回退到逐文件 SHA-256 清单。清单覆盖本地目录里的全部文件，算法与覆盖范围都与服务端 `content_hash` 不同，两者不能互相换算。在 Animation 仓根目录执行（或把 `$skillDir` 设为技能包的绝对路径）；清单写到显式路径、以纯文本保存：

  ```powershell
  $skillDir = 'animation-agent-cli/skills/animation-cli'   # 相对 Animation 仓根目录
  $manifest = Join-Path $PWD 'skill-files.sha256'          # 纯文本清单
  Get-ChildItem -Recurse -File $skillDir | Sort-Object FullName | ForEach-Object { $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(); $rel = $_.FullName.Substring((Resolve-Path $skillDir).Path.Length + 1).Replace('\','/'); "$h  $rel" } | Set-Content -Encoding ascii $manifest
  (Get-FileHash $manifest -Algorithm SHA256).Hash.ToLower()
  ```

  清单固定用 `-Encoding ascii` 写出，避免 Windows PowerShell 5.1 与 PowerShell 7 默认编码不同导致清单哈希无法复现；若技能包内含非 ASCII 路径，需在同一 PowerShell 版本下重算。回退时也可同时记录 Animation 仓发布提交 SHA（`git -C <animation-repo> rev-parse HEAD`），它只标识发布快照、不覆盖包内容。
- `animation.cli.version` 与 `animation.contract.version` 属于 Animation 仓命令，本仓无法验证，需在 Animation 仓采集后回填。

服务恢复后按上表字段重采，并只保留版本、digest 与计数字段。
