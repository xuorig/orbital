//! The rows of a screen: a file's name, a hunk's header, a line of a diff,
//! a comment, or a comment that a reviewing agent suggests.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};

use super::theme::{self, Tints};
use crate::app::{
    CommentRow, FileView, RowKind, SUGGESTION_DETACHED, SUGGESTION_MARK, SuggestionRow, ViewRow, comment_gutter,
    detached_label,
};
use crate::cursor::Cursor;
use crate::git::{DiffLine, Hunk, LineKind, Unshown};
use crate::review::{Review, comment_count};

/// What a comment starts with: the mark of a prompt.
pub(super) const COMMENT_MARK: &str = "❯ ";

/// Draws the rows that the window shows. `indent` is how far a diff's rows
/// are set in from the left. With `tints`, a changed line, a hunk's header,
/// a comment and the selected row each have a shade behind them.
#[allow(clippy::too_many_arguments)]
pub fn render(
    frame: &mut Frame,
    area: Rect,
    rows: &[ViewRow],
    cursor: Cursor,
    indent: usize,
    review: &Review,
    suggestions: &Review,
    tints: Option<&Tints>,
) {
    let shown = rows.iter().enumerate().skip(cursor.offset).take(area.height as usize);
    for (place, (index, row)) in shown.enumerate() {
        let selected = index == cursor.selected;
        let marker = theme::marker(selected);
        let width = row.file.number_width;
        let shaded = tints.is_some();
        let line = match &row.kind {
            RowKind::Gap => Line::default(),
            RowKind::File => {
                let path = row.file.path();
                file_line(marker, row.file, review.in_file(path).len(), suggestions.in_file(path).len())
            }
            RowKind::Hunk { hunk, .. } => hunk_line(marker, indent, hunk),
            RowKind::Line(line) => diff_line(marker, indent, line, width, shaded),
            RowKind::Comment(comment) => comment_line(marker, indent, comment, width, area.width, shaded),
            RowKind::Suggestion(suggestion) => suggestion_line(marker, indent, suggestion, width, shaded),
        };
        let area = Rect { y: area.y + place as u16, height: 1, ..area };
        if let Some(tints) = tints {
            shade(frame, area, selected, band(&row.kind, indent, width, tints), tints);
        }
        frame.render_widget(if selected { line.bold() } else { line }, area);
    }
}

/// The shade behind a row, and the column it starts at. A line of a diff
/// is shaded from where the diff starts, and a comment from just before
/// its mark, so that it reads as a note set under the line.
fn band(kind: &RowKind, indent: usize, width: usize, tints: &Tints) -> Option<(usize, Color)> {
    let (start, shade) = match kind {
        RowKind::Gap | RowKind::File => return None,
        RowKind::Hunk { .. } => (1 + indent, tints.hunk),
        RowKind::Line(line) => match line.kind {
            LineKind::Context => return None,
            LineKind::Added => (1 + indent, tints.added),
            LineKind::Removed => (1 + indent, tints.removed),
        },
        RowKind::Comment(_) => (comment_gutter(indent, width), tints.comment),
        RowKind::Suggestion(_) => (comment_gutter(indent, width), tints.suggestion),
    };
    Some((start, shade))
}

/// Fills in what is behind a row: the selected row's shade across the
/// pane, and the row's own `band` from the column it starts at.
fn shade(frame: &mut Frame, row: Rect, selected: bool, band: Option<(usize, Color)>, tints: &Tints) {
    let buffer = frame.buffer_mut();
    if selected {
        buffer.set_style(row, Style::new().bg(tints.selected(None)));
    }
    if let Some((start, shade)) = band {
        let start = (start as u16).min(row.width);
        let band = Rect { x: row.x + start, width: row.width - start, ..row };
        let shade = if selected { tints.selected(Some(shade)) } else { shade };
        buffer.set_style(band, Style::new().bg(shade));
    }
}

