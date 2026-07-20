# Zen Agent ACP local editor integration

This directory contains a copyable local Zed custom-agent example. It is not
auto-discovered from this repository and is not a public ACP Registry manifest.
It starts the existing zen-agent-acp bridge; it does not install software or
start a service.

## Prerequisites

Start zen-agent-service first and verify that its endpoint is reachable. The
bridge does not start or supervise zen-agent-service.

Build or install zen-agent-acp, then ensure the binary is on the PATH inherited
by Zed. A terminal PATH can differ from the GUI application's PATH. An absolute
command path is useful only as a local diagnostic; do not replace the checked-in
example with a machine-specific path.

## Configure Zed

The example in zed.external-agent.example.json uses:

~~~text
zen-agent-acp --endpoint http://127.0.0.1:50051
~~~

Change the fixed endpoint only when the local zen-agent-service uses another
endpoint. The bridge configuration does not consume ZEN_AGENT_ENDPOINT, so the
example keeps env empty.

In Zed, open Agent Settings, choose Add Agent, then Add Custom Agent. Paste the
agent_servers.zen-agent entry from the example into the settings file managed by
Zed. The repository example is not automatically discovered.

See the current Zed External Agents documentation:
https://zed.dev/docs/ai/external-agents

Zed can forward configured MCP servers to an external agent. Zen rejects a
non-empty mcpServers request, so configure and use this agent with MCP
forwarding disabled. The working directory is supplied through standard
session/new.cwd; do not use environment configuration to override it.

## Verify a new thread

Open an external-agent new thread for Zen in an authorized workspace, submit a
text prompt, and observe streamed text. If the prompt invokes a tool, the
existing one-shot permission interaction may appear. After a supported
same-process cancellation, a following prompt in the same thread is also
existing behavior, not additional configuration capability.

Thread import, history restoration, and cross-process recovery are outside this
flow. session/list and session/load remain unsupported.

## Diagnostics

If Zed cannot start the agent, verify the PATH visible to Zed and inspect bridge
stderr. If initialize or prompting fails, verify zen-agent-service state and
the explicit endpoint. In Zed's Command Palette, run dev: open acp logs to
inspect ACP traffic.

Do not add secrets, shell wrappers, automatic approval, authorization bypasses,
or service auto-start settings to this configuration.

## Rollback

Remove the zen-agent entry from Zed agent_servers and stop or uninstall
zen-agent-acp. This leaves zen-agent-service data, the CLI, and the TUI
unchanged.

## Full operational documentation

For the complete service-first workflow, diagnostics, support levels, and
rollback boundary, read
[the v0.15 ACP operator guide](../../docs/operations/2026-07-20-zen-agent-v0.15-acp-operator-guide.md).
Registry publication is not part of this local example; see
[Registry readiness](../../docs/operations/2026-07-20-zen-agent-v0.15-acp-registry-readiness.md).
