# v0.28.1 注释助手 Dogfooding

> **状态：BLOCKED。** 本次没有真实书稿目录，也没有运行中的 zen 服务与已配置的模型/知识库 backend，
> 因此第一章 10 条注未生成。下表与汇总中的 `—` 表示“未测量”，不是 0，也不是通过。
> 唯一实测的是夹具与技能的静态校验（见文末附录），它**不是** dogfooding。

## 环境

- 日期：2026-12-12
- 仓库：`E:\taiyi-soft\zen-agent`，分支 `master`，HEAD `6039efcb`
- 书稿目录：**未提供**。用户未指定真实书稿目录；仓库内只有测试夹具 `tests/fixtures/book-annotation`（含 `00_meta/`、`10_sources/txt/S001.txt`、`30_draft/ch01/01-1.md`、`40_notes/ch01-00{1,2,3}.md`），属夹具，不是真实书稿
- 服务/模型：**不可用**。无 `zen` 进程在运行；`8080` 端口由 `svchost` 占用，与本任务无关。本地二进制存在（`target\release\zen.exe`，不支持 `--version` 和 `-V`，两者均以 exit 2 退出），但未启动服务，也未配置对话模型
- 知识库 backend：**未配置**。仓库内仅有 `.zen-agent/knowledge/zenkb.toml`（`backend_id = "zenkb-local"`）；全仓库不存在 `book-sources.toml`
- skill 安装位置：仅仓库源 `examples/skills/book-annotation/`（`SKILL.md`、`references/note-types.md`、`references/style-template.md`）。未复制到任何书稿工作区的 `skills/book-annotation/`

## 第一章 10 条注

| # | 锚点 | 类型 | 注文件 | 证据数 | 直引匹配 | 采用情况 | 耗时 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | — | — | — | — | — | — | — |
| 2 | — | — | — | — | — | — | — |
| 3 | — | — | — | — | — | — | — |
| 4 | — | — | — | — | — | — | — |
| 5 | — | — | — | — | — | — | — |
| 6 | — | — | — | — | — | — | — |
| 7 | — | — | — | — | — | — | — |
| 8 | — | — | — | — | — | — | — |
| 9 | — | — | — | — | — | — | — |
| 10 | — | — | — | — | — | — | — |

## 汇总

| 指标 | 目标 | 实际 |
| --- | --- | --- |
| 落盘注至少有 source 或显式 needs-check | 100% | — |
| 直引逐字匹配 | 100% | — |
| needs-check 比例 | 记录 | — |
| 平均耗时 | 记录 | — |
| 直接采用或小改后采用 | ≥60% | — |
| 重复/错位/孤儿注 | 0 | — |

## 结论

- [ ] PASS
- [x] BLOCKED（原因：缺少真实书稿目录；无运行中的 zen 服务；无已配置的对话模型与 `book-sources` 知识库 backend。三项缺一不可，导致第一章 10 条真实注文无法生成，上表各项指标一律无法测量。）
- [ ] FAIL（原因：）

### 复现本次 dogfooding 所需的输入

1. **真实书稿目录**：包含 `00_meta/style.md`、`00_meta/note-types.md`、`00_meta/notes-examples/`、`10_sources/txt/`、`30_draft/ch01/`、`40_notes/`，且 `30_draft/ch01/` 内有至少 10 处 `[[注:<标签>]]` 锚点。
2. **运行中的 zen 服务**：在书稿目录启动 `zen`，并配置可用的对话模型（本地二进制 `target\release\zen.exe` 已在仓库，但未启动）。
3. **知识库 backend**：`<book>/.zen-agent/knowledge/book-sources.toml`，内容为 `backend_id = "book-sources"`、`adapter_kind = "filesystem"`、`root = "10_sources/txt"`、`enabled = true`、`prompt_retrieval = "automatic"`、`allow_network = false`、`allow_local_process = false`。
4. **技能安装**：把 `examples/skills/book-annotation` 复制到 `<book>/skills/book-annotation`。

## 附：夹具与技能静态校验（非 dogfooding）

以下命令只验证仓库内的夹具和技能包结构，**不产生**任何真实注文，也不能替代第一章 dogfooding。
2026-12-12 在 `master` / `6039efcb` 执行，两条命令均通过：

```powershell
python scripts\check-book-annotation.py check-book tests\fixtures\book-annotation
# 输出: book ok          exit 0

python scripts\check-book-annotation.py validate-skill examples\skills\book-annotation
# 输出: skill ok         exit 0
```

`check-book` 覆盖：注文 frontmatter、id 唯一性、类型合法、长度区间、锚点能在书稿中找到、`source` 与显式 needs-check 的二选一、source 文件存在、直引逐字匹配、重复/缺注/孤儿注。
本次只对 3 条夹具注跑通，不是 10 条真实注。