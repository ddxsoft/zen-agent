# Zen ↔ Animation 兼容记录（v0.29.0）

每次升级任一端后采集并归档以下字段。记录只包含版本、digest 与计数，不含工具输出、凭据或配置正文。

以下命令块只含只读采集命令，均在 Zen 仓根目录执行。`<animation-repo>` 指 Animation 仓根目录（本记录固定为 `E:\taiyi-soft\tyagent-os\animation-agent`）；`<text>` 指写进服务端记录的操作备注（本记录固定为 `v0.8.0 compat record`）。会写盘的 `export-package` 不在命令块内，见下文「Alternative: server-recorded content_hash」。

```powershell
zen ops status --json
zen mcp list --json
zen skill packages inspect animation-cli --json
zen skill lifecycle list --json
git -C <animation-repo> rev-parse HEAD
```

| 字段 | 来源 | 用途 |
| --- | --- | --- |
| `zen_version` | `zen ops status --json` → `data.runtime.crate_version` | 两端兼容组合的 Zen 版本 |
| `mcp.config_digest` / `mcp.catalog_digest` / `mcp.tool_count` | `zen mcp list --json` → `data.servers[]`（`tool_count` 在首次 check 前为 `null`） | 配置变更、目录摘要与工具数 |
| `skill.name` / `skill.version` | `zen skill packages inspect <skill-name> --json` | animation-cli 技能版本 |
| `skill.digest` | 主来源：技能包目录逐文件 SHA-256 清单，写入证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256；次选：`zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` → `content_hash`（仅在服务端存在 ACTIVE 版本时可用，只覆盖 name + version + SKILL.md） | 技能包内容比对 |
| `animation.cli.version` / `animation.contract.version` | Animation 仓的 `anim --version` / `anim --json doctor` 输出 | CLI 与契约版本（本仓无法验证） |

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与 `docs/plans/v0.29.0/`（Zen 仓）。Zen 侧该目录当前不存在，先执行 `New-Item -ItemType Directory -Force docs/plans/v0.29.0`，或改用已有的发布证据目录（如 `docs/plans/v0.28.2/`）。

## skill.digest 采集

文档记录的安装方式是把 `animation-agent-cli/skills/animation-cli/` 复制或软链到 `<workspace>/.zen-agent/skills/animation-cli/`，不经过 Zen 包生命周期，服务端没有对应 registry entry。因此主来源是本地逐文件 SHA-256 清单：它对任何安装方式都可复现，并且能覆盖链接引用的文件。

在 Animation 仓根目录执行，清单直接写进 Zen 侧证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256：

```powershell
$skillDir = 'animation-agent-cli/skills/animation-cli'            # 相对 Animation 仓根目录
$evidenceDir = 'E:\taiyi-soft\zen-agent\docs\plans\v0.29.0'       # Zen 侧证据目录
$manifest = Join-Path $evidenceDir 'skill-files.sha256'           # 纯文本清单
New-Item -ItemType Directory -Force $evidenceDir | Out-Null
Get-ChildItem -Recurse -File $skillDir | Sort-Object FullName | ForEach-Object { $h = (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(); $rel = $_.FullName.Substring((Resolve-Path $skillDir).Path.Length + 1).Replace('\','/'); "$h  $rel" } | Set-Content -Encoding ascii $manifest
(Get-FileHash $manifest -Algorithm SHA256).Hash.ToLower()
```

- 清单记录技能包目录下的每一个文件（含 `linked_files` 引用的 `references/common.md` 等链接文件），按相对路径排序，每行 `<sha256>  <relative-path>`。
- 清单固定用 `-Encoding ascii` 写出，避免 Windows PowerShell 5.1 与 PowerShell 7 默认编码不同导致清单哈希无法复现；若技能包内含非 ASCII 路径，需在同一 PowerShell 版本下重算。
- 清单只留在证据目录：若临时生成在 Animation 仓根目录，先移入 `docs/plans/v0.29.0/` 再记录哈希；不要把它提交进 Animation 仓。
- 可同时记录 Animation 仓发布提交 SHA（`git -C <animation-repo> rev-parse HEAD`），它只标识发布快照、不覆盖包内容。