/// A file's row: whether its diff is open, its status and name, how much
/// changed, and how many comments it has, written and suggested.
fn file_line<'a>(marker: Span<'a>, file: &'a FileView, comments: usize, suggestions: usize) -> Line<'a> {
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
    if suggestions > 0 {
        spans.push(Span::styled(format!("  {suggestions} suggested"), theme::SUGGESTION));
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
/// `width` is how wide each line number column is. A changed line that is
/// `shaded` has its color behind it, so only its sign is in that color.
fn diff_line<'a>(marker: Span<'a>, indent: usize, line: &DiffLine, width: usize, shaded: bool) -> Line<'a> {
    let number = |number: Option<u32>| match number {
        Some(number) => format!("{number:>width$}"),
        None => " ".repeat(width),
    };
    let (sign, style) = match line.kind {
        LineKind::Context => (' ', Style::new()),
        LineKind::Added => ('+', theme::ADDED),
        LineKind::Removed => ('-', theme::REMOVED),
    };
    let text_style = if shaded { Style::new() } else { style };
    Line::from(vec![
        marker,
        Span::styled(
            format!("{}{} {} ", " ".repeat(indent), number(line.old_line), number(line.new_line)),
            theme::DIM,
        ),
        Span::styled(format!("{sign} "), style),
        Span::styled(printable(&line.text), text_style),
    ])
}

/// A comment, which starts where the text of the diff's lines starts, with
/// the mark of a prompt before it: it is what the agent will be told.
/// `columns` is the width of the screen. One that is still being written
/// is slanted: it is written in full above the key hints.
fn comment_line<'a>(
    marker: Span<'a>,
    indent: usize,
    comment: &CommentRow<'a>,
    width: usize,
    columns: u16,
    shaded: bool,
) -> Line<'a> {
    let gutter = comment_gutter(indent, width);
    let label = match comment.detached {
        true => detached_label(comment.anchor, "no longer in the diff"),
        false => String::new(),
    };
    // What the marker, the gutter, the mark and the label leave, less a
    // column at the end.
    let before = 1 + gutter + COMMENT_MARK.chars().count() + label.chars().count();
    let text = start_of(comment.text, (columns as usize).saturating_sub(before + 1));
    let text_style = if shaded { Style::new() } else { theme::COMMENT };
    let text_style = if comment.editing { text_style.italic() } else { text_style };
    Line::from(vec![
        marker,
        Span::raw(" ".repeat(gutter)),
        Span::styled(COMMENT_MARK, theme::COMMENT.bold()),
        Span::styled(label, theme::DIM),
        Span::styled(text, text_style),
    ])
}

