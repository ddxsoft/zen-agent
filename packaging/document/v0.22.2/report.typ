#set page(paper: "a4", margin: 20mm, numbering: "1")
#set text(font: "Noto Sans CJK SC", size: 11pt, lang: "zh")
#set par(justify: false, leading: 0.7em)
#set heading(outlined: false)
#let input = json("report.json")
#let report = input.report
#let sources = input.sources
#heading(level: 1, text(report.title))
#for section in report.sections {
  heading(level: 2, text(section.heading))
  for paragraph in section.paragraphs {
    par([
      #text(paragraph.text)
      #text(size: 8pt, " [" + paragraph.evidence_ids.map(id => str(sources.position(source => source.evidence_id == id) + 1)).join(", ") + "]")
    ])
  }
}
#heading(level: 2, "参考资料")
#for (index, source) in sources.enumerate() {
  block(breakable: false, width: 100%)[
    #text(size: 9pt, weight: "bold", "[" + str(index + 1) + "] " + source.role)
    #par(text(size: 8pt, "Artifact: " + source.artifact_id))
    #par(text(size: 8pt, "Evidence: " + source.evidence_id))
    #par(text(size: 8pt, "Snapshot SHA-256: " + source.frozen_context_sha256))
  ]
}
