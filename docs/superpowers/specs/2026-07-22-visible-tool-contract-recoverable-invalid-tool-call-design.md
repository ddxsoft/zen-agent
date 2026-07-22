# Zen Agent v0.15.4 Visible Tool Contract And Recoverable Invalid Tool Call

> Date: 2026-07-22
> Version: **v0.15.4**
> Status: Approved; plan amended after design/plan review (2026-07-22)
> Implementation plan: `docs/superpowers/plans/2026-07-22-v0.15.4-visible-tool-contract-recoverable-invalid-tool-call.md`
> (mirror: `docs/plans/v0.15.4/2026-07-22-v0.15.4-visible-tool-contract-recoverable-invalid-tool-call.md`)
> Review amendments: gate `Option` scope; tools paired with ToolCalls; empty name
> remains fail-closed; outcome reject marker for budget; dedicated provider-id
> journal helper; same-batch budget rules; request-scoped exact-name note.
> Baseline: v0.15.3 tag (`v0.15.3`) — ACP compatibility / Zed local packaging closed;
> this patch does not reopen ACP Registry, auth, or editor packaging scope.
> Problem: `zen chat` fails with `policy rejected tool: native` when the model
> truncates or invents a tool name (for example the `native.*` prefix) instead of
> using a full visible tool name such as `native.fs.list`.

## 1. Goal

v0.15.4 is a focused post-v0.15.3 runtime/UX patch. Stop treating unknown or
invisible model tool names as a fatal turn failure that bubbles as an opaque
`category: unknown` RPC error. Enforce a **visible-tool name contract** before
policy, return a non-executing tool result so the model can retry with a correct
name, harden tool descriptions to reduce recurrence, and classify operator
errors as `tool`.

Success means:

1. A model call with `tool_name = "native"` does not execute any tool and does
   not take the StaticPersonalPolicy allowlist deny path as the primary outcome.
2. The same turn can continue: the invalid call is recorded, a tool result is
   appended to the model message list, and the turn loop invokes the model again.
3. A correct call such as `native.fs.list` is unchanged.
4. True policy/sandbox/execution failures remain fail-closed by default.
5. CLI operator errors for this class use `category: tool`.

## 2. Problem Statement

Observed operator symptom:

```text
category: unknown
error: RPC failed (Internal error): policy rejected tool: native
```

Root cause chain:

1. Provider payloads expose only full `ToolSpec.name` values (for example
   `native.fs.list`). Toolset labels are not sent as function names.
2. Some models still emit a literal tool name `native` (prefix truncation or
   hallucination).
3. The runtime resolves no registration for `native`, then
   `StaticPersonalPolicyEvaluator` denies with `tool is not allowlisted`.
4. The failure is returned as `ToolCallExecutionOutcome::Failed`, which claims a
   Failed terminal and surfaces an Err to `zen chat`. The model never receives a
   tool result and cannot self-correct in-turn.
5. `format_operator_error` falls through to `category: unknown`.

This is a **model tool-name contract** failure, not an MCP configuration failure
and not a workspace authorization failure.

## 3. Decision

Adopt the layered approach **Visible-tool contract + recoverable invalid tool
call** (design option C from brainstorming):

| Layer | Decision |
| --- | --- |
| Validation | Before policy, require `tool_name` to be in the **current turn visible tool set** (same names as `ChatCompletionRequest.tools[].name`). |
| Recovery | Unknown/invisible names produce a non-executing rejected tool completion and a `tool` role message, then **Continue** the turn loop. |
| Bound | Cap recoverable unknown-tool retries per turn at **2**. Exceeding the cap fail-closes. |
| Prevention | Append a short exact-name constraint to visible tool descriptions and/or a fixed tool-use system note at model-call start. |
| Correction | **No** automatic rename, fuzzy match, or single-candidate rewrite (`native` must not silently become `native.fs.list`). |
| Policy | Real policy deny, sandbox deny, and tool execution failures keep existing fail-closed defaults. |
| CLI | Classify this class as `category: tool`. |

## 4. Architecture And Ownership

