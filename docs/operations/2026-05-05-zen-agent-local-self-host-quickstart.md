# Zen Agent Local Self-Host Quickstart

This quickstart is the supported install/start path for `zen-agent v0.1`.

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
