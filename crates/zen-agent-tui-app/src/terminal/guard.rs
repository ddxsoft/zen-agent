use std::error::Error;
use std::fmt;
use std::io::{self, stdout};
use std::sync::atomic::{AtomicBool, Ordering};

use crossterm::cursor::{Hide, Show};
use crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
};
use crossterm::execute;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};

static TERMINAL_OWNED: AtomicBool = AtomicBool::new(false);

pub trait TerminalOps {
    fn enable_raw_mode(&mut self) -> io::Result<()>;
    fn disable_raw_mode(&mut self) -> io::Result<()>;
    fn enter_alternate_screen(&mut self) -> io::Result<()>;
    fn leave_alternate_screen(&mut self) -> io::Result<()>;
    fn hide_cursor(&mut self) -> io::Result<()>;
    fn show_cursor(&mut self) -> io::Result<()>;
    fn enable_mouse_capture(&mut self) -> io::Result<()>;
    fn disable_mouse_capture(&mut self) -> io::Result<()>;
    fn enable_bracketed_paste(&mut self) -> io::Result<()>;
    fn disable_bracketed_paste(&mut self) -> io::Result<()>;
}

#[derive(Debug, Default)]
pub struct CrosstermTerminalOps;

impl TerminalOps for CrosstermTerminalOps {
    fn enable_raw_mode(&mut self) -> io::Result<()> {
        enable_raw_mode()
    }

    fn disable_raw_mode(&mut self) -> io::Result<()> {
        disable_raw_mode()
    }

    fn enter_alternate_screen(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, EnterAlternateScreen)
    }

    fn leave_alternate_screen(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, LeaveAlternateScreen)
    }

    fn hide_cursor(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, Hide)
    }

    fn show_cursor(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, Show)
    }

    fn enable_mouse_capture(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, EnableMouseCapture)
    }

    fn disable_mouse_capture(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, DisableMouseCapture)
    }

    fn enable_bracketed_paste(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, EnableBracketedPaste)
    }

    fn disable_bracketed_paste(&mut self) -> io::Result<()> {
        let mut output = stdout();
        execute!(output, DisableBracketedPaste)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TerminalStep {
    EnableRawMode,
    EnterAlternateScreen,
    HideCursor,
    EnableMouseCapture,
    EnableBracketedPaste,
}

#[derive(Debug)]
pub enum TerminalEnterError {
    AlreadyActive,
    Step {
        step: TerminalStep,
        source: io::Error,
    },
}

impl fmt::Display for TerminalEnterError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AlreadyActive => formatter.write_str("tui.terminal.already_active"),
            Self::Step { step, .. } => write!(formatter, "tui.terminal.enter_failed:{step:?}"),
        }
    }
}

impl Error for TerminalEnterError {
    fn source(&self) -> Option<&(dyn Error + 'static)> {
        match self {
            Self::AlreadyActive => None,
            Self::Step { source, .. } => Some(source),
        }
    }
}

#[derive(Debug, Default)]
struct EnteredState {
    raw_mode: bool,
    alternate_screen: bool,
    cursor_hidden: bool,
    mouse_capture: bool,
    bracketed_paste: bool,
}

#[derive(Debug)]
pub struct TerminalGuard<O: TerminalOps = CrosstermTerminalOps> {
    ops: O,
    state: EnteredState,
    owns_terminal: bool,
}

impl TerminalGuard<CrosstermTerminalOps> {
    pub fn enter() -> Result<Self, TerminalEnterError> {
        Self::enter_with(CrosstermTerminalOps)
    }
}

impl<O: TerminalOps> TerminalGuard<O> {
    pub fn enter_with(ops: O) -> Result<Self, TerminalEnterError> {
        if TERMINAL_OWNED
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return Err(TerminalEnterError::AlreadyActive);
        }

        let mut guard = Self {
            ops,
            state: EnteredState::default(),
            owns_terminal: true,
        };

        guard.enter_step(TerminalStep::EnableRawMode, |ops| ops.enable_raw_mode())?;
        guard.state.raw_mode = true;
        guard.enter_step(TerminalStep::EnterAlternateScreen, |ops| {
            ops.enter_alternate_screen()
        })?;
        guard.state.alternate_screen = true;
        guard.enter_step(TerminalStep::HideCursor, |ops| ops.hide_cursor())?;
        guard.state.cursor_hidden = true;
        guard.enter_step(TerminalStep::EnableMouseCapture, |ops| {
            ops.enable_mouse_capture()
        })?;
        guard.state.mouse_capture = true;
        guard.enter_step(TerminalStep::EnableBracketedPaste, |ops| {
            ops.enable_bracketed_paste()
        })?;
        guard.state.bracketed_paste = true;
        Ok(guard)
    }

    pub fn restore(mut self) -> io::Result<()> {
        self.restore_inner()
    }

    fn enter_step(
        &mut self,
        step: TerminalStep,
        operation: impl FnOnce(&mut O) -> io::Result<()>,
    ) -> Result<(), TerminalEnterError> {
        operation(&mut self.ops).map_err(|source| TerminalEnterError::Step { step, source })
    }

    fn restore_inner(&mut self) -> io::Result<()> {
        let mut first_error = None;

        if self.state.bracketed_paste {
            capture_first(&mut first_error, self.ops.disable_bracketed_paste());
            self.state.bracketed_paste = false;
        }
        if self.state.mouse_capture {
            capture_first(&mut first_error, self.ops.disable_mouse_capture());
            self.state.mouse_capture = false;
        }
        if self.state.cursor_hidden {
            capture_first(&mut first_error, self.ops.show_cursor());
            self.state.cursor_hidden = false;
        }
        if self.state.alternate_screen {
            capture_first(&mut first_error, self.ops.leave_alternate_screen());
            self.state.alternate_screen = false;
        }
        if self.state.raw_mode {
            capture_first(&mut first_error, self.ops.disable_raw_mode());
            self.state.raw_mode = false;
        }

        if self.owns_terminal {
            self.owns_terminal = false;
            TERMINAL_OWNED.store(false, Ordering::Release);
        }

        match first_error {
            Some(error) => Err(error),
            None => Ok(()),
        }
    }
}

impl<O: TerminalOps> Drop for TerminalGuard<O> {
    fn drop(&mut self) {
        let _ = self.restore_inner();
    }
}

fn capture_first(first_error: &mut Option<io::Error>, result: io::Result<()>) {
    if first_error.is_none() {
        *first_error = result.err();
    }
}
