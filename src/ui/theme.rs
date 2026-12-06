//! Colors and marks shared by the screens. Only the terminal's own named
//! colors are used, so the pane follows the terminal's theme.

use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::git::Status;

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const KEY: Style = Style::new().fg(Color::Cyan);
pub const ERROR: Style = Style::new().fg(Color::Red);
pub const ADDED: Style = Style::new().fg(Color::Green);
pub const REMOVED: Style = Style::new().fg(Color::Red);
pub const HUNK: Style = Style::new().fg(Color::Cyan);
pub const COMMENT: Style = Style::new().fg(Color::Yellow);

/// The letter and color that stand for a file's status.
pub fn status(status: Status) -> Span<'static> {
    let (letter, color) = match status {
        Status::Added => ("A", Color::Green),
        Status::Modified => ("M", Color::Yellow),
        Status::Deleted => ("D", Color::Red),
        Status::Renamed => ("R", Color::Blue),
        Status::Untracked => ("?", Color::Green),
        Status::Conflicted => ("U", Color::Magenta),
    };
    Span::styled(letter, Style::new().fg(color))
}

/// The first column of a row: a bar on the selected row.
pub fn marker(selected: bool) -> Span<'static> {
    if selected {
        Span::styled("▌", KEY)
    } else {
        Span::raw(" ")
    }
}