### Alternative: server-recorded content_hash

只有技能包经过 Zen 包生命周期（`zen skill lifecycle import` / `import-package`）时，服务端才有可导出的 registry entry；复制或软链安装不创建 entry，因此这条路径对它不可用。

- 用 `zen skill lifecycle list --json` 找 entry id：输出逐行含 `skill_registry_entry_id:`（该命令是文本渲染，`--json` 模式下整段位于 `data.text`）。
- 目标 entry 必须有 ACTIVE 版本；没有激活版本时报 `skill registry entry has no active version`。
- `zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` 把包导出到 workspace skills 目录，默认目标 `exported/<stable_name>`；重复导出时需给 `--target <dir>` 或 `--overwrite`，否则报 `skill package export target already exists`。该命令写盘，不只是读取。
- `content_hash` 只覆盖 name + version + SKILL.md（形如 `sha256:<hex>`），**不含链接文件**；候选导入的版本用另一种格式 `candidate:<id>:v<n>:<blocks>`。
- 导出的 SKILL.md 由 `render_exported_skill_md` 重新生成（含 operator note 与生成时间），因此对导出文件重算 SHA-256 不会还原出同一个 `content_hash`。
- 命令输出为文本；`--json` 模式下整段位于 `data.text`，`content_hash:` 是其中一行。

## 采集验证备注

验证基准：`229d4e9d` 为文档提交前基线（2026-12-13），文档本身提交于 `eb0f8394`，第一轮修正为 `455fde81`，第二轮修正为 `9470af82`；命令与字段均对照 HEAD 源码与 `--help` 核实（本轮修正对照 `9470af82` 与 HEAD 源码）。

- 采集需要本地 `zen-agent-service` 运行。本次编写时 `127.0.0.1:50051` 不可达，因此未捕获任何实时 JSON，只记录字段来源与命令。
- `zen mcp list --json` 的 `data.servers[]` 逐项输出 `config_digest`、`catalog_digest`、`tool_count`；首次 check 完成前 `tool_count` 为 `null`。字段构造见 `bins/zen-agent-cli/src/dispatch/mcp.rs`。
- v0.29.0 CLI 未实现 `zen --version`（clap 根命令未启用 version flag，执行报 `unexpected argument '--version'`）。`zen_version` 从 `zen ops status --json` 的 `data.runtime.crate_version` 读取（需服务）。
- 技能目录命令为单数形式 `zen skill catalog list --json`，其 `data.entries[]` 不含 `version`/`digest` 字段，但包含 identity、display、category、readiness、effectiveness、lifecycle 等元数据。`version` 取自 `zen skill packages inspect <skill-name> --json` 的 `data.version`。catalog 与 inspect 的 JSON 都没有 digest 字段。
- 字段源码位置（表中字段名不变）：`crate_version` ← `bins/zen-agent-cli/src/output/mod.rs`（`status_json_value` 的 `data.runtime.crate_version`）；skill `version` ← `bins/zen-agent-cli/src/dispatch/skills.rs`（`skill_package_inspect_data` 的 `version`）；`content_hash` ← `bins/zen-agent-cli/src/output/mod.rs`（`format_skill_package_export`），其文本行经 `dispatch/mod.rs` 的 `rendered_outcome` 在 `--json` 模式下包进 `data.text`。
- `skill.digest` 主来源是本地逐文件清单（见上节）；它与服务端 `content_hash` 的算法和覆盖范围都不同，两者不能互相换算。
- `animation.cli.version` 与 `animation.contract.version` 属于 Animation 仓命令，本仓无法验证，需在 Animation 仓采集后回填。

服务恢复后按上表字段重采，并只保留版本、digest 与计数字段。
