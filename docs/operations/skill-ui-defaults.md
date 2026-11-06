# Skills UI defaults

The stable skills UI is enabled by default in the service configuration loader and service library entry points. `ZEN_AGENT_SKILL_DAILY_USE_UI_ENABLED=false` remains available as an explicit override.

In the current UI, Enter prepares a review before attaching a skill. For a removable session attachment, Enter or `x` removes it. Opening a list or details does not attach a skill. Removal affects the session attachment, not the skill package or other activation sources.

When connected to an older service, or when the flag is explicitly disabled, the TUI presents a read-only compatibility catalog and a notice to update or enable the service skills UI. That page exposes no attachment, removal, proposal-resolution or feedback mutations. Its Enter key opens details only.

The flag does not delete existing attachment/proposal state or change the RPCs used by other clients. The local `scripts/start-local-zenkb.ps1` startup script explicitly enables the stable UI as well.
