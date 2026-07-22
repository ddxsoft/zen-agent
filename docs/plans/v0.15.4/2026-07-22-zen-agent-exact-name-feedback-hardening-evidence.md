# Zen Agent Exact-Name Feedback Hardening — Implementation Evidence

> Execution date: 2026-07-22  
> Spec: `docs/superpowers/specs/2026-07-22-visible-tool-exact-name-feedback-hardening-design.md`  
> Plan: `docs/superpowers/plans/2026-07-22-visible-tool-exact-name-feedback-hardening.md`  
> Status: focused hardening complete; workspace gates NOT RUN.

## Scope

Strengthen prevention note and recoverable reject feedback after v0.15.4 field
evidence showed models still calling `native` three times until budget fail-closed.

- `suggested_exact_tool_names` + `SUGGESTED_EXACT_NAME_LIST_CAP = 16`
- Stronger request-scoped `TOOL_USE_EXACT_NAME_NOTE`
- Reject JSON: `suggested_exact_names`, optional guidance-only `did_you_mean`
- Budget remains **2** (unchanged)
- No auto-rename / no flat naming

## Commits

| Commit | Summary |
| --- | --- |
| `af94c563` | domain suggestion helper + cap |
| `0225ce26` | app exact-name note + suggestion feedback |

## Focused verification (2026-07-22)

| Target | Observed counts | Status |
| --- | ---: | --- |
| `zen-agent-domain::tool_approval_domain_smoke` | 26/0/0 | PASS |
| `zen-agent-app::visible_tool_contract_smoke` | 7/0/0 | PASS |
| `zen-agent-app::tool_turn_loop_smoke` | 37/0/0 | PASS |
| `zen-agent-app::tool_approval_runtime_smoke` (`policy_rejected_tool_records`) | 1/0/0 | PASS |
| `cargo fmt --all -- --check` | — | PASS |
| `git diff --check` | — | PASS |

Budget smokes (`budget_*` in `visible_tool_contract_smoke`) remain green: third
reject still fail-closed with budget = 2.

## Non-Goals (confirmed)

- No flat/snake_case rename of dotted tools
- No silent fuzzy / auto-rename execution
- `did_you_mean` never rewrites `ModelToolCall.tool_name`
- No budget increase

## Release-owner optional gates

| Gate | Status |
| --- | --- |
| `cargo test --workspace` | NOT RUN |
| `cargo clippy --workspace --all-targets -- -D warnings` | NOT RUN |
