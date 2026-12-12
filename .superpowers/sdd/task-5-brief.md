## Task 5: 操作指南与验收记录

**Files:**
- Create: `docs/operations/2026-12-12-book-annotation-guide.md`
- Create: `docs/plans/v0.28.1/validation.md`

**Interfaces:**
- Consumes: Task 1–4 的 skill、检查器、夹具、dogfooding 记录。
- Produces: 安装/使用/失败处理/验收结论。

- [ ] **Step 1: 写操作指南**

创建 `docs/operations/2026-12-12-book-annotation-guide.md`：

````markdown
# 书稿注释助手操作指南（v0.28.1）

## 安装

1. 复制 `examples/skills/book-annotation/` 到书稿的 `skills/book-annotation/`。
2. 或运行 `zen skill catalog create book-annotation --description "社科书稿注释写作助手" --category writing` 后再补内容。
3. 用 `zen skill catalog check book-annotation --json` 校验。

## 书稿目录

```text
00_meta/{style.md,note-types.md,notes-examples/}
10_sources/txt/
30_draft/
40_notes/
skills/book-annotation/
```

## 使用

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
| 无证据 | 输出 needs-check 骨架，不写正文 |
| 直引不匹配 | 降级或标待核，不改引文 |
| 占位符缺失/不唯一 | 停止落盘，列出候选 |
| 重复注 | 提示已有 id |
| 知识库不可用 | 退回 fs.grep/fs.read |

## 检查

```powershell
python scripts/check-book-annotation.py check-book <book>
python scripts/check-book-annotation.py validate-skill <book>/skills/book-annotation
```

## 版本边界

v0.28.1 只交付 skill 与检查器，不改 Rust、不做导出、不做 PDF/Word 批注。
````

- [ ] **Step 2: 写验收记录**

创建 `docs/plans/v0.28.1/validation.md`：

```markdown
# v0.28.1 注释助手验收

## 产物

- skill：`examples/skills/book-annotation/`
- 检查器：`scripts/check-book-annotation.py`
- 夹具：`tests/fixtures/book-annotation/`
- 指南：`docs/operations/2026-12-12-book-annotation-guide.md`
- Dogfooding：`docs/plans/v0.28.1/dogfooding.md`

## 命令与结果

| 命令 | 退出码 | 结果 |
| --- | --- | --- |
| `python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation` | | |
| `python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation` | | |
| `python scripts/tests/test_check_book_annotation.py -v` | | |
| `zen skill catalog check book-annotation --json` | | 服务不可用则记 BLOCKED |
| `zen skill catalog dry-run book-annotation --prompt "为 [[注:示例]] 写一条释义注" --json` | | 服务不可用则记 BLOCKED |

## 放行决定

- [ ] PASS：skill、检查器、夹具、指南全部通过。
- [ ] PARTIAL：skill/夹具通过，真实服务或 dogfooding BLOCKED。
- [ ] BLOCKED：缺少服务/书稿/依赖。

## 备注

- 不改 Cargo 版本、不推送、不打标签。
- 真实书稿结果见 `dogfooding.md`。
```

- [ ] **Step 3: 运行全部检查**

```powershell
python scripts/check-book-annotation.py validate-skill examples/skills/book-annotation
python scripts/check-book-annotation.py check-book tests/fixtures/book-annotation
python scripts/tests/test_check_book_annotation.py -v
git diff --check
```

Expected: 前三条退出码 0；`git diff --check` 无输出。

- [ ] **Step 4: 填写验收结果**

把实际退出码与结果填入 `validation.md`；`zen skill catalog` 两条无法运行时记 `BLOCKED`，不伪造。

- [ ] **Step 5: 提交**

```bash
git add -- docs/operations/2026-12-12-book-annotation-guide.md docs/plans/v0.28.1/validation.md
git commit -m "docs: add v0.28.1 annotation guide and validation record"
```

---


