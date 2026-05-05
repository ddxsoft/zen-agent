# Zen Agent Local Self-Host Quickstart

This quickstart is the supported install/start path for `zen-agent v0.2-M2`.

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

这些命令都假定你在 workspace 根目录下执行，并共用同一份 workspace-local `.zen-agent/` profile。

当前 quickstart 的“真实模型”验证口径仍然是：先启动 service，再通过现有 CLI/TUI 状态视图或 gRPC/harness 验证 service 正常工作。CLI/TUI 的 direct chat workflow 仍后置到 `V0.2-M4`。
