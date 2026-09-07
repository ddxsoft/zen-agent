# Context budget and tool-schema admission

> Date: 2026-09-07
> Status: **Approved** (A + B + C)
> Symptom: `zen chat --plain` first-turn search fails with `critical_input_exceeds_budget`

## 1. Goal

First-turn prompts with visible native + MCP tools must reach the provider when the operator window is large enough, and must drop unused tool schemas instead of fail-closing when the window is tight.

Success criteria:

1. This workspace's live `.zen-agent/service.json` uses `128000` for DeepSeek-V4-Flash.
2. `init-profile` writes `128000`, not `8000`.
3. Unused tool schemas are optional Critical candidates; in-flight tool-chain schemas stay required.
4. `critical_input_exceeds_budget` remains only when **required** units exceed candidate capacity, and the error string includes both unit counts.
5. `LEGACY_DEFAULT_MAX_CONTEXT_UNITS` (8000) stays the missing-provider conservative fallback.

## 2. Non-goals

- Do not raise the missing-provider envelope fallback to 128k.
- Do not send the full 1049K SiliconFlow window.
- Do not rank tools by prompt relevance.
- Do not change skill attachment or MCP enablement.

## 3. A — live profile

Edit `.zen-agent/service.json`:

- `chat_model.capabilities.max_context_units`: `128000`
- `chat_model.models[DeepSeek-V4-Flash].max_context_units`: `128000`

Operator must restart `zen-agent-service` after the edit. `init-profile` does not overwrite an existing file.

## 4. B — new-profile default

Add `DEFAULT_PROFILE_MAX_CONTEXT_UNITS = 128_000` in `zen-agent-core` and use it for:

- `initialize_workspace_local_profile` capabilities and stub model entry
- service config openai-compatible / stub fallbacks that currently `or(Some(8_000))` when the field is omitted

Leave test fixtures that **intentionally** pin 8000 or 2048 as small windows.

## 5. C — tool schema contract

Current: `candidates_from_tools` sets `required = !tools.is_empty()`, so every schema is protected. `DropUnusedToolsThenReject` never runs.

New:

| Tool schema | Required | Trim |
|---|---|---|
| Name appears on the active unresolved tool chain (assistant `tool_calls` or tool-result `tool_name` in that tail) | true | DropUnusedToolsThenReject (still indivisible; oversize → `CriticalInputExceedsBudget`) |
| All other visible tools | false, `min_units = 0`, Critical priority | Dropped with `budget_exhausted` when they do not fit |

Selection among optional tools is existing planner order: Critical first, then id. Renderer already emits only selected `tool-schema:` items.

Error display for `ProviderAttemptPreparationError::Planning(CriticalInputExceedsBudget { .. })`:

```text
critical_input_exceeds_budget:required_units={n}:candidate_capacity_units={m}
```

`kind()` stays `critical_input_exceeds_budget`.
