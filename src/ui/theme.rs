//! Colors and marks shared by the screens. Only the terminal's own named
//! colors are used, so the pane follows the terminal's theme.

use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::git::{FileChange, FileDiff, Status};

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const KEY: Style = Style::new().fg(Color::Cyan);
pub const ERROR: Style = Style::new().fg(Color::Red);
pub const ADDED: Style = Style::new().fg(Color::Green);
pub const REMOVED: Style = Style::new().fg(Color::Red);
pub const HUNK: Style = Style::new().fg(Color::Cyan);
pub const COMMENT: Style = Style::new().fg(Color::Yellow);
pub const SUGGESTION: Style = Style::new().fg(Color::Magenta);
/// A bar across the pane, for while a review is awaited.
pub const WAITING: Style = Style::new().fg(Color::Black).bg(Color::Magenta);
pub const RULE: Style = Style::new().fg(Color::DarkGray);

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

/// The path a renamed file had before, with an arrow to lead to its new one.
pub fn renamed_from(change: &FileChange) -> Option<Span<'static>> {
    let old_path = change.old_path.as_ref()?;
    Some(Span::styled(format!("{old_path} → "), DIM))
}

/// How many lines a diff adds and removes, as `+3 -1`. A count of zero is
/// left out, so a new file shows only `+12`.
pub fn line_counts(diff: &FileDiff) -> Vec<Span<'static>> {
    let (added, removed) = diff.line_counts();
    let mut spans = Vec::new();
    let mut gap = "  ";
    if added > 0 {
        spans.push(Span::styled(format!("{gap}+{added}"), ADDED));
        gap = " ";
    }
    if removed > 0 {
        spans.push(Span::styled(format!("{gap}-{removed}"), REMOVED));
    }
    spans
}

/// The first column of a row: a bar on the selected row.
pub fn marker(selected: bool) -> Span<'static> {
    if selected {
        Span::styled("▌", KEY)
    } else {
        Span::raw(" ")
    }
}
