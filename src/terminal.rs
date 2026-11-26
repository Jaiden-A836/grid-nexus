//! Terminal setup and guaranteed restoration.

use std::io::{IsTerminal, stdout};

use anyhow::{Result, bail};
use ratatui::DefaultTerminal;
use ratatui::crossterm::cursor::Show;
use ratatui::crossterm::event::{
    DisableBracketedPaste, DisableMouseCapture, EnableBracketedPaste, EnableMouseCapture,
    KeyboardEnhancementFlags, PopKeyboardEnhancementFlags, PushKeyboardEnhancementFlags,
};
use ratatui::crossterm::execute;
use ratatui::crossterm::terminal::supports_keyboard_enhancement;

/// Restores the terminal when dropped, including during unwinding.
pub struct TerminalGuard {
    keyboard_enhanced: bool,
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore(self.keyboard_enhanced);
    }
}

fn restore(keyboard_enhanced: bool) {
    let mut out = stdout();
    if keyboard_enhanced {
        let _ = execute!(out, PopKeyboardEnhancementFlags);
    }
    let _ = execute!(out, DisableMouseCapture, DisableBracketedPaste, Show);
    ratatui::restore();
}

pub fn start() -> Result<(DefaultTerminal, TerminalGuard)> {
    if !std::io::stdin().is_terminal() || !stdout().is_terminal() {
        bail!("grid-nexus needs an interactive terminal");
    }
    let terminal = ratatui::try_init()?;
    let mut out = stdout();
    let _ = execute!(out, EnableBracketedPaste, EnableMouseCapture);
    // Lets terminals that speak the kitty protocol report Ctrl+Shift combinations.
    let keyboard_enhanced = supports_keyboard_enhancement().unwrap_or(false)
        && execute!(
            out,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )
        .is_ok();
    // ratatui's panic hook leaves raw mode and the alternate screen; extend it to the rest.
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        restore(keyboard_enhanced);
        previous(info);
    }));
    Ok((terminal, TerminalGuard { keyboard_enhanced }))
}
