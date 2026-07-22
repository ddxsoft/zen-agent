# Provider-Configurable Tool Wire-Name Projection

> Date: 2026-07-22
> Status: Implemented
> Version: **v0.15.5**
> Scope: Root fix for provider-incompatible dotted tool names
> Parent incident: Kimi-K2.5 repeatedly returned `native` for visible dotted tools such as `native.fs.list`
> Implementation plan target: `docs/superpowers/plans/2026-07-22-v0.15.5-provider-tool-wire-name-projection.md`
> Mirror target: `docs/plans/v0.15.5/2026-07-22-v0.15.5-provider-tool-wire-name-projection.md`

## 1. Goal

Eliminate structural incompatibility between Zen Agent's canonical dotted tool names and provider function-name constraints without renaming internal tools or weakening the visible-tool security contract.

The runtime will retain canonical names such as `native.fs.list` in the registry, policy, grants, execution, journals, and operator surfaces. At the LLM provider boundary it will project those names into provider-safe wire aliases and reverse the projection before normal tool authorization and execution.

Success means:

1. OpenAI-compatible and Anthropic-compatible providers receive only tool names that match their shared character and length constraints.
2. Known aliases are restored to canonical names before the visible-tool gate, policy, sandbox, budget, or executor sees them.
3. The projection used to decode a response is the immutable projection paired with the request that produced that response.
4. Unknown, truncated, stale, or malformed names remain non-executable and recover through the existing bounded invalid-tool path.
5. Provider behavior is configurable, with safe defaults and a fast rollback switch.

## 2. Evidence And Root Cause

Two live `zen chat` sessions using `openai-compatible / Pro/moonshotai/Kimi-K2.5` advertised 15 visible tools, including `native.fs.list`, `native.fs.read`, and `native.git.status`. In both sessions the model returned `tool_name = "native"` three times. The first two rejects returned exact visible names and prefix suggestions; the third exceeded `UNKNOWN_OR_INVISIBLE_TOOL_RETRY_BUDGET = 2` and failed the turn.

The local OpenAI-compatible adapter sends `ToolSpec.name` unchanged and reads `tool_call.function.name` unchanged. It performs no dot splitting or normalization. The invalid `native` name therefore arrived from the provider boundary rather than from local response parsing.

