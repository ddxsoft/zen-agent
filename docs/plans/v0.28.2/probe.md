# v0.28.2 导出 Phase 0 探针

- 日期：2026-12-12（探针运行于 21:47 +08:00）
- Node：v22.15.1
- docx：9.7.1（`<repo>/.zen-agent/skills/docx/node_modules/docx`）
- jszip：3.10.1（`<repo>/.zen-agent/skills/docx/node_modules/jszip`）
- 命令：`node scripts/probe-export-docx.mjs`
- 结果：PROBE_OK
- 观察：footnotes.xml 存在，引用 id 对应，Packer 输出可被 jszip 读取。

## 实际输出

```text
PROBE_OK
docx=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\docx\dist\index.cjs
jszip=E:\taiyi-soft\zen-agent\.zen-agent\skills\docx\node_modules\jszip\lib\index.js
bytes=8596
footnotes=2
```

退出码 0。`resolveDocx()` 未设置 `ZEN_DOCX_MODULE` 时，按 `bookRoot` 及其祖先目录命中
`<repo>/.zen-agent/skills/docx`，从 `docx` 所在目录解析到同层 `jszip`。

`footnotes=2` 是探针正则按数字 id 统计的结果：docx 自带的两条分隔符脚注 id 为 `-1`
（`w:type="separator"`，负号不匹配 `\d+`）与 `0`（`w:type="continuationSeparator"`），
加上正文引用的 `1`，因此命中 `0` 与 `1` 两条。正文引用断言 `refCount === 1 &&
footIds.includes('1')` 已通过。

## 观察到的 OOXML

`word/document.xml` 中带脚注引用的段落（`new TextRun('正文')` + `new FootnoteReferenceRun(1)`）：

```xml
<w:p><w:r><w:t xml:space="preserve">正文</w:t></w:r><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteReference w:id="1"/></w:r></w:p>
```

`word/footnotes.xml`（命名空间声明已省略，其余逐字保留）：

```xml
<w:footnotes xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" ...>
  <w:footnote w:type="separator" w:id="-1">
    <w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>
      <w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r>
      <w:r><w:separator/></w:r></w:p>
  </w:footnote>
  <w:footnote w:type="continuationSeparator" w:id="0">
    <w:p><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>
      <w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r>
      <w:r><w:continuationSeparator/></w:r></w:p>
  </w:footnote>
  <w:footnote w:id="1">
    <w:p><w:r><w:rPr><w:rStyle w:val="FootnoteReference"/></w:rPr><w:footnoteRef/></w:r>
      <w:r><w:t xml:space="preserve">脚注一</w:t></w:r></w:p>
  </w:footnote>
</w:footnotes>
```

`word/_rels/document.xml.rels` 中脚注部件的关联：

```xml
<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/footnotes" Target="footnotes.xml"/>
```

包内 `word/` 部件：`document.xml`、`footnotes.xml`、`endnotes.xml`、`styles.xml`、
`numbering.xml`、`settings.xml`、`comments.xml`、`fontTable.xml` 及各自的 `_rels`。
footnotes 部件由 docx 按 `footnotes` 选项自动挂接，无需手工补 relationship。

## 结论

Phase 0 门禁通过：docx 9.7.1 能产出 Word 原生脚注（`w:footnoteReference` + `w:footnotes` 部件
+ rels 关联），Packer 的 Buffer 可被同层 jszip 3.10.1 读取并解包，模块解析在未设置环境变量时
即可命中 `.zen-agent/skills/docx`。Task 2 可以继续。

已知边界：本探针只验证单节、单脚注、纯文本场景；多节、跨节编号、脚注与页眉页脚共存未覆盖。