```text
ModelCompletion (tools snapshot T)
  → tools: exact visible ToolSpec.name list (= T)
  ← tool_calls[]  paired with T
       │
       ▼
VisibleToolNameGate  (only if visible_tool_names = Some(T); before PolicyEvaluator)
  ├─ visible_tool_names = None → skip gate (operator tool: path)
  ├─ empty tool_name → existing fail-closed invalid path
  ├─ not in T → recoverable reject + tool_result + Continue (budgeted)
  └─ in T → existing execute_registered_tool_request / policy / sandbox
```

Ownership:

| Concern | Owner |
| --- | --- |
| Visible tool set for the turn | Existing `list_visible_tools_for_model` / `ModelCallStartService` outcome |
| Name gate + recoverable reject | `ToolService` / model tool-call orchestration |
| Journal contract kind | Domain `ToolRuntimeContractKind` (additive) |
| Description / system note hardening | Model call start / tool projection path |
| Operator error category | `zen-agent-cli` `format_operator_error` |

Service remains the only truth owner for session, turn, tool records, and policy.
CLI/TUI stay thin.

## 5. Visible-Tool Contract

### 5.1 Authoritative set

For each model tool-call batch in a turn, the allowed names are exactly the
`name` fields of the tools prepared for that completion request (the visible
tool list already filtered for scope, permission, toolset, sandbox, and
availability). Do not invent a second allowlist.

### 5.2 Gate timing and scope

The gate applies **only** to model turn-loop tool calls that carry an explicit
visible-tool snapshot from the completion that produced those `tool_calls`.

In `execute_model_requested_tool_call` (or the immediate shared helper it calls),
after the existing empty-name check and **before**
`PolicyEvaluatorPort::evaluate_tool_request`:

1. If `visible_tool_names` is `None` → **do not run the gate** (operator
   `tool:` prompt path and any legacy caller keep today's registered-tool +
   policy behavior).
2. If `visible_tool_names` is `Some(names)` and `tool_name` is not in `names`
   → recoverable unknown/invisible path.
3. Otherwise continue with today's registered-tool + policy flow.

`visible_tool_names` must be the exact `ToolSpec.name` list from the
`ChatCompletionRequest.tools` used for **that** completion. It must travel
paired with the resulting `ToolCalls` through completion retry → turn loop →
tool orchestration → `ExecuteToolCallInput`. The gate **must not** re-query
`list_visible_tools_for_model` / registry filters (drift risk).

Default empty `Vec` must never mean “enable gate with zero tools.” Use
`Option<Vec<String>>` / `Option<Arc<[String]>>` so absence disables the gate.

### 5.3 Contract kind

Add an additive domain contract kind, for example:

- `ToolRuntimeContractKind::UnknownOrInvisibleTool`
- wire / string form: `unknown_or_invisible_tool`

Do not overload `PolicyRejected` for this case. Policy was never the right
semantic owner when the name was not a visible tool.

**Empty tool names stay on the existing fail-closed path**
(`persist_invalid_model_tool_call` → `ToolCallExecutionOutcome::Failed` → task
FAILED). They are **not** merged into recoverable `UnknownOrInvisibleTool` in
v0.15.4. This preserves current correlation smokes and avoids inventing a
provider `tool_call_id` for a nameless call.

## 6. Recoverable Invalid Tool Call Flow

### 6.1 Happy recovery path

```text
tool_name = "native" (Some(visible) present; name not in set)
  → create ToolCallRecord with provider tool_call_id when available
  → append ToolCallRequested
  → append ToolCallCompleted(
        outcome=Rejected,
        contract_kind=unknown_or_invisible_tool,
        tool_call_id = provider id (same id as ModelMessage::tool)
     )
  → do NOT evaluate policy
  → do NOT run sandbox
  → do NOT charge budget
  → do NOT mutate workspace
  → build ModelMessage::tool(provider_tool_call_id, name, error_payload)
  → return Executed(RegisteredToolExecutionOutcome {
        tool_result_message,
        is_unknown_or_invisible_reject: true,  // or contract_kind marker
        ...
     })
  → orchestrator increments turn counter; if within budget, pushes tool_result
    and Continues; if over budget, fail-closes
  → turn loop calls the model again with updated messages (when Continue)
```

The `Executed` variant here means “handled for the turn loop,” not “tool
backend ran.” Journal and `contract_kind` must make the rejection auditable.

