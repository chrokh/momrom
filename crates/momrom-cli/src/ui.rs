//! Terminal styling. Colors are dropped automatically when output is not a
//! terminal, or when `NO_COLOR` is set.

use std::io::{self, IsTerminal, Write};
use std::time::{Duration, Instant};

use anstyle::{AnsiColor, Style};

pub const BOLD: Style = Style::new().bold();
pub const DIM: Style = Style::new().dimmed();
pub const OK: Style = AnsiColor::Green.on_default().bold();
pub const WARN: Style = AnsiColor::Yellow.on_default().bold();
pub const ERROR: Style = AnsiColor::Red.on_default().bold();
pub const INFO: Style = AnsiColor::Cyan.on_default().bold();

/// Wrap `text` in `style`, e.g. `paint(OK, "✓")`.
pub fn paint(style: Style, text: impl std::fmt::Display) -> String {
    format!("{style}{text}{style:#}")
}

/// `1234567` -> `1,234,567`.
pub fn count(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1 game`, `2 games`.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

/// `1234567` -> `1.2 MB`, in powers of 1000 like most file managers.
pub fn bytes(n: u64) -> String {
    const UNITS: [&str; 4] = ["KB", "MB", "GB", "TB"];
    if n < 1000 {
        return format!("{n} B");
    }
    let mut value = n as f64 / 1000.0;
    let mut unit = 0;
    while value >= 999.95 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// A status line that is redrawn in place. Only drawn when standard output
/// is a terminal, and at most ten times a second.
pub struct ProgressLine {
    enabled: bool,
    shown: bool,
    last: Option<Instant>,
}

impl ProgressLine {
    pub fn new() -> Self {
        ProgressLine {
            enabled: io::stdout().is_terminal(),
            shown: false,
            last: None,
        }
    }

    /// Replace the line with `text`, cut to fit a normal terminal.
    pub fn show(&mut self, text: &str) {
        if !self.enabled
            || self
                .last
                .is_some_and(|t| t.elapsed() < Duration::from_millis(100))
        {
            return;
        }
        self.last = Some(Instant::now());
        let text = truncate(text, 79);
        let mut out = io::stdout().lock();
        let _ = write!(out, "\r\x1b[2K{text}");
        let _ = out.flush();
        self.shown = true;
    }

    /// Remove the line, e.g. before printing something else.
    pub fn clear(&mut self) {
        if self.shown {
            let mut out = io::stdout().lock();
            let _ = write!(out, "\r\x1b[2K");
            let _ = out.flush();
            self.shown = false;
            // Redraw right away next time.
            self.last = None;
        }
    }
}

/// Text from outside momrom (file and entry names, game names from the
/// DATs, error messages), made safe to print: control characters, which
/// could move the cursor, change colors or rewrite the terminal's title,
/// and the characters that reverse the direction of text are shown escaped
/// (`\u{1b}`, `\n`) instead.
pub fn safe(text: impl std::fmt::Display) -> String {
    let text = text.to_string();
    if !text.chars().any(is_unsafe) {
        return text;
    }
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if is_unsafe(c) {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

fn is_unsafe(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'
        )
}

/// Cut `text` to at most `max` characters, ending with `…` if cut.
pub fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_get_thousands_separators() {
        assert_eq!(count(0), "0");
        assert_eq!(count(999), "999");
        assert_eq!(count(1000), "1,000");
        assert_eq!(count(1234567), "1,234,567");
    }

    #[test]
    fn plural_picks_the_right_word() {
        assert_eq!(plural(1, "game", "games"), "1 game");
        assert_eq!(plural(2, "game", "games"), "2 games");
    }

    #[test]
    fn bytes_are_shown_in_readable_units() {
        assert_eq!(bytes(0), "0 B");
        assert_eq!(bytes(999), "999 B");
        assert_eq!(bytes(1000), "1.0 KB");
        assert_eq!(bytes(1_234_567), "1.2 MB");
        assert_eq!(bytes(999_999), "1.0 MB");
        assert_eq!(bytes(4_700_000_000), "4.7 GB");
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(safe("Game (USA).sfc"), "Game (USA).sfc");
        assert_eq!(safe("Spiel (Europa) – Ü.sfc"), "Spiel (Europa) – Ü.sfc");
        assert_eq!(safe("a\x1b[31mb"), "a\\u{1b}[31mb");
        assert_eq!(safe("a\nb\rc\td"), "a\\nb\\rc\\td");
        assert_eq!(safe("a\u{9b}b"), "a\\u{9b}b");
        assert_eq!(safe("a\u{202e}b"), "a\\u{202e}b");
    }

    #[test]
    fn truncate_cuts_long_text() {
        assert_eq!(truncate("abc", 3), "abc");
        assert_eq!(truncate("abcdef", 4), "abc…");
    }
}
