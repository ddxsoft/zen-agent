# Zen Agent Visible Tool Exact-Name Feedback Hardening

> Date: 2026-07-22  
> Status: **Implemented** (focused hardening; evidence recorded 2026-07-22)  
> Parent: `docs/superpowers/specs/2026-07-22-visible-tool-contract-recoverable-invalid-tool-call-design.md`  
> Implementation plan: `docs/superpowers/plans/2026-07-22-visible-tool-exact-name-feedback-hardening.md`  
> (mirror: `docs/plans/v0.15.4/2026-07-22-visible-tool-exact-name-feedback-hardening.md`)  
> Version posture: focused hardening on top of **v0.15.4** (no rename / no flat naming)  
> Budget: keep `UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET = 2` (explicitly unchanged)

## 1. Goal

Improve prevention and recovery feedback so models that truncate toolset
prefixes (for example `native`) are more likely to retry with an **exact**
visible name such as `native.fs.list` — without silent auto-rename, without
flattening the dotted naming contract, and without changing the per-turn
retry budget.

Success means:

1. Request-scoped system note explicitly forbids toolset/namespace prefixes.
2. Recoverable reject tool_result includes a **prefix-scoped suggestion list**
   (`suggested_exact_names`) derived from this turn’s visible tools.
3. When exactly one suggestion exists, tool_result may include `did_you_mean`
   as **guidance only** (never applied as execution rename).
4. Retry budget remains **2**; same-batch / fail-closed rules from v0.15.4 stay.
5. Operator `tool:` path, empty-name fail-closed, and true policy deny unchanged.

## 2. Motivation (field evidence)

Live `zen chat` sessions after v0.15.4 still failed with:

```text
category: tool
error: ... unknown_or_invisible_tool: not a visible tool (retry budget exceeded)
```

Journal for those turns shows three sequential `tool_name = "native"` rejects.
Exact names were already advertised in `tools[].name` and in capped
`visible_tool_names`. The model ignored both. Hermes-style silent fuzzy rename
is out of scope (parent Non-Goal). This patch strengthens **attention** and
**actionable feedback** only.

## 3. Non-Goals

- No flat/snake_case renaming of `native.fs.*` / `mcp.*`.
- No silent auto-rename / difflib fuzzy execution (Hermes `_repair_tool_call`).
- No applying `did_you_mean` to rewrite `ModelToolCall.tool_name`.
- No budget change (stays 2).
- No chat stderr spam for recoverable rejects.
- No ACP / Registry / schema migration scope.

## 4. Design

### 4.1 Prevention — stronger request-scoped note

Replace / extend `TOOL_USE_EXACT_NAME_NOTE` (still request-clone only) to a
fixed English string that includes:

- Function names must match the provided `tools` list **exactly**.
- Do **not** call toolset or namespace prefixes as tool names (example: do not
  call `native`; call a full name such as `native.fs.list` if present).
- Do not invent names.

Keep description suffix from v0.15.4 (`exact name \`<ToolSpec.name>\``).

Injection rules unchanged: clone messages for `ChatCompletionRequest`;
dedupe if note already present; never write into durable turn `messages`.

### 4.2 Correction — suggestion fields on reject payload

Extend `build_unknown_or_invisible_tool_result_json` (and merged contract JSON)
with:

| Field | Type | Rule |
| --- | --- | --- |
| `suggested_exact_names` | `string[]` | From this turn’s `visible_tool_names`, keep names where `name == requested` is false and (`name.starts_with(requested + ".")` **or** `name.starts_with(requested + "_")`). Preserve visible-list order. Cap at `SUGGESTED_EXACT_NAME_LIST_CAP` (default **16**). |
| `suggested_exact_names_remainder` | `u32` | Count of truncated suggestions beyond the cap (0 if none). |
| `did_you_mean` | `string` optional | Present **only** when `suggested_exact_names.len() == 1` after filtering (before or after cap: use the unique match). Value is that exact name. |

Message text should mention:

- If suggestions non-empty: prefer calling one of `suggested_exact_names`.
- If `did_you_mean` present: explicitly say the runtime will **not** auto-rename;
  the model must emit that exact name on the next tool call.
- Existing guidance: do not use toolset labels/prefixes.

Keep existing fields: `error`, `message`, `requested_tool_name`,
`visible_tool_names`, `visible_tool_names_remainder`, `contract_kind`.

Authority set for suggestions is the **same** Option-scoped visible snapshot
used by the gate (`Some(names)` paired with the ToolCalls batch). Do not
re-resolve the registry inside the helper.

### 4.3 Prefix matching edge cases

| Requested | Visible examples | Suggestions | `did_you_mean` |
| --- | --- | --- | --- |
| `native` | `native.fs.list`, `native.echo` | both (order preserved) | absent |
| `native` | only `native.fs.list` | `[native.fs.list]` | `native.fs.list` |
| `native.fs` | `native.fs.list`, `native.fs.read` | both | absent |
| `foo` | no `foo.*` / `foo_*` | `[]` | absent |
| `native.echo` | includes `native.echo` | exclude exact self-match; may still suggest longer children if any | — |

Empty `requested` never reaches this helper (empty name stays fail-closed).

### 4.4 Budget and fail-closed

Unchanged from parent:

- `UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET = 2`
- Count via `is_unknown_or_invisible_reject`
- Same-batch third reject fail-closed
- No budget charge on reject

### 4.5 Constants

Add in domain (next to existing caps):

```rust
pub const SUGGESTED_EXACT_NAME_LIST_CAP: usize = 16;
```

Keep `VISIBLE_TOOL_NAME_LIST_CAP = 64`.

## 5. Testing

Extend `crates/zen-agent-app/tests/visible_tool_contract_smoke.rs`:

1. **Prevention**: first `complete` request message contains strengthened note
   tokens (`exact`, forbid prefix / `native` as standalone guidance as asserted
   by stable substrings from the constant).
2. **Suggestions**: model calls `native` while visible includes
   `native.fs.list` and `native.echo` → tool_result JSON has
   `suggested_exact_names` containing both (or at least those present), no
   `did_you_mean` when len > 1.
3. **did_you_mean**: visible set engineered / stubbed so only one
   `native.*` exists → `did_you_mean` equals that name; assert execution path
   still did **not** run a tool under the suggested name on the reject turn.
4. **Budget unchanged**: three sequential bad names still fail-closed after
   third (existing budget tests remain green).
5. **Regression**: correct `native.echo` success; operator `tool:unknown.tool`
   policy path; empty name fail-closed.

Domain smoke: assert `SUGGESTED_EXACT_NAME_LIST_CAP == 16`.

## 6. Rollout / Rollback

- Ship as focused app/domain patch after v0.15.4 commits.
- Rollback: revert note string + JSON fields; gate/budget behavior identical to
  v0.15.4 baseline.
- No SQLite migration.

## 7. Open decisions (locked in this draft)

| Topic | Decision |
| --- | --- |
| Approach | Text prevention + suggestion feedback (Approach A) |
| Budget | Keep **2** |
| Auto-rename | Never |
| Flat naming | Out of scope |
| Same-batch soft-skip of valid siblings (Hermes) | Out of scope |

## 8. Approval checklist

- [x] Behavior section (prevention + suggestions + no rename) approved
- [x] Budget remains 2 approved
- [x] Spec file reviewed by user
- [x] Ready for `writing-plans`