Do **not** reuse `append_non_executed_tool_outcome` alone for this path: that
helper synthesizes a non-provider `tool_call_id` and does not create a
`ToolCallRecord` / `ToolCallRequested` pair. v0.15.4 requires a dedicated
helper that keeps **provider `tool_call_id`** identical across record, journal,
and `ModelMessage::tool`.

### 6.2 Tool result payload (model-facing)

The tool result content must be redaction-safe and bounded. Required facts:

- The requested name was rejected because it is not a visible tool for this turn.
- The model must call a tool using an **exact** name from the provided list.
- A bounded list of visible tool names for this turn (hard cap: **64** names;
  truncate with an explicit remainder count if longer). Prefer listing names
  only; do not dump full schemas.
- Explicit instruction: do not use toolset labels or prefixes as tool names.

Do not include secrets, absolute unauthorized paths, or raw provider payloads.

### 6.3 Per-turn retry budget

Maintain a turn-scoped counter of recoverable unknown/invisible tool outcomes.

| Count | Behavior |
| --- | ---: |
| 1..=2 | Recoverable: tool_result + Continue |
| >2 | Fail-closed: claim Failed terminal, surface operator error |

The counter increments only for this contract kind, not for successful tools or
approval waits.

**Counting seam (required):** `RegisteredToolExecutionOutcome` (or equivalent
return) must expose an explicit marker such as
`is_unknown_or_invisible_reject: bool` or
`contract_kind: Option<ToolRuntimeContractKind>` so the orchestrator can count
without parsing tool-result JSON. Passing a bare `&mut u32` through owned /
`Clone` input structs is not an acceptable API.

**Same-batch behavior:** If one model response contains multiple tool_calls,
process them serially with a shared turn counter. The first two unknown/
invisible rejects in the turn remain recoverable (tool_results appended). The
third and later unknown/invisible rejects in that turn return
`ToolCallExecutionOutcome::Failed`, claim the Failed terminal, and do **not**
Continue. Already-appended tool_results from earlier calls in the batch remain
in journal/messages; no attempt to invent missing tool_results for the failed
call beyond the Failed path's existing recording.

### 6.4 Fail-closed cases that stay fail-closed

Unchanged by this design unless an implementation plan explicitly expands later:

- Empty / missing tool name (existing invalid-model-tool-call path)
- Operator `tool:` prompt path (`visible_tool_names = None`)
- StaticPersonalPolicy deny for a **visible** tool (for example MCP grant missing)
- Sandbox reject
- Tool backend failure after allow
- Draft mode forbidding tools / empty tool_calls list fail-fast
- Turn cancellation / terminal already claimed
- Unknown/invisible reject count exceeding the per-turn budget

## 7. Prevention Hardening

### 7.1 Tool description note

For each tool projected into the provider request, ensure the description
contains a short exact-name constraint, for example:

> Call this tool only with the exact name `<ToolSpec.name>`. Do not use prefixes
> or toolset labels as the tool name.

Prefer a deterministic suffix/prefix applied at projection time so registry
source specs stay free of duplicated prose if desired.

### 7.2 Model-call start note

When tools are non-empty, add one fixed, short tool-use system or developer note
stating that function names must match the provided tools list exactly.

Inject the note only into the **per-request messages clone** used to build
`ChatCompletionRequest` (for example in model completion retry). Do **not**
append it permanently into the turn's durable `messages` / session transcript.
Deduplicate within that request clone if an equivalent note is already present.

### 7.3 Explicit non-corrections

- No renaming of `native.fs.*` tools in this design.
- No exposing toolset strings as callable function names.
- No single-candidate auto-fixup from `native` to `native.fs.list`.

## 8. Operator Surface

### 8.1 CLI error classification

Extend `bins/zen-agent-cli/src/lib.rs` `format_operator_error` so messages that
contain `unknown_or_invisible_tool`, `not a visible tool`, or the stable English
reason string for this contract classify as:

```text
category: tool
```

Keep `policy rejected tool` classification separate when it remains a true policy
deny for a visible tool. Prefer matching the new contract markers first.

### 8.2 Chat UX

When recovery succeeds, `zen chat` may only show the eventual assistant text.
That is acceptable. Journal and TUI `ToolCallCompleted` remain the audit trail.

Do **not** add chat stderr spam for recoverable rejects in the first delivery.
Journal and TUI remain sufficient. A future optional verbose flag may surface it.

