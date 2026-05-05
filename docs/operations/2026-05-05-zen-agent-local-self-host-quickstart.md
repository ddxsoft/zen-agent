# Zen Agent Local Self-Host Quickstart

This quickstart is the supported install/start path for `zen-agent v0.2-M4`.

See also:

- [2026-05-05-zen-agent-v0.1-release-notes.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-release-notes.md)
- [2026-05-05-zen-agent-v0.1-known-limitations.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-known-limitations.md)
- [2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md](/e:/taiyi-soft/zen-agent/docs/operations/2026-05-05-zen-agent-v0.1-release-validation-and-rollback-runbook.md)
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
2. Fill `chat_model.base_url`, `chat_model.model`, and `chat_model.api_key_env`.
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
    "timeout_secs": 30
  }
}
```

```powershell
$env:OPENAI_API_KEY = "your-api-key"
.\target\release\zen-agent-service.exe serve
```

## 4. Verify from CLI

Windows PowerShell:

```powershell
.\target\release\zen-agent-cli.exe status
```

POSIX shell:

```bash
./target/release/zen-agent-cli status
```

## 5. Verify from TUI

Windows PowerShell:

```powershell
.\target\release\zen-agent-tui.exe --view status
```

POSIX shell:

```bash
./target/release/zen-agent-tui --view status
```

## 6. Run the direct local chat workflow

The primary M4 path uses CLI/TUI directly against the local control-plane. Gateway loopback commands are no longer required for the main local workflow.

Windows PowerShell:

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent start-session
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent prompt <session-id> "hello from cli"
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent transcript <session-id>
.\target\release\zen-agent-tui.exe --profile-dir .zen-agent --view chat --session-id <session-id>
```

POSIX shell:

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent start-session
./target/release/zen-agent-cli --profile-dir .zen-agent prompt <session-id> "hello from cli"
./target/release/zen-agent-cli --profile-dir .zen-agent transcript <session-id>
./target/release/zen-agent-tui --profile-dir .zen-agent --view chat --session-id <session-id>
```

Approval example:

```powershell
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"hello"}'
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent inspect-session <session-id>
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent approve <approval-request-id> --note "local write approved"
.\target\release\zen-agent-cli.exe --profile-dir .zen-agent transcript <session-id>
```

```bash
./target/release/zen-agent-cli --profile-dir .zen-agent prompt <session-id> 'tool:native.fs.write {"path":"note.txt","content":"hello"}'
./target/release/zen-agent-cli --profile-dir .zen-agent inspect-session <session-id>
./target/release/zen-agent-cli --profile-dir .zen-agent approve <approval-request-id> --note "local write approved"
./target/release/zen-agent-cli --profile-dir .zen-agent transcript <session-id>
```

这些命令都假定你在 workspace 根目录下执行，并共用同一份 workspace-local `.zen-agent/` profile。

当前 quickstart 的“真实模型”验证口径是：先启动 service，再通过 CLI `start-session` / `prompt` / `transcript` 或 TUI `--view chat` 验证 service-owned runtime 正常工作。CLI/TUI 只通过 control-plane gRPC 访问 service，不直接读取 SQLite。
