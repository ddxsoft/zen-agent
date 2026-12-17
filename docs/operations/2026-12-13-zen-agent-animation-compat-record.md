# Zen ↔ Animation 兼容记录（v0.29.0）

每次升级任一端后采集并归档以下字段。记录只包含版本、digest 与计数，不含工具输出、凭据或配置正文。

以下主命令块只含只读采集命令，均在 Zen 仓根目录执行。`<animation-repo>` 指 Animation 仓根目录（本记录固定为 `E:\taiyi-soft\tyagent-os\animation-agent`）；`<text>` 指导入/导出命令的操作备注（本记录固定为 `v0.8.0 compat record`）。会写盘的命令不在主命令块内：`skill.digest` 的清单块写入 Zen 证据目录，`export-package` 写入 workspace skills 目录（见下文「skill.digest 采集」与「Alternative: server-recorded content_hash」）。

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
| `skill.digest` | 主来源：技能包目录逐文件 SHA-256 清单，写入证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256；次选：先 `import-package` + `activate`，再 `zen skill lifecycle export-package <skill_registry_entry_id> --note <text>` → `content_hash`（只覆盖 name + version + SKILL.md；序列见下文） | 技能包内容比对 |
| `animation.cli.version` / `animation.contract.version` | Animation 仓的 `anim --version`；`anim --json doctor` → `data.clientInfo.contract.schemaVersion`（Rust 字段 `schema_version`） | CLI 与契约版本（本仓无法验证） |

采集后写入 `docs/v0.8/development-evidence/v0.8.0/m0/`（Animation 仓）与 `docs/plans/v0.29.0/`（Zen 仓）。两处目录当前都不存在，先建目录：Zen 侧执行 `New-Item -ItemType Directory -Force docs/plans/v0.29.0`，Animation 侧执行 `New-Item -ItemType Directory -Force docs/v0.8/development-evidence/v0.8.0/m0`（均在各自仓根目录执行）；也可改用已有的发布证据目录（如 Zen 侧 `docs/plans/v0.28.2/`）。

> **当前 Animation 技能包不能直接安装。** 在本次核对的 Animation 提交（`48ccb4d6`）中，`animation-agent-cli/skills/animation-cli/SKILL.md` 的 frontmatter 只有 `name` 与 `description`；Zen 要求 `version` 与 `category`，缺字段的包会被判为无效：`scanner.rs` 保留合法的 frontmatter `name`，因此复制安装的副本显示为 `animation-cli`（`version` 为 `0.0.0`、scan verdict 为 `Block`、`is_attachable=false`），不可挂载；`invalid:<relative-path>` 只在名称缺失/非法，或符号链接条目被拒绝时出现。真正的目录软链会被 scanner 以符号链接逃逸拒绝（`invalid:<relative-path>`），因此已安装包请用复制，junction 行为未验证。本地逐文件清单不读取 frontmatter，仍然可用；复制安装前须先在 Animation 仓补齐 `version` 与 `category`。

## skill.digest 采集

文档记录的安装方式是把 `animation-agent-cli/skills/animation-cli/` 复制到 `<workspace>/.zen-agent/skills/animation-cli/`，不经过 Zen 包生命周期，因此安装本身不创建 registry entry（需要时先 `import-package` + `activate` 再导出，见下文）。主来源是本地逐文件 SHA-256 清单：它对复制安装可复现，并且能覆盖链接引用的文件。

在 Animation 仓根目录执行，清单直接写进 Zen 侧证据目录 `docs/plans/v0.29.0/skill-files.sha256`，再记录清单文件自身的 SHA-256：

```powershell
$skillDir = (Resolve-Path 'animation-agent-cli/skills/animation-cli').Path
$evidenceDir = 'E:\taiyi-soft\zen-agent\docs\plans\v0.29.0'
$manifest = Join-Path $evidenceDir 'skill-files.sha256'
New-Item -ItemType Directory -Force $evidenceDir | Out-Null
$files = [System.Collections.Generic.SortedDictionary[string,string]]::new([StringComparer]::Ordinal)
Get-ChildItem -LiteralPath $skillDir -Recurse -File -Force | ForEach-Object {
    $relative = $_.FullName.Substring($skillDir.Length + 1).Replace('\','/')
    $files.Add($relative, (Get-FileHash -LiteralPath $_.FullName -Algorithm SHA256).Hash.ToLowerInvariant())
}
$lines = foreach ($item in $files.GetEnumerator()) { "$($item.Value)  $($item.Key)" }
[IO.File]::WriteAllText($manifest, (($lines -join "`n") + "`n"), [Text.UTF8Encoding]::new($false))
(Get-FileHash $manifest -Algorithm SHA256).Hash.ToLower()
```

