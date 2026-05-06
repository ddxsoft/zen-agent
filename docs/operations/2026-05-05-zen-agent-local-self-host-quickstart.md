# Zen Agent Local Self-Host Quickstart

This quickstart is the supported install/start path for `zen-agent v0.3`.

See also:

- [2026-05-07-zen-agent-v0.3-operator-guide.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-07-zen-agent-v0.3-operator-guide.md)
- [2026-05-07-zen-agent-v0.3-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-07-zen-agent-v0.3-known-limitations.md)
- [2026-05-05-zen-agent-install-configuration-and-usage-guide.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-install-configuration-and-usage-guide.md)

## 1. Build binaries

```bash
cargo build --release
```

## 2. Initialize local profile

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe init-profile
```

POSIX shell:

```bash
./target/release/zen-agent-service init-profile
```

Expected files:

- `.zen-agent/service.json`
- `.zen-agent/client.json`
- `.zen-agent/state.sqlite3`
- `.zen-agent/skills/`

## 3. Start service

Windows PowerShell:

```powershell
.\target\release\zen-agent-service.exe serve
```

POSIX shell:

```bash
./target/release/zen-agent-service serve
```

Optional real model path:

1. Edit `.zen-agent/service.json` and set `chat_model.provider` to `openai-compatible`.
2. Fill `chat_model.base_url`, `chat_model.model`, `chat_model.api_key_env`, and optional model metadata.
3. Export the referenced API key environment variable before starting the service.

Example:

```json
{
  "bind_address": "127.0.0.1:50051",
  "database_url": null,
  "chat_model": {
    "provider": "openai-compatible",
    "base_url": "http://127.0.0.1:11434/v1",
    "model": "gpt-4.1-mini",
    "api_key_env": "OPENAI_API_KEY",
    "timeout_secs": 30,
    "capabilities": {
      "streaming": true,
      "tool_calls": true,
      "max_context_units": 8000,
      "unsupported_feature_reason": null
    },
    "models": [
      {
        "model": "gpt-4.1-mini",
        "display_name": "GPT 4.1 Mini",
        "max_context_units": 8000,
        "supports_tools": true,
        "supports_streaming": true
      }
    ]
  }
}
```

```powershell
$env:OPENAI_API_KEY = "your-api-key"
.\target\release\zen-agent-service.exe serve
```

## 4. Verify status and TUI

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent status
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view status
```

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent status
./target/release/zen-agent-tui --profile-dir .zen-agent --view status
```

## 5. Run the v0.3 streaming workflow

Windows PowerShell:

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent start-session
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent prompt <session-id> "hello streaming" --stream
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent watch-events <session-id>
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent transcript <session-id>
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view chat --session-id <session-id>
```

POSIX shell:

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent start-session
./target/release/zen-agent-cli --profile-dir .zen-agent prompt <session-id> "hello streaming" --stream
./target/release/zen-agent-cli --profile-dir .zen-agent watch-events <session-id>
./target/release/zen-agent-cli --profile-dir .zen-agent transcript <session-id>
./target/release/zen-agent-tui --profile-dir .zen-agent --view chat --session-id <session-id>
```

## 6. Check provider and model switching

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent provider-status
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent models
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent switch-model <model>
```

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent provider-status
./target/release/zen-agent-cli --profile-dir .zen-agent models
./target/release/zen-agent-cli --profile-dir .zen-agent switch-model <model>
```

## 7. Inspect context and recovery diagnostics

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent inspect-session <session-id>
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view session --session-id <session-id>
```

Look for `context:`, `memory recall:`, `memory write:`, `compression:`, `recovery:`, `active_provider:`, and `active_model:`.

## 8. Approval safety and remembered approvals

Windows PowerShell:

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent prompt <session-id> 'tool:native.shell.run {"command":"echo hello"}'
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent inspect-session <session-id>
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent approve <approval-request-id> --note "local shell approved" --remember
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent remembered-approvals
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent revoke-remembered-approval <remembered-approval-id>
```

POSIX shell:

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent prompt <session-id> 'tool:native.shell.run {"command":"echo hello"}'
./target/release/zen-agent-cli --profile-dir .zen-agent inspect-session <session-id>
./target/release/zen-agent-cli --profile-dir .zen-agent approve <approval-request-id> --note "local shell approved" --remember
./target/release/zen-agent-cli --profile-dir .zen-agent remembered-approvals
./target/release/zen-agent-cli --profile-dir .zen-agent revoke-remembered-approval <remembered-approval-id>
```

`inspect-session` should expose approval safety fields including command/path, workspace root, sandbox, budget, risk reason, and pattern key.

这些命令都假定你在 workspace 根目录下执行，并共用同一份 workspace-local `.zen-agent/` profile。CLI/TUI 只通过 control-plane gRPC 访问 service，不直接读取 SQLite。
