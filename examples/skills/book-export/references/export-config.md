# export.json 配置

配置文件可只写需要覆盖的字段；缺失字段用默认值；未知字段报错。

默认路径为 `<book>/00_meta/export.json`，缺失时静默使用全部默认值。用 `--config <path>` 显式指定时文件必须存在，否则报 `config_missing`。

## 字段与默认值

| 字段 | 默认值 | 范围/类型 |
| --- | --- | --- |
| `fonts.body` | `宋体` | 非空字符串 |
| `fonts.heading` | `黑体` | 非空字符串 |
| `fonts.footnote` | `宋体` | 非空字符串 |
| `sizesPt.body` | `12` | 8–36 |
| `sizesPt.h1` | `18` | 8–36 |
| `sizesPt.h2` | `15` | 8–36 |
| `sizesPt.h3` | `13` | 8–36 |
| `sizesPt.footnote` | `9` | 8–36 |
| `lineSpacing` | `1.5` | 1–3（错误信息为 `expected a number between 1 and 3`） |
| `firstLineIndentChars` | `2` | 0–4（整数） |
| `marginsCm.top` | `2.54` | 1–5 |
| `marginsCm.bottom` | `2.54` | 1–5 |
| `marginsCm.left` | `3.17` | 1–5 |
| `marginsCm.right` | `3.17` | 1–5 |
| `chapterPageBreak` | `true` | 布尔 |
| `blockquote.indentCm` | `0.75` | 0–3 |
| `blockquote.sizePt` | `10.5` | 8–36 |

说明：

- 范围含端点。数值字段接受小数，`firstLineIndentChars` 必须是整数。
- `fonts`、`sizesPt`、`marginsCm`、`blockquote` 必须是对象，不接受数组或标量。
- 顶层只允许 `fonts`、`sizesPt`、`lineSpacing`、`firstLineIndentChars`、`marginsCm`、`chapterPageBreak`、`blockquote`；其他任何顶层字段（或这些对象下的未知子字段）都报 `config_invalid`。
- 多个配置问题会在同一行 `error:` 中以 `;` 拼接返回。
- `chapterPageBreak` 只控制 H1 是否 `pageBreakBefore`。

## 单位

- 页边距/缩进：cm → twips（1cm = 567 twips）。
- 字号：pt → half-points（1pt = 2）。
- 行距：1.5 → 360 twips（240 × 1.5）。
- 首行缩进：`firstLineIndentChars × body 字号`，再换算 twips（`chars × pt × 20`）。

## 示例

```json
{
  "lineSpacing": 1.5,
  "chapterPageBreak": true,
  "fonts": { "body": "宋体", "heading": "黑体", "footnote": "宋体" }
}
```
