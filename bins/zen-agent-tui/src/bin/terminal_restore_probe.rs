use anyhow::{bail, Result};
use zen_agent_tui_app::terminal::TerminalGuard;

fn main() -> Result<()> {
    let mode = std::env::args().nth(1).unwrap_or_default();
    let guard = TerminalGuard::enter()?;
    match mode.as_str() {
        "normal" => guard.restore().map_err(Into::into),
        "error" => {
            drop(guard);
            bail!("terminal_restore_probe.error")
        }
        "panic" => panic!("terminal_restore_probe.panic"),
        _ => {
            drop(guard);
            bail!("terminal_restore_probe.usage")
        }
    }
}
