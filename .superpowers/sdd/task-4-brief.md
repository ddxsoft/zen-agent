## Task 4: 第一章 Dogfooding

**Files:**
- Create: `docs/plans/v0.28.1/dogfooding.md`

**Interfaces:**
- Consumes: `book-annotation` skill、`check-book-annotation.py`。
- Produces: 10 条真实注文与指标记录；无书稿/服务时记录 `BLOCKED`。

- [ ] **Step 1: 写记录模板**

创建 `docs/plans/v0.28.1/dogfooding.md`：

```markdown
# v0.28.1 注释助手 Dogfooding

## 环境

- 日期：
- 书稿目录：
- 服务/模型：
- 知识库 backend：
- skill 安装位置：

## 第一章 10 条注

| # | 锚点 | 类型 | 注文件 | 证据数 | 直引匹配 | 采用情况 | 耗时 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 1 | | | | | | | |
| 2 | | | | | | | |
| 3 | | | | | | | |
| 4 | | | | | | | |
| 5 | | | | | | | |
| 6 | | | | | | | |
| 7 | | | | | | | |
| 8 | | | | | | | |
| 9 | | | | | | | |
| 10 | | | | | | | |

## 汇总

| 指标 | 目标 | 实际 |
| --- | --- | --- |
| 落盘注至少有 source 或显式 needs-check | 100% | |
| 直引逐字匹配 | 100% | |
| needs-check 比例 | 记录 | |
| 平均耗时 | 记录 | |
| 直接采用或小改后采用 | ≥60% | |
| 重复/错位/孤儿注 | 0 | |

## 结论

- [ ] PASS
- [ ] BLOCKED（原因：）
- [ ] FAIL（原因：）
```

- [ ] **Step 2: 准备真实书稿工作区**

在用户提供的书稿目录（没有就用临时目录并记 `BLOCKED`）执行：

```text
book/
├─ 00_meta/style.md
├─ 00_meta/note-types.md
├─ 00_meta/notes-examples/
├─ 10_sources/txt/
├─ 30_draft/ch01/
├─ 40_notes/
└─ skills/book-annotation/
```

复制 skill：

```powershell
Copy-Item -Recurse examples\skills\book-annotation <book>\skills\book-annotation
```

配置知识库（若使用）：

```toml
backend_id = "book-sources"
display_name = "书稿文献"
adapter_kind = "filesystem"
root = "10_sources/txt"
enabled = true
required = false
prompt_retrieval = "automatic"
allow_network = false
allow_local_process = false
credential_refs = []
```

保存为 `<book>/.zen-agent/knowledge/book-sources.toml`，重启服务。

- [ ] **Step 3: 生成 10 条注**

在书稿目录启动 `zen`，执行：

```text
/skill book-annotation
为 [[注:<标签>]] 写一条 <释义|考据|互文> 注
```

每条：核对证据表 → 选稿或要求改写 → 确认落盘。首次 `fs.write`/`fs.edit` 各选一次 `Session`。

- [ ] **Step 4: 运行检查并记录**

```powershell
python scripts\check-book-annotation.py check-book <book>
```

Expected: `book ok`；若有错误，修复后重跑，并把错误与修复写进记录。

把 10 条注的指标填入 `docs/plans/v0.28.1/dogfooding.md`。没有真实书稿或服务时：

- 在“结论”勾选 `BLOCKED`；
- 写明缺什么（书稿目录/服务/知识库/模型）；
- 不填造指标。

- [ ] **Step 5: 提交**

```bash
git add -- docs/plans/v0.28.1/dogfooding.md
git commit -m "docs: record v0.28.1 book annotation dogfooding"
```

---


