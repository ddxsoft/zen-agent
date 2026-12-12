# 书稿注释助手操作指南（v0.28.1）

## 安装

1. 复制 `examples/skills/book-annotation/` 到书稿的 `skills/book-annotation/`。
2. 或运行 `zen skill catalog create book-annotation --description "社科书稿注释写作助手" --category writing` 后再补内容。
3. 用 `zen skill catalog check book-annotation --json` 校验。该命令需要**运行中的 zen 服务**；服务未启动时返回 `service_unreachable`（退出码 4），此时改用下方的离线检查。

## 书稿目录

```text
00_meta/{style.md,note-types.md,notes-examples/}
10_sources/txt/
30_draft/
40_notes/
skills/book-annotation/
```

## 文风模板

`skills/book-annotation/references/style-template.md` 是**文风模板**（文风宪章模板）。把它复制到书稿的 `00_meta/style.md`，再按实际写法改写；它约束人称、语气、句式禁令与引注格式。写“禁令”比写“要学术”有效。

## 注文格式

注文写在 `40_notes/<id>.md`，frontmatter 至少包含：

```yaml
---
id: ch01-001
type: 释义
anchor: "理性化在这里还不是一个完成的概念"
status: draft
sources:
  - source_id: S001
    locator: p.1
    quote: "理性化在这里还不是一个完成的概念"
    mode: direct
---
```

`id` 必须是 `chNN-NNN` 且与文件名一致；`status` 只接受 `draft`、`checked`、`needs-check`。`anchor` 必须是写回后仍留在正文里的原句，不是 `[[注:标签]]` 的标签。`needs-check` 允许 `sources` 为空，但注文正文必须含 `[待核]`。

### source 的 `mode` 取值

- `direct`（**逐字引文**）：`quote` 必须是 `10_sources/txt/<source_id>.txt` 中**精确**的连续子串；检查器会逐字比对，不匹配即报错。
- `paraphrase`（**转述，不要求逐字**）：`quote` 允许是概括或改写，不参与逐字比对；但 `source_id` 与 `locator` 仍为必填，不能借此编造来源。

`mode` 只接受这两个值，写错会被检查器判为 `unknown source mode`。

## 使用

需要运行中的 `zen` 服务/会话（`/skill` 与会话内工具都经由它执行）；服务未启动时只能做下方离线检查。

1. 正文写 `[[注:短标签]]`。
2. `/skill book-annotation`。
3. 说“为 [[注:标签]] 写一条考据注”。
4. 先看证据表，再选 A/B/C 稿。
5. 确认后 skill 写 `40_notes/<id>.md` 并把占位符替换为 `[^id]`。

## 首次审批

`fs.write`、`fs.edit` 各自首次会弹一次审批；选 `Session` 后该工具本会话复用。不要用 `approval.enabled=false` 当免审开关。

## 失败处理

| 情况 | 行为 |
| --- | --- |
| 无证据 | 输出 needs-check 骨架，注文正文含 `[待核]`，不写正文 |
| 直引不匹配 | 降级为 `paraphrase` 或标注待核，不改引文本身 |
| 占位符缺失/不唯一 | 停止落盘，列出候选 |
| 重复注 | 提示已有 id |
| 知识库不可用 | 退回 `native.fs.grep` / `native.fs.read` 搜 `10_sources/txt/` |

## 检查

```powershell
python scripts/check-book-annotation.py check-book <book>
python scripts/check-book-annotation.py validate-skill <book>/skills/book-annotation
```

两条命令均为离线静态检查，不依赖 zen 服务；通过时分别输出 `book ok`、`skill ok`，退出码 0。

`check-book` 覆盖：注文 frontmatter、id 唯一性、文件名与 id 一致、类型合法、长度区间（`needs-check` 骨架除外）、锚点可在 `30_draft/` 找到、`source` 与显式 needs-check 的二选一、`direct` 的 source 文件存在并逐字匹配、重复/缺注/孤儿注。

## 版本边界

v0.28.1 只交付 skill 与检查器，不改 Rust、不做导出、不做 PDF/Word 批注。
