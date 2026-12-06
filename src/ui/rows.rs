//! The rows of a screen: a file's name, a hunk's header, a line of a diff,
//! or a comment.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::theme;
use crate::app::{CommentRow, FileView, RowKind, ViewRow};
use crate::cursor::Cursor;
use crate::git::{DiffLine, Hunk, LineKind, Unshown};
use crate::review::{Review, Side, comment_count};

/// Draws the rows that the window shows. `indent` is how far a diff's rows
/// are set in from the left.
pub fn render(
    frame: &mut Frame,
    area: Rect,
    rows: &[ViewRow],
    cursor: Cursor,
    indent: usize,
    review: &Review,
) {
    let shown = rows.iter().enumerate().skip(cursor.offset).take(area.height as usize);
    let lines = shown.map(|(index, row)| {
        let selected = index == cursor.selected;
        let marker = theme::marker(selected);
        let width = row.file.number_width;
        let line = match &row.kind {
            RowKind::Gap => Line::default(),
            RowKind::File => {
                let comments = review.in_file(row.file.path()).len();
                file_line(marker, row.file, comments)
            }
            RowKind::Hunk { hunk, .. } => hunk_line(marker, indent, hunk),
            RowKind::Line(line) => diff_line(marker, indent, line, width),
            RowKind::Comment(comment) => comment_line(marker, indent, comment, width, area.width),
        };
        if selected { line.bold() } else { line }
    });
    frame.render_widget(Paragraph::new(lines.collect::<Vec<_>>()), area);
}

/// A file's row: whether its diff is open, its status and name, how much
/// changed, and how many comments it has.
fn file_line<'a>(marker: Span<'a>, file: &'a FileView, comments: usize) -> Line<'a> {
    let change = &file.change;
    // Dim the directories so the file names line up as the thing to read.
    let name_start = change.path.rfind('/').map_or(0, |slash| slash + 1);
    let (directory, name) = change.path.split_at(name_start);
    let fold = match (file.diff.row_count(), file.is_open()) {
        (0, _) => " ",
        (_, true) => "▾",
        (_, false) => "▸",
    };

    let mut spans = vec![
        marker,
        Span::styled(fold, theme::DIM),
        Span::raw(" "),
        theme::status(change.status),
        Span::raw("  "),
    ];
    spans.extend(theme::renamed_from(change));
    spans.push(Span::styled(directory, theme::DIM));
    // A reviewed file steps back, so that what is new to read stands out.
    spans.push(match file.reviewed {
        true => Span::styled(name, theme::DIM),
        false => Span::raw(name).bold(),
    });
    match file.diff.unshown {
        Some(Unshown::Binary) => spans.push(Span::styled("  binary", theme::DIM)),
        Some(Unshown::TooLarge) => spans.push(Span::styled("  too large to show", theme::DIM)),
        None => spans.extend(theme::line_counts(&file.diff)),
    }
    if file.reviewed {
        spans.push(Span::styled("  ✓", theme::DIM));
    }
    if comments > 0 {
        spans.push(Span::styled(format!("  {}", comment_count(comments)), theme::COMMENT));
    }
    Line::from(spans)
}

/// A hunk's header. Its line ranges repeat what the line numbers show, so
/// they step back, and the context after them, such as the function the
/// hunk is in, stands out.
fn hunk_line<'a>(marker: Span<'a>, indent: usize, hunk: &'a Hunk) -> Line<'a> {
    let header = hunk.header.as_str();
    // The ranges end at the second "@@".
    let end = header.match_indices("@@").nth(1).map_or(header.len(), |(at, _)| at + 2);
    let (ranges, context) = header.split_at(end);
    Line::from(vec![
        marker,
        Span::raw(" ".repeat(indent)),
        Span::styled(ranges, theme::DIM),
        Span::styled(context, theme::HUNK),
    ])
}

/// A line of the diff: its old and new line numbers, a sign, and the text.
/// `width` is how wide each line number column is.
fn diff_line<'a>(marker: Span<'a>, indent: usize, line: &DiffLine, width: usize) -> Line<'a> {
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
            format!("{}{} {} ", " ".repeat(indent), number(line.old_line), number(line.new_line)),
            theme::DIM,
        ),
        Span::styled(format!("{sign} {}", printable(&line.text)), style),
    ])
}

/// A comment, indented to start where the text of the diff's lines starts.
/// `columns` is the width of the screen.
fn comment_line<'a>(
    marker: Span<'a>,
    indent: usize,
    comment: &CommentRow<'a>,
    width: usize,
    columns: u16,
) -> Line<'a> {
    // Two line numbers, the spaces after each, and the sign and its space.
    let gutter = indent + 2 * width + 4;
    let mut lead = format!("{}└ ", " ".repeat(gutter));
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
        let room = (columns as usize).saturating_sub(lead.chars().count() + 1);
        start_of(comment.text, room)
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

/// The text, or as many of its first words as fit in `room` characters
/// with a `…` after them when it is longer than that.
pub(super) fn start_of(text: &str, room: usize) -> String {
    if text.chars().count() <= room {
        return text.to_string();
    }
    let shown: String = text.chars().take(room.saturating_sub(1)).collect();
    // A word that doesn't fit whole is left out, unless it is the only one.
    let next_is_space = text.chars().nth(shown.chars().count()).is_some_and(char::is_whitespace);
    let words = match shown.rfind(char::is_whitespace) {
        Some(space) if !next_is_space => &shown[..space],
        _ => shown.as_str(),
    };
    format!("{}…", words.trim_end())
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

    #[test]
    fn a_long_comment_shows_its_start_when_not_being_written() {
        assert_eq!(start_of("short", 10), "short");
        assert_eq!(start_of("a comment that is too long", 12), "a comment…");
        assert_eq!(start_of("a comment that is too long", 15), "a comment that…");
        assert_eq!(start_of("unbreakable", 6), "unbre…");
    }
}