OpenAI-compatible function names and Anthropic-compatible tool names both require `^[A-Za-z0-9_-]{1,64}$` ([OpenAI API reference](https://platform.openai.com/docs/api-reference), [Anthropic tool definition reference](https://platform.claude.com/docs/en/agents-and-tools/tool-use/define-tools)). Canonical Zen Agent names use dots, so neither real provider format can safely receive those canonical names unchanged. Prompt hardening and retries cannot reliably repair a structural wire-contract mismatch.

## 3. Non-Goals

- No global rename of canonical tool names.
- No migration of registry records, policy rules, MCP grants, journal events, or historical sessions.
- No fuzzy matching, prefix execution, case folding, or silent correction of unknown model output.
- No retry-budget increase.
- No provider-specific tool catalog duplication.
- No SQLite schema migration.
- No changes to tool arguments, approval semantics, sandboxing, or budget charging.
- No reopening of v0.15.4 behavior beyond the provider wire-name root fix; v0.15.5 builds on the shipped v0.15.4 recovery contract.

## 4. Considered Approaches

### 4.1 Provider-boundary bidirectional projection — selected

Keep canonical names internally and translate only at the provider boundary. This confines compatibility behavior to the correct architectural seam and preserves all existing authorization identities.

### 4.2 Global underscore rename — rejected

Renaming `native.fs.list` to an underscore form everywhere would affect registry lookup, policies, MCP grants, persisted events, documentation, and integrations. The migration risk is disproportionate and would make provider constraints leak into the domain model.

### 4.3 Prompt and retry hardening only — rejected

The current implementation already gives the model exact-name instructions and bounded suggestions. The model still repeatedly emits `native`. More prompting or retries delays failure without fixing the incompatible wire representation.

## 5. Architecture

### 5.1 Ownership boundary

Introduce a provider-boundary name projection with two concepts:

```text
ToolNamePolicy
|- Auto
|- ProviderSafeV1
`- Passthrough

ToolNameProjectionSnapshot
|- policy
|- algorithm_version
|- canonical_to_wire
|- wire_to_canonical
|- visible_canonical_names
`- projection_digest
```

The projection belongs at the LLM request/response boundary. It must not live in the registry, policy service, or executor.

### 5.2 Data flow

```text
visible canonical tools
  -> build immutable projection snapshot
  -> project request tools and exact-name descriptions to wire aliases
  -> call provider
  -> decode known response aliases with the same snapshot
  -> preserve unknown response names as invalid raw names
  -> existing visible-tool gate
  -> policy -> approval -> sandbox -> executor
```

For a known call:

```text
native.fs.list
  -> native_fs_list__<digest>
  -> provider tool call
  -> native.fs.list
  -> existing runtime flow
```

The application-visible `ModelToolCall.tool_name` is canonical after successful decoding. No downstream policy or executor accepts wire aliases as identities.

### 5.3 Request pairing

Each completion request builds one immutable `ToolNameProjectionSnapshot` from the exact tools supplied to that request. The snapshot travels with the completion result through completion retry and the turn loop. Response decoding must not re-query the registry or rebuild visibility from current mutable state.

Deterministic encoding permits historical assistant tool calls to be replayed in provider-safe form, but response authorization is still limited to the current request snapshot.

## 6. Provider Policy

Add the optional chat-model configuration field:

```json
{
  "chat_model": {
    "tool_name_policy": "auto"
  }
}
```

Semantics:

| Value | Behavior |
| --- | --- |
| `auto` | OpenAI-compatible and Anthropic-compatible use `provider_safe_v1`; Stub uses `passthrough` |
| `provider_safe_v1` | Force portable safe alias projection |
| `passthrough` | Send canonical names unchanged |

Missing configuration is equivalent to `auto`. This makes the root fix active for existing OpenAI-compatible and Anthropic-compatible profiles without requiring configuration migration. `passthrough` is the explicit rollback mechanism for a provider verified to support canonical dotted names; using it with dotted names on either real provider format is outside the supported automatic compatibility contract and must produce an operator warning in status/doctor output.

Provider format, not model-name string matching, selects the `auto` behavior. The mapping is exhaustive: `OpenAiCompatible -> ProviderSafeV1`, `AnthropicCompatible -> ProviderSafeV1`, and `Stub -> Passthrough`. Any future real provider format must make an explicit capability decision rather than inheriting passthrough. This avoids a growing model allowlist and keeps the policy stable when model catalogs change.

## 7. `provider_safe_v1` Encoding

### 7.1 Algorithm

For each canonical name:

1. Replace each maximal sequence outside `[A-Za-z0-9_-]` with `_`.
2. Trim leading and trailing `_`; use `tool` if the readable portion becomes empty.
3. Compute SHA-256 over the exact UTF-8 bytes of the complete canonical name.
4. Take the first 12 lowercase hexadecimal characters of the digest.
5. Truncate the readable portion so `readable + "__" + digest` is at most 64 ASCII characters.
6. Produce `<readable>__<digest>`.

Example shape:

```text
native.fs.list -> native_fs_list__4e91ac772b10
```

The example digest is illustrative; tests must assert values produced by the implemented algorithm.

### 7.2 Invariants

- Output matches `^[A-Za-z0-9_-]{1,64}$`.
- The digest is calculated before readable-prefix truncation.
- Encoding is deterministic across processes and requests.
- Every request validates that all generated aliases are unique.
- Any collision or invariant failure rejects the request before network I/O.
- The version name `provider_safe_v1` is persisted in diagnostics so future algorithms can coexist explicitly.

The hash suffix is always present. A conditional suffix would create ambiguous compatibility behavior and make collision handling depend on the current tool set.

## 8. Request And Replay Projection

Projection must cover all provider-visible occurrences of tool names before or after adapter-specific serialization:

1. Request tool definitions: canonical `ToolSpec.name` becomes the wire alias; adapters serialize it as OpenAI `tools[].function.name` or Anthropic `tools[].name`.
2. Tool description exact-name suffix: reference the wire alias.
3. Assistant replay calls: canonical names become the same deterministic wire alias; adapters serialize them as OpenAI assistant `tool_calls[].function.name` or Anthropic assistant `tool_use.name`.
4. Model response calls: adapters parse OpenAI `tool_calls[].function.name` or Anthropic `tool_use.name`, then the current alias resolves to canonical.

Tool-result messages continue to correlate through `tool_call_id` and do not invent a function name.

If a historical assistant tool call contains an unknown raw name from a prior rejected attempt, replay that raw name unchanged to preserve the provider's assistant/tool-message correlation. Replaying it grants no execution permission.

## 9. Response Resolution Rules

Resolve a provider-returned name in this order:

1. Exact match in the current snapshot's `wire_to_canonical` map: return its canonical name.
2. Exact match in the current snapshot's visible canonical-name set: accept it as a compatibility path.
3. Otherwise preserve the raw returned name and mark it unresolved for the existing unknown/invisible-tool flow.

Do not accept:

- Prefixes such as `native`.
- An alias from an earlier request that is absent from the current snapshot.
- Case variants.
- Names obtained by stripping a hash.
- Fuzzy, edit-distance, or single-candidate guesses.

An unresolved name must never reach policy evaluation or an executor as an allowed tool.

## 10. Error Contracts

### 10.1 Projection construction failure

Use a distinct stable error contract:

```text
provider_tool_name_projection_failed
```

It covers alias collision, invalid encoded output, length invariant failure, and inability to build a bijection. The provider call is not made. Operator classification is provider/configuration, not policy or executor failure.

Diagnostics include the policy, algorithm version, bounded canonical-name identifiers, and a projection digest. They exclude tool arguments, credentials, and unbounded provider payloads.

### 10.2 Unknown provider-returned name

Keep the existing recoverable contract:

```text
unknown_or_invisible_tool
```

The first two occurrences in a turn return a tool result and continue. The third fails closed under the existing budget of two.

The model-facing rejection payload must advertise callable wire names, not only canonical dotted names:

```json
{
  "error": "unknown_or_invisible_tool",
  "requested_tool_name": "native",
  "callable_tool_names": [
    "native_fs_list__<digest>",
    "native_fs_read__<digest>"
  ],
  "callable_tool_names_remainder": 0,
  "contract_kind": "unknown_or_invisible_tool"
}
```

Prefix-scoped suggestions operate on the current wire-name set. The payload may include bounded canonical-to-wire diagnostics only on operator surfaces; the model-facing payload should emphasize names it can legally emit.

### 10.3 Existing failures

True canonical policy denial, approval denial, sandbox rejection, backend failure, empty tool name, cancellation, and terminal-state conflicts retain their current meanings. Name projection must not reclassify them.

## 11. Canonical Identity And Observability

The following remain canonical-name surfaces:

- Tool registry lookup.
- Visible-tool authorization set.
- Policy evaluation and remembered approvals.
- MCP grants and normalized MCP executor lookup.
- Budget attribution.
- Tool-call records and runtime journal events.
- CLI/TUI operator-facing tool identity.

Provider-boundary diagnostics may additionally record:

- Effective tool-name policy.
- Algorithm version.
- Canonical name and bounded wire alias where already operator-authorized.
- Projection digest.
- Resolution disposition: `wire_exact`, `canonical_exact`, or `unresolved`.

Never record arguments, API keys, authorization headers, or raw unbounded responses in projection diagnostics.

`zen doctor` should report the configured and effective policy and provide a bounded, non-secret mapping sample for visible tools.

## 12. Migration And Rollback

- No database migration.
- No rewrite of historical events or tool records.
- No registry, grant, or policy migration.
- Existing configuration defaults to `auto`.
- OpenAI-compatible and Anthropic-compatible profiles begin using aliases after upgrade.
- Stub profiles retain passthrough behavior under `auto`.
- Operators can set `passthrough` and restart the service for immediate behavioral rollback.

The release notes must call out that provider-visible function names change while internal and operator-visible names remain stable.

## 13. Testing

### 13.1 Pure projection tests

- Dotted names encode to the allowed character set and maximum length.
- Mixed dots and underscores do not collapse into the same alias.
- Long canonical names remain distinct after readable-prefix truncation.
- Encoding is deterministic and locked with golden vectors.
- Empty or non-ASCII-readable prefixes still produce valid aliases.
- Collision detection fails before provider network I/O; use an injected or test-only deterministic digest seam to exercise the collision branch.
- Projection digest is stable for the same ordered mapping and changes when the mapping changes.

### 13.2 Configuration tests

- Missing policy resolves to `auto`.
- OpenAI-compatible plus `auto` resolves to `provider_safe_v1`.
- Anthropic-compatible plus `auto` resolves to `provider_safe_v1`.
- Stub plus `auto` resolves to `passthrough`.
- Explicit `provider_safe_v1` and `passthrough` override defaults.
- A new real provider format cannot compile into `auto` resolution without an explicit mapping.
- Unknown configuration values fail validation with a bounded message.

### 13.3 Adapter and bridge tests

- OpenAI-compatible and Anthropic-compatible requests contain only wire aliases under `auto`.
- Tool descriptions identify the exact wire alias.
- Known response aliases decode to canonical names.
- Exact visible canonical response names are accepted.
- Unknown response names remain unresolved without fuzzy repair.
- Assistant replay re-encodes canonical tool calls and preserves `tool_call_id`.
- Passthrough requests and responses retain current behavior.
- Complete and streaming paths have parity if both can emit tool calls.

### 13.4 Application integration tests

- A Kimi-like fake returns the advertised alias for a workspace-list request; `native.fs.list` executes and the journal records the canonical name.
- A fake returns `native`; no tool executes, and recovery feedback advertises current wire aliases.
- The next fake response uses one advertised alias and succeeds within the same turn.
- A stale alias from a previous projection is rejected.
- A visible canonical name still succeeds through the compatibility path.
- A true policy denial after successful alias decoding remains `policy_rejected`.
- Approval, sandbox, budget, and executor calls receive canonical names only.
- Three unresolved calls retain the existing third-reject fail-closed behavior.
- Projection construction failure makes zero provider calls.

### 13.5 Operational canary

Provide an opt-in SiliconFlow/Kimi-K2.5 canary outside the default offline suite:

1. Ask the model to inspect the workspace.
2. Assert the provider returns an advertised safe alias.
3. Assert the runtime executes the canonical `native.fs.list` tool.
4. Assert journal and operator output expose the canonical name.

The canary may incur network cost and requires explicit operator credentials; it must not run in the normal test gate.

## 14. Acceptance Checklist

- [ ] Provider policy supports `auto`, `provider_safe_v1`, and `passthrough`.
- [ ] Missing policy is backward-compatible and resolves to `auto`.
- [ ] OpenAI-compatible and Anthropic-compatible requests never advertise dotted names under `auto`.
- [ ] Stub requests retain canonical names under `auto`.
- [ ] Alias output satisfies the fixed `provider_safe_v1` algorithm and length constraint.
- [ ] Response decoding uses the immutable snapshot paired with the request.
- [ ] Known aliases become canonical names before authorization and execution.
- [ ] Exact current canonical names remain compatible.
- [ ] Unknown, stale, truncated, and case-varied names never execute.
- [ ] Recovery feedback gives the model callable wire aliases.
- [ ] Internal identity, policies, grants, budgets, journals, and operator surfaces stay canonical.
- [ ] Projection failures occur before provider network I/O.
- [ ] Retry budget remains two.
- [ ] Complete, streaming, and replay paths behave consistently.
- [ ] No SQLite migration or historical rewrite is required.
- [ ] `passthrough` provides a documented rollback.
- [ ] Status/doctor warns when explicit `passthrough` is selected for OpenAI-compatible or Anthropic-compatible profiles.

## 15. Implementation Boundaries

Likely touch points include:

- `crates/zen-agent-domain`: provider tool-name policy and projection value types or pure encoding primitives.
- `crates/zen-agent-llm-bridge`: provider-format policy resolution and request/response projection shared by configured models.
- `crates/zen-agent-adapters/src/llm/openai_compatible_chat_model.rs` and `anthropic_compatible_chat_model.rs`: legacy adapter parity until those adapters are removed.
- `crates/zen-agent-app/src/app/services/model_completion_retry.rs`: immutable projection pairing, request-scoped exact-name note, and replay plumbing.
- `crates/zen-agent-app/src/app/services/model_tool_call.rs` and `tool.rs`: unresolved-name recovery feedback using wire aliases while preserving canonical execution.
- `bins/zen-agent-service`: configuration parsing/default projection.
- `bins/zen-agent-cli`: doctor and bounded diagnostics formatting.

The implementation plan must begin with failing tests and keep legacy-adapter and `zen-agent-llm-bridge` behavior in parity. It must not bundle unrelated TUI, scheduler, memory, or MCP lifecycle work.
