# zen-agent Taiyi LLM Bridge M4 Completion Notes

Date: 2026-05-31

## Summary

M4 implemented the host-owned `zen-agent-llm-bridge` crate and wired zen-agent non-streaming chat model construction through Taiyi by default.

The ordinary chat main path now uses `TaiyiChatModel`, which projects `ChatCompletionRequest` into `taiyi_llm_core::LlmRequest` and calls a Taiyi `LlmDriver::complete()` through the reliable runtime.

The tool-call main path uses the same `TaiyiChatModel` path. Assistant tool-call replay, tool result messages, provider tool-call responses, and tool-call argument JSON are covered by bridge projection and parity tests.

## Runtime Ownership

The bridge stays host-owned in `crates/zen-agent-llm-bridge`.

Still owned by zen-agent:

- `ChatModelPort`
- `ProviderProfile`
- active profile/model switching
- trust/readiness and credential readiness
- runtime event persistence and TUI semantics
- rollback flag handling in service construction

Still owned by taiyi-llm:

- provider-neutral request/response/error contracts
- OpenAI-compatible, Anthropic, and Static drivers
- reliable route/fallback runtime
- provider-neutral config contracts

## Rollback

Default provider implementation: `taiyi`.

Rollback flag:

```powershell
$env:ZEN_AGENT_LLM_PROVIDER_IMPL = "legacy"
```

Explicit Taiyi flag:

```powershell
$env:ZEN_AGENT_LLM_PROVIDER_IMPL = "taiyi"
```

`stub` remains stable and does not route through Taiyi.

## Validation

zen-agent:

```powershell
cargo test -p zen-agent-llm-bridge -q
cargo test -p zen-agent-service -q
cargo test -p zen-agent-adapters --test openai_compatible_chat_model_smoke -q
cargo test -p zen-agent-adapters --test anthropic_compatible_chat_model_smoke -q
cargo test -p zen-agent-app --test mcp_operator_workflow_smoke -q
```

Result: PASS.

taiyi-llm:

```powershell
cargo test --workspace -q
rg -n "agentos|zen-agent|tyagent|ChatModelPort|ModelRunner" crates
```

Result: workspace tests PASS; boundary audit produced no matches in `crates/`.

## Known Limitations

- Streaming bridge validation is not included in M4.
- TUI streaming validation is not included in M4.
- Production dependency strategy still needs release-closure replacement of local `taiyi-llm` path dependencies with the agreed git tag.
- Provider catalog, marketplace, and remote vault migration remain out of scope.
