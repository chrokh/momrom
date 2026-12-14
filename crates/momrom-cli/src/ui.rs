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

/// Wrap `text` in `style`, e.g. `paint(OK, "✓ ")`.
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

/// A section heading: `📦 COPYING  out`, the title in capitals and bold,
/// the path (if any) dimmed.
pub fn heading(emoji: &str, title: &str, detail: Option<&str>) -> String {
    let title = paint(BOLD, format!("{emoji} {}", title.to_uppercase()));
    match detail {
        Some(detail) => format!("{title}  {}", paint(DIM, detail)),
        None => title,
    }
}

/// One cell of [`columns`]: an optional mark in front, a number and the
/// word after it (`🟢 12`, `4 games copied`).
pub struct Cell {
    pub mark: String,
    pub mark_style: Style,
    pub n: usize,
    pub label: String,
    pub style: Style,
}

impl Cell {
    /// `4 games`: the word follows the number.
    pub fn counted(n: usize, one: &str, many: &str) -> Cell {
        Cell {
            mark: String::new(),
            mark_style: Style::new(),
            n,
            label: if n == 1 { one } else { many }.to_string(),
            style: Style::new(),
        }
    }

    /// `✓ 8 files identified`: a mark in `mark_style`, then the number and
    /// its word.
    pub fn line(mark: &str, mark_style: Style, n: usize, one: &str, many: &str) -> Cell {
        Cell {
            mark: mark.to_string(),
            mark_style,
            ..Cell::counted(n, one, many)
        }
    }

    /// The same cell with `label` as its word.
    pub fn with_label(self, label: String) -> Cell {
        Cell { label, ..self }
    }
}

/// Rows of cells, lined up: each column's numbers are right-aligned and
/// its words padded, so the rows read as one block. A zero is dimmed, and
/// so is its word. `None` leaves the cell blank. The last cell is padded
/// too, so text after it lines up.
pub fn columns(rows: &[Vec<Option<Cell>>]) -> Vec<String> {
    let n_columns = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut number_width = vec![0; n_columns];
    let mut label_width = vec![0; n_columns];
    let mut mark_width = vec![0; n_columns];
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if let Some(c) = cell {
                number_width[i] = number_width[i].max(count(c.n).chars().count());
                label_width[i] = label_width[i].max(c.label.chars().count());
                mark_width[i] = mark_width[i].max(width(&c.mark));
            }
        }
    }
    rows.iter()
        .map(|row| {
            let cells: Vec<String> = (0..n_columns)
                .map(|i| {
                    let (nw, lw, mw) = (number_width[i], label_width[i], mark_width[i]);
                    let full = nw + lw + usize::from(lw > 0) + mw + usize::from(mw > 0);
                    match row.get(i).and_then(Option::as_ref) {
                        None => " ".repeat(full),
                        Some(c) => {
                            let style = if c.n == 0 { DIM } else { c.style };
                            let mut text = String::new();
                            if mw > 0 {
                                let pad = mw - width(&c.mark);
                                let mark = format!("{}{}", c.mark, " ".repeat(pad));
                                text.push_str(&paint(c.mark_style, mark));
                                text.push(' ');
                            }
                            text.push_str(&paint(style, format!("{:>nw$}", count(c.n))));
                            if lw > 0 {
                                let label = format!(" {:<lw$}", c.label);
                                text.push_str(&if c.n == 0 { paint(DIM, label) } else { label });
                            }
                            text
                        }
                    }
                })
                .collect();
            cells.join("   ")
        })
        .collect()
}

/// `❌ error:`, after a blank line, so an error stands apart from the
/// step it stopped.
pub fn error_mark() -> String {
    format!("\n{}", paint(ERROR, "❌ error:"))
}

/// Words laid out in columns, like `ls`: filled top to bottom, then left
/// to right, each column as wide as its widest word, as many columns as
/// fit in 80 characters after `indent`.
pub fn grid(items: &[String], indent: usize) -> Vec<String> {
    const GAP: usize = 3;
    let room = 80 - indent.min(40);
    // Each column as wide as its widest word; as many columns as fit.
    let layout = |columns: usize| {
        let rows = items.len().div_ceil(columns);
        let widths: Vec<usize> = items
            .chunks(rows.max(1))
            .map(|column| column.iter().map(|i| width(i)).max().unwrap_or(0))
            .collect();
        (rows, widths)
    };
    let fits = |widths: &[usize]| widths.iter().sum::<usize>() + GAP * (widths.len() - 1) <= room;
    let (rows, widths) = (1..=items.len())
        .rev()
        .map(layout)
        .find(|(_, widths)| fits(widths))
        .unwrap_or_else(|| layout(1));
    (0..rows)
        .map(|r| {
            let mut line = " ".repeat(indent);
            for (c, w) in widths.iter().enumerate() {
                if let Some(item) = items.get(c * rows + r) {
                    line.push_str(item);
                    line.push_str(&" ".repeat(w - width(item) + GAP));
                }
            }
            line.trim_end().to_string()
        })
        .collect()
}

/// How many columns `text` takes in a terminal: emoji take two, other
/// characters one. Enough for momrom's own marks and words.
pub fn width(text: &str) -> usize {
    text.chars()
        .map(|c| {
            if (c as u32) >= 0x1F000 || "✅❌❓❗➖".contains(c) {
                2
            } else {
                1
            }
        })
        .sum()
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
    fn columns_line_up_numbers_and_words() {
        let rows = vec![
            vec![
                Some(Cell::counted(12, "game", "games")),
                Some(Cell::counted(1, "BIOS", "BIOS")),
            ],
            vec![Some(Cell::counted(1, "game", "games")), None],
        ];
        // Not a terminal in tests, so no colors.
        let lines: Vec<String> = columns(&rows)
            .iter()
            .map(|l| anstream::adapter::strip_str(l).to_string())
            .collect();
        assert_eq!(lines, ["12 games   1 BIOS", " 1 game          "]);
    }

    #[test]
    fn grid_fills_columns_like_ls() {
        let items: Vec<String> = ["Ar", "Ca", "En (En-GB, En-US)", "Fi", "Ja"]
            .map(String::from)
            .to_vec();
        assert_eq!(grid(&items, 2), ["  Ar   Ca   En (En-GB, En-US)   Fi   Ja"]);
        let long: Vec<String> = (0..30).map(|i| format!("Region {i:02}")).collect();
        let lines = grid(&long, 4);
        assert!(lines.iter().all(|l| width(l) <= 80));
        assert!(lines[0].starts_with("    Region 00   Region"));
    }

    #[test]
    fn truncate_cuts_long_text() {
        assert_eq!(truncate("abc", 3), "abc");
        assert_eq!(truncate("abcdef", 4), "abc…");
    }
}