/// One row of a suggestion, which starts where a comment does. Its first
/// row has the suggestion's mark, and the rows after it are set in to line
/// up with the text of the first. The first row of one whose line isn't in
/// the diff says which line that is.
fn suggestion_line<'a>(
    marker: Span<'a>,
    indent: usize,
    suggestion: &SuggestionRow<'a>,
    width: usize,
    shaded: bool,
) -> Line<'a> {
    let gutter = " ".repeat(comment_gutter(indent, width));
    let mark = match suggestion.first {
        true => Span::styled(SUGGESTION_MARK, theme::SUGGESTION.bold()),
        false => Span::raw(" ".repeat(SUGGESTION_MARK.chars().count())),
    };
    let mut spans = vec![marker, Span::raw(gutter), mark];
    if suggestion.first && suggestion.detached {
        spans.push(Span::styled(detached_label(suggestion.anchor, SUGGESTION_DETACHED), theme::DIM));
    }
    let text_style = if shaded { Style::new() } else { theme::SUGGESTION };
    spans.push(Span::styled(printable(suggestion.text), text_style));
    Line::from(spans)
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
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use ratatui::buffer::Buffer;

    use super::*;
    use crate::git::{FileChange, FileDiff, Status};
    use crate::review::{Anchor, Side};
    use crate::ui::theme::tests::DARK;

    /// A file of two added lines on a screen of its own, with a comment
    /// under the first line, drawn 24 columns wide with the second line
    /// selected.
    fn drawn(tints: Option<&Tints>) -> Buffer {
        let change = FileChange { path: "a.rs".to_string(), old_path: None, status: Status::Added };
        let file = FileView::new(change, FileDiff::added("first\nsecond"));
        let hunk = &file.diff.hunks[0];
        let comment = CommentRow {
            anchor: Anchor { line: 1, side: Side::New },
            text: "why?",
            editing: false,
            detached: false,
        };
        let kinds = vec![
            RowKind::Hunk { position: 0, hunk },
            RowKind::Line(&hunk.lines[0]),
            RowKind::Comment(comment),
            RowKind::Line(&hunk.lines[1]),
        ];
        let rows: Vec<ViewRow> = kinds.into_iter().map(|kind| ViewRow { file: &file, kind }).collect();
        let cursor = Cursor { selected: 3, offset: 0 };
        let (review, suggestions) = (Review::default(), Review::default());
        let mut terminal = Terminal::new(TestBackend::new(24, 4)).unwrap();
        terminal
            .draw(|frame| render(frame, frame.area(), &rows, cursor, 0, &review, &suggestions, tints))
            .unwrap();
        terminal.backend().buffer().clone()
    }

    /// The row at `y` as text, and the background of each of its cells.
    fn row(buffer: &Buffer, y: u16) -> (String, Vec<Color>) {
        let cells = (0..buffer.area.width).map(|x| &buffer[(x, y)]);
        (cells.clone().map(|cell| cell.symbol()).collect(), cells.map(|cell| cell.bg).collect())
    }

    #[test]
    fn rows_have_no_shade_on_a_terminal_that_does_not_say_its_colors() {
        let buffer = drawn(None);
        assert_eq!(row(&buffer, 1).0.trim_end(), "   1 + first");
        assert_eq!(row(&buffer, 2).0.trim_end(), "       ❯ why?");
        assert_eq!(row(&buffer, 3).0.trim_end(), "▌  2 + second");
        assert!(buffer.content.iter().all(|cell| cell.bg == Color::Reset));
        // An added line and a comment are told by the color of their text.
        assert_eq!(buffer[(7, 1)].fg, Color::Green);
        assert_eq!(buffer[(9, 2)].fg, Color::Yellow);
    }

    #[test]
    fn a_changed_line_is_shaded_from_where_the_diff_starts() {
        let tints = Tints::new(DARK);
        let buffer = drawn(Some(&tints));
        // The same text as without shades.
        assert_eq!(row(&buffer, 1).0.trim_end(), "   1 + first");

        let (_, hunk) = row(&buffer, 0);
        assert_eq!(hunk[0], Color::Reset);
        assert!(hunk[1..].iter().all(|shade| *shade == tints.hunk));

        // The shade reaches the end of the row, past the end of the text.
        let (_, added) = row(&buffer, 1);
        assert_eq!(added[0], Color::Reset);
        assert!(added[1..].iter().all(|shade| *shade == tints.added));
        // The shade says the line is added, so only the sign is green.
        assert_eq!(buffer[(5, 1)].fg, Color::Green);
        assert_eq!(buffer[(7, 1)].fg, Color::Reset);
    }

    #[test]
    fn a_comment_is_shaded_from_just_before_its_mark() {
        let tints = Tints::new(DARK);
        let (text, comment) = row(&drawn(Some(&tints)), 2);
        assert_eq!(text.trim_end(), "       ❯ why?");
        assert!(comment[..6].iter().all(|shade| *shade == Color::Reset));
        assert!(comment[6..].iter().all(|shade| *shade == tints.comment));
    }

    #[test]
    fn the_selected_row_is_shaded_across_the_pane() {
        let tints = Tints::new(DARK);
        let (_, selected) = row(&drawn(Some(&tints)), 3);
        assert_eq!(selected[0], tints.selected(None));
        assert!(selected[1..].iter().all(|shade| *shade == tints.selected(Some(tints.added))));
    }

    #[test]
    fn a_long_comment_shows_its_start_when_not_being_written() {
        assert_eq!(start_of("short", 10), "short");
        assert_eq!(start_of("a comment that is too long", 12), "a comment…");
        assert_eq!(start_of("a comment that is too long", 15), "a comment that…");
        assert_eq!(start_of("unbreakable", 6), "unbre…");
    }
}