- 清单记录技能包目录下的每一个文件（含 `linked_files` 引用的 `references/common.md` 等链接文件），按相对路径排序，每行 `<sha256>  <relative-path>`。
- `$skillDir` 可指向 Animation 源包或已安装的 `<workspace>/.zen-agent/skills/animation-cli`；复制安装的内容与源包相同，两种指向得到的清单哈希一致。
- 清单使用 UTF-8（无 BOM）和 LF，路径按序号顺序排序，Windows PowerShell 5.1 和 PowerShell 7 生成相同字节。
- 清单只留在证据目录：若临时生成在 Animation 仓根目录，先移入 `docs/plans/v0.29.0/` 再记录哈希；不要把它提交进 Animation 仓。
- 可同时记录 Animation 仓发布提交 SHA（`git -C <animation-repo> rev-parse HEAD`），它只标识发布快照、不覆盖包内容。

### Alternative: server-recorded content_hash

复制安装本身不创建 registry entry，但按下面的序列导入并激活后即可导出：

```powershell
zen skill lifecycle import-package animation-cli --note "v0.8.0 compat record"
zen skill lifecycle list --json        # read skill_registry_entry_id and skill_version_id
zen skill lifecycle activate <skill_registry_entry_id> <skill_version_id>
zen skill lifecycle export-package <skill_registry_entry_id> --note "v0.8.0 compat record"
```

- 该序列不只读取：`import-package` / `activate` 改服务端 registry 状态，`export-package` 在 workspace skills 目录写包，因此不属于上面的只读主命令块。
- `import-package` 对 Blocked 包会失败（报 `blocked filesystem skill package cannot be imported`），因此本备选路径同样受上面的无效包警告约束。
- 没有 ACTIVE 版本时 `export-package` 报 `skill registry entry has no active version`。
- 默认目标是 `exported/<stable_name>`；重复导出时需给 `--target <dir>` 或 `--overwrite`，否则报 `skill package export target already exists`。
- `--note` 渲染进导出 SKILL.md 的 frontmatter（`operator_note` 字段），不是服务端单独一条导出记录。
- `content_hash` 只覆盖 name + version + SKILL.md（形如 `sha256:<hex>`），**不含链接文件**；候选导入的版本用另一种格式 `candidate:<id>:v<n>:<block-count>`。
- 导出的 SKILL.md 由 `render_exported_skill_md` 重新生成（含 operator note 与生成时间），因此对导出文件重算 SHA-256 不会还原出同一个 `content_hash`。
- 命令输出为文本；`--json` 模式下整段位于 `data.text`，逐行含 `skill_registry_entry_id:`、`skill_version_id:` 与 `content_hash:`。

## 采集验证备注

验证基准：`229d4e9d` 为文档提交前基线（2026-12-13），文档本身提交于 `eb0f8394`，第一轮修正为 `455fde81`，第二轮修正为 `9470af82`，第三轮修正为 `21e9f171`，警告与备选序列由 `02c675c6` 补充，最终名称与安装措辞对齐为 `8e48c22e`；命令与字段均对照 HEAD 源码与 `--help` 核实。

