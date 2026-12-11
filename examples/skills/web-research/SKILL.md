---
name: web-research
description: Use when a question needs current public sources, attributable claims, or comparison of conflicting sources.
version: 0.1.0
category: research
tags:
  - web
  - citations
---

# Web Research

1. Break the question into up to four subquestions. Search with a single `native.web.search` call using a `queries` array. Prefer primary sources with relevant dates and independent perspectives.
2. Select up to four exact URLs from the search response. Call `native.web.fetch` once for the round. Use `focus` to ask for passages relevant to the subquestions. Follow any cursor only when you need more of that result.
3. Keep task notes on what each passage supports, its date and scope, remaining gaps, and conflicting results. Search snippets help choose sources. Extracted passages with evidence identifiers support citations.
4. If necessary, use a second search and extraction round to address the gaps. The task has eight local dispatch units, four cursor continuations, ten model steps, and a thirty-minute deadline. If an approval is denied or a limit stops a call, use the evidence already available.
5. Submit a JSON object with arrays `claims`, `conflicts`, and `gaps`. Each claim has a unique `claim_id`, `text`, and one to four `citations`. Each citation has `evidence_id`, `start_byte`, `end_byte`, and `quote`. Copy the exact text using half-open UTF-8 byte offsets within the passage. Each conflict uses `text` and `citations` from at least two distinct source URLs. Describe the competing statements and their date or scope. List unsupported facts as strings in `gaps`. Return the JSON without Markdown fences.

After the research, use the workspace's regular artifact workflow in a separate task if the user wants to save notes or the report.
