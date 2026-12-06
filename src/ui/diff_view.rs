//! One file's diff, with the review's comments under their lines.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{Hints, draw_message, theme};
use crate::app::{CommentRow, OpenFile, ViewRow};
use crate::git::{DiffLine, LineKind};
use crate::review::{Review, Side};

const HINTS: Hints = &[
    ("j/k", "move"),
    ("c", "comment"),
    ("x", "delete comment"),
    ("S", "send review"),
    ("q", "back"),
];

const EDITING_HINTS: Hints = &[("enter", "save"), ("esc", "cancel")];

pub fn hints(open: &OpenFile) -> Hints {
    if open.draft.is_some() { EDITING_HINTS } else { HINTS }
}

pub fn title(open: &OpenFile) -> Line<'_> {
    let mut spans = vec![
        Span::raw(" "),
        theme::status(open.change.status),
        Span::raw("  "),
    ];
    if let Some(old_path) = &open.change.old_path {
        spans.push(Span::styled(format!("{old_path} → "), theme::DIM));
    }
    spans.push(Span::raw(open.change.path.as_str()).bold());
    if !open.diff.hunks.is_empty() {
        let (added, removed) = open.diff.line_counts();
        spans.push(Span::styled(format!("  +{added}"), theme::ADDED));
        spans.push(Span::styled(format!(" -{removed}"), theme::REMOVED));
    }
    Line::from(spans)
}

pub fn render(frame: &mut Frame, area: Rect, open: &OpenFile, review: &Review) {
    let rows = open.rows(review);
    if rows.is_empty() {
        let message = if open.diff.binary { "Binary file." } else { "No changed lines." };
        return draw_message(frame, area, message);
    }
    // Both line number columns are as wide as the largest number.
    let width = open.diff.last_line_number().to_string().len();

    let lines = rows
        .iter()
        .enumerate()
        .skip(open.cursor.offset)
        .take(area.height as usize)
        .map(|(index, row)| {
            let selected = index == open.cursor.selected;
            let marker = theme::marker(selected);
            let line = match row {
                ViewRow::Hunk(hunk) => {
                    Line::from(vec![marker, Span::styled(hunk.header.as_str(), theme::HUNK)])
                }
                ViewRow::Line(line) => diff_line(marker, line, width),
                ViewRow::Comment(comment) => comment_line(marker, comment, width, area.width),
            };
            if selected { line.bold() } else { line }
        });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
}

/// A line of the diff: its old and new line numbers, a sign, and the text.
fn diff_line<'a>(marker: Span<'a>, line: &DiffLine, width: usize) -> Line<'a> {
    let number = |number: Option<u32>| match number {
        Some(number) => format!("{number:>width$}"),
        None => " ".repeat(width),
    };
    let (sign, style) = match line.kind {
        LineKind::Context => (' ', Style::new()),
        LineKind::Added => ('+', theme::ADDED),
        LineKind::Removed => ('-', theme::REMOVED),
    };
    Line::from(vec![
        marker,
        Span::styled(
            format!("{} {} ", number(line.old_line), number(line.new_line)),
            theme::DIM,
        ),
        Span::styled(format!("{sign} {}", printable(&line.text)), style),
    ])
}

/// A comment, indented to start where the text of the diff's lines starts.
/// `columns` is the width of the screen.
fn comment_line<'a>(
    marker: Span<'a>,
    comment: &CommentRow<'a>,
    width: usize,
    columns: u16,
) -> Line<'a> {
    // Two line numbers, the spaces after each, and the sign and its space.
    let indent = 2 * width + 4;
    let mut lead = format!("{}└ ", " ".repeat(indent));
    if comment.detached {
        let side = match comment.anchor.side {
            Side::Old => "old line",
            Side::New => "line",
        };
        lead += &format!("{side} {}, no longer in the diff: ", comment.anchor.line);
    }

    let text = if comment.editing {
        // Leave room for the marker and for the block that shows where
        // typing goes, and keep the end of a long comment in view.
        let room = (columns as usize).saturating_sub(lead.chars().count() + 2);
        format!("{}█", end_of(comment.text, room))
    } else {
        comment.text.to_string()
    };
    Line::from(vec![
        marker,
        Span::styled(lead, theme::DIM),
        Span::styled(text, theme::COMMENT),
    ])
}

/// The text, or its last `room` characters when it is longer than that.
fn end_of(text: &str, room: usize) -> String {
    let length = text.chars().count();
    if length <= room {
        return text.to_string();
    }
    let shown = room.saturating_sub(1);
    let end: String = text.chars().skip(length - shown).collect();
    format!("…{end}")
}

/// The text with tabs widened to spaces and other control characters, which
/// would garble the screen, left out.
fn printable(text: &str) -> String {
    text.replace('\t', "    ")
        .chars()
        .filter(|character| !character.is_control())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_comment_shows_its_end_while_typing() {
        assert_eq!(end_of("short", 10), "short");
        assert_eq!(end_of("exactly ten", 11), "exactly ten");
        assert_eq!(end_of("a comment that is too long", 9), "…too long");
    }
}