### 8.3 Operator workaround (unchanged)

MCP inventory remains an operator CLI concern (`zen mcp list`, etc.). This
design does not add a chat-only “list MCP servers” tool.

## 9. Testing

Mandatory focused coverage:

1. Model returns `native` while visible tools include `native.fs.list` → no
   execution, no primary `policy rejected tool: native` outcome, tool_result
   present, turn Continues and can complete.
2. Model returns a random name `foo.bar` → same recoverable behavior.
3. Model returns `native.fs.list` → existing allow/execute behavior unchanged.
4. More than two unknown/invisible names in one turn (including same-batch third)
   → fail-closed.
5. Visible MCP/native tool that is truly policy-denied → still fail-closed with
   policy semantics (not reclassified as unknown_or_invisible_tool).
6. Operator `tool:unknown.tool` path → still policy-deny / fail-closed (gate off).
7. Empty model tool name → still fail-closed on existing invalid path.
8. CLI `format_operator_error` maps this class to `category: tool`.
9. Journal/events assert `contract_kind = unknown_or_invisible_tool`, Rejected
   outcome, provider `tool_call_id` alignment, and no budget charge.

Use stub/fake chat models that emit controlled `ModelToolCall` names. Prefer
app-level smoke over full workspace gates unless release owner requires more.
Do not treat green results on operator `tool:` smokes as proof that the model
visible-tool gate works.

## 10. Rollout And Rollback

- Ship behind normal package tests; no migration, no SQLite schema change
  expected unless event payload enums require additive serialization support
  already covered by existing event versioning.
- Rollback: revert the gate/recovery commits; behavior returns to today's
  fail-closed policy-deny path. No data wipe.

## 11. Non-Goals

- Automatic tool-name correction or fuzzy matching
- Renaming the `native.*` tool catalog
- Making all policy/sandbox failures recoverable
- ACP / Registry / editor packaging changes (remain closed at v0.15.3)
- New chat tool for listing MCP servers
- Unrelated scheduler / skills / channel features
- Workspace-wide PASS claims without explicit release-owner runs
- Declaring v0.16.0 scope inside this patch

## 12. Implementation Handoff

After this spec is accepted, create a **v0.15.4** implementation plan under
`docs/superpowers/plans/` (and mirror under `docs/plans/v0.15.4/` if the repo
keeps versioned plan trees), via `writing-plans`, with red → green focused tests
first, then:

1. Domain contract kind additive change
2. Visible-set plumbing into tool execution
3. Recoverable reject + retry budget + Continue path
4. Description / model-call note hardening
5. CLI category mapping
6. Focused smoke evidence

Primary touch candidates (non-exhaustive):

- `crates/zen-agent-domain/src/tool_call.rs`
- `crates/zen-agent-app/src/app/services/tool.rs`
- `crates/zen-agent-app/src/app/services/model_tool_call.rs`
- `crates/zen-agent-app/src/app/services/model_call_start.rs` / tool projection
- `crates/zen-agent-app/src/app/boundaries/tool.rs` / `model.rs` (failure vs continue)
- `bins/zen-agent-cli/src/lib.rs` (`format_operator_error`)
- New or extended app smoke tests under `crates/zen-agent-app/tests/`

## 13. Acceptance Checklist

- [ ] Unknown/invisible tool names are gated before policy when
      `visible_tool_names = Some(...)`.
- [ ] Gate is disabled for operator `tool:` prompts (`visible_tool_names = None`).
- [ ] Visible-tool snapshot is paired with the completion that produced the
      tool_calls; gate does not re-resolve registry filters.
- [ ] Recoverable path records Rejected + `unknown_or_invisible_tool` with
      provider `tool_call_id` aligned across record/journal/tool message.
- [ ] Tool result is appended and the turn Continues within the retry budget.
- [ ] Retry budget overflow (including same-batch third reject) fail-closes.
- [ ] Empty tool names remain fail-closed on the existing invalid path.
- [ ] True policy deny for visible tools remains fail-closed.
- [ ] No auto-rename of tool names.
- [ ] Tool description hardening is present; exact-name note is request-scoped.
- [ ] CLI category is `tool` for this class.
- [ ] Focused tests above are green.
