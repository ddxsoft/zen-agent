# v0.28.1 注释助手验收

> **结论：PARTIAL。** skill、检查器、夹具与指南通过；`zen skill catalog` 两条命令因无运行中的 zen 服务而 BLOCKED；真实书稿 dogfooding 同样 BLOCKED（见 `docs/plans/v0.28.1/dogfooding.md`）。

## 产物

- skill：`examples/skills/book-annotation/`
- 检查器：`scripts/check-book-annotation.py`
- 夹具：`tests/fixtures/book-annotation/`
- 指南：`docs/operations/2026-12-12-book-annotation-guide.md`
- Dogfooding：`docs/plans/v0.28.1/dogfooding.md`

## 环境

- 日期：2026-12-12
- 仓库：`E:\taiyi-soft\zen-agent`，分支 `master`，交付特性头 `7fc4d5c2`（最终复核修复提交紧随其后）
- Python：可用（`python`）
- zen：`e:\taiyi-soft\zen-agent\target\release\zen.exe`（PATH 上的 `zen`），**无运行中的服务**

## 命令与结果

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation` | 0 | `skill ok` |
| `python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation` | 0 | `book ok` |
| `python scripts/tests/test_check_book_annotation.py -v` | 0 | `Ran 35 tests ... OK`（35/35 通过；最终复核新增 14 条） |
| `zen skill catalog check book-annotation --json` | 4 | **BLOCKED**：`{"schema_version":1,"ok":false,"error":{"category":"service_unreachable","code":"UNAVAILABLE","message":"RPC failed (UNAVAILABLE): tcp connect error"}}` |
| `zen skill catalog dry-run book-annotation --prompt "为 [[注:示例]] 写一条释义注" --json` | 4 | **BLOCKED**：同上，`service_unreachable` / `UNAVAILABLE` / `tcp connect error` |
| `git diff --check` | 2 | 仅报 5 条**既有**告警：`.superpowers/sdd/task-1..5-brief.md` 末行多余空行（本任务未改动这些文件）；本次新增的两个文档无告警 |

## 放行决定

- [ ] PASS：skill、检查器、夹具、指南全部通过。
- [x] PARTIAL：skill/检查器/夹具/指南通过，真实服务与 dogfooding BLOCKED。
- [ ] BLOCKED：缺少服务/书稿/依赖。

### 判定依据

- 静态部分（skill 结构、夹具布局与注文规则、35 条单元测试）全部实测通过，指南已落盘。
- `zen skill catalog check/dry-run` 以退出码 4 失败，错误类别为 `service_unreachable`；按约定记 **BLOCKED**，不记为 PASS。
- 真实 dogfooding 因缺少真实书稿目录、运行中的 zen 服务、已配置的对话模型与 `book-sources` 知识库 backend 三项输入而 BLOCKED；`dogfooding.md` 的 10 条注表全部为“未测量（—）”。
- 因此整体不满足 PASS 条件；同时静态交付物齐备，也不是全量 BLOCKED，故记 **PARTIAL**。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 最终复核修复提交紧随交付特性头 `7fc4d5c2`，只改检查器、测试、skill 参考文档、指南与本记录；复核后 35 条测试、`validate-skill`、`check-book` 全部通过，但真实服务与 dogfooding 仍未测量，结论保持 **PARTIAL**。
- 真实书稿结果见 `dogfooding.md`。
- 复跑 dogfooding 所需输入见 `dogfooding.md` 末尾“复现本次 dogfooding 所需的输入”。
- `git diff --check` 的 5 条告警来自既有 `.superpowers/sdd/task-*-brief.md` 的 EOF 空行，与 v0.28.1 交付文件无关；最终复核修复提交只含检查器、测试、skill 文档、指南与本记录。