- 采集需要本地 `zen-agent-service` 运行。本次编写时 `127.0.0.1:50051` 不可达，因此未捕获任何实时 JSON，只记录字段来源与命令。
- `zen mcp list --json` 的 `data.servers[]` 逐项输出 `config_digest`、`catalog_digest`、`tool_count`；首次 check 完成前 `tool_count` 为 `null`。字段构造见 `bins/zen-agent-cli/src/dispatch/mcp.rs`。
- stdio MCP 服务器没有 catalog snapshot（快照只由 HTTP/SSE 路径写入），因此其 `catalog_digest` 为空；不能把空值当作已核对的目录摘要，stdio 目录以每次连接后重新 check 的结果为准。
- v0.29.0 CLI 未实现 `zen --version`（clap 根命令未启用 version flag，执行报 `unexpected argument '--version'`）。`zen_version` 从 `zen ops status --json` 的 `data.runtime.crate_version` 读取（需服务）。
- 技能目录命令为单数形式 `zen skill catalog list --json`，其 `data.entries[]` 不含 `version`/`digest` 字段，但包含 identity、display、category、readiness、effectiveness、lifecycle 等元数据。`version` 取自 `zen skill packages inspect <skill-name> --json` 的 `data.version`。catalog 与 inspect 的 JSON 都没有 digest 字段。
- 字段源码位置（表中字段名不变）：`crate_version` ← `bins/zen-agent-cli/src/output/mod.rs`（`status_json_value` 的 `data.runtime.crate_version`）；skill `version` ← `bins/zen-agent-cli/src/dispatch/skills.rs`（`skill_package_inspect_data` 的 `version`）；`content_hash` ← `bins/zen-agent-cli/src/output/mod.rs`（`format_skill_package_export`），其文本行经 `dispatch/mod.rs` 的 `rendered_outcome` 在 `--json` 模式下包进 `data.text`。
- `skill.digest` 主来源是本地逐文件清单（见上节）；它与服务端 `content_hash` 的算法和覆盖范围都不同，两者不能互相换算。
- 技能包 frontmatter 校验在 `crates/zen-agent-adapters/src/extensions/filesystem_skill_catalog/frontmatter.rs`：`missing_required_fields` 要求 `name`/`description`/`version`/`category`，`invalid_package` 给出 `0.0.0`、`Block` 与 `is_attachable=false`；Animation 包当前只满足前两项。
- `animation.cli.version` 与 `animation.contract.version` 属于 Animation 仓命令，本仓无法验证，需在 Animation 仓采集后回填（`contract.version` 取 `doctor` 的 `data.clientInfo.contract.schemaVersion`）。

服务恢复后按上表字段重采，并只保留版本、digest 与计数字段。

## v0.30.3 更新（2026-12-17）

- `zen --version` / `zen -V` 已启用：根命令直接离线输出 CLI 版本，兼容记录中的 `zen_version` 既可从 `zen --version` 读取，也可继续从 `zen ops status --json` 的 `data.runtime.crate_version` 读取。
- 新增一键脱敏兼容采集：`zen ops compat-bundle --json [--skill <name>] [--program <id>]`，输出 `schema_version = "zen.compat.bundle/v1"`、`platform`、`zen_cli_version`、`zen_runtime_version`、`programs[]`、`mcp_servers[]` 与 `skills[]`（仅版本、digest 与计数，绝不含凭据值、配置正文或工具输出正文）。
- `skills[].manifest_sha256` 由技能包目录逐文件按 `/` 归一化相对路径排序后生成清单（每行 `<sha256>  <relative-path>`，LF 换行）再对清单计算 SHA-256；服务端从扫描读取的文件内容生成摘要，清单使用 UTF-8（无 BOM）、LF 和按路径的序号排序。服务端未提供可信摘要时输出 `sha256:unavailable`。
- 已获批的上下文 stdio MCP 会话在工具发现成功后，会以 best-effort 方式持久化脱敏目录快照；此后 `zen mcp inspect` / `zen mcp list --json` 对该 stdio 服务器可显示稳定的 `sha256:...` `catalog_digest`。`zen mcp check` 对未建立审批会话的 stdio 服务器仍严格返回 `mcp.stdio_session_context_required`，不放松安全门禁。
- 新增离线预检命令 `zen program doctor <program_id> [--schema-file <path>] [--json]`：校验 programs.toml 语法与字段、可执行路径、SHA-256 摘要、`config_dir` 隔离提示、`secret_env` 存在性探针（仅检查存在且非空，永不打印明文或摘要）及可选 schema 冲突；摘要漂移时给出 `zen program refresh-digest <program_id>` 建议。
- Windows 原生 M1/M3 准入回归已落地到 `zen-agent-app` 测试：`e2e_windows_cjk_space_path_and_junction_cwd_escape` 覆盖中文/空格路径只读成功、目录 junction 越界报 `program.cwd_escape` 与 `--project` 报 `program.flag_denied`；`e2e_windows_action_link_and_pipeline_recover` 覆盖受控写 `action_link` 预写/激活与 `pipeline recover` 不重复提交。旧版本“`zen --version` 未实现”的说明自 v0.30.3 起不再适用。
