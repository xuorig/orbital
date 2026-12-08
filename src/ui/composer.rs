//! The comment being written, shown whole above the key hints the way an
//! agent shows its prompt: between two rules, after the mark of a prompt.
//! Under its line in the diff there is room for only one row of it.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use unicode_width::UnicodeWidthStr;

use super::rows::COMMENT_MARK;
use super::theme;
use crate::app::{Draft, wrap};
use crate::review::location;

/// What stands where typing goes.
const CARET: &str = "█";

/// What the first row shows in place of the mark when the rows before it
/// are out of sight.
const CUT: &str = "… ";

/// What the rule above the comment says: the line the comment is about.
pub fn title(draft: &Draft) -> String {
    format!("Comment on {}", location(&draft.path, draft.anchor))
}

/// How many rows the comment takes in a pane of `columns`, up to `most`.
pub fn height(draft: &Draft, columns: u16, most: u16) -> u16 {
    let rows = wrap(&typed(draft), room(columns)).len();
    rows.min(most.max(1) as usize) as u16
}

pub fn render(frame: &mut Frame, area: Rect, draft: &Draft) {
    frame.render_widget(Paragraph::new(lines(draft, area.height as usize, area.width)), area);
}

/// The comment in `height` rows of `columns`. One too long for them shows
/// its end, which is where typing goes.
fn lines(draft: &Draft, height: usize, columns: u16) -> Vec<Line<'static>> {
    let typed = typed(draft);
    let rows = wrap(&typed, room(columns));
    let hidden = rows.len().saturating_sub(height);
    let lines = rows.iter().enumerate().skip(hidden).map(|(index, row)| {
        let lead = match index {
            0 => Span::styled(COMMENT_MARK, theme::COMMENT).bold(),
            _ if index == hidden => Span::styled(CUT, theme::DIM),
            _ => Span::raw(" ".repeat(COMMENT_MARK.width())),
        };
        // The caret is the last thing typed, in the comment's color.
        let (text, caret) = match row.strip_suffix(CARET) {
            Some(text) => (text, CARET),
            None => (*row, ""),
        };
        Line::from(vec![Span::raw(" "), lead, Span::raw(text.to_string()), Span::styled(caret, theme::COMMENT)])
    });
    lines.collect()
}

/// The comment so far, and the caret after it.
fn typed(draft: &Draft) -> String {
    format!("{}{CARET}", draft.text)
}

/// How many columns a row of the comment has: what a column on each side
/// and the mark leave.
fn room(columns: u16) -> usize {
    (columns as usize).saturating_sub(2 + COMMENT_MARK.width())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{Anchor, Side};

    fn draft(text: &str) -> Draft {
        let anchor = Anchor { line: 15, side: Side::New };
        Draft { path: "src/a.rs".to_string(), anchor, quoted: String::new(), text: text.to_string(), suggested: false }
    }

    fn text(draft: &Draft, height: usize, columns: u16) -> Vec<String> {
        lines(draft, height, columns).iter().map(Line::to_string).collect()
    }

    #[test]
    fn says_which_line_the_comment_is_about() {
        assert_eq!(title(&draft("")), "Comment on src/a.rs:15");
    }

    #[test]
    fn a_comment_starts_as_a_prompt_with_nothing_typed() {
        assert_eq!(height(&draft(""), 40, 5), 1);
        assert_eq!(text(&draft(""), 1, 40), [" ❯ █"]);
        // A space that was typed moves the caret along.
        assert_eq!(text(&draft("why "), 1, 40), [" ❯ why █"]);
    }

    #[test]
    fn a_long_comment_takes_as_many_rows_as_it_needs() {
        let long = draft("one two three four five six");
        // Sixteen columns leave twelve for the text.
        assert_eq!(height(&long, 16, 5), 3);
        assert_eq!(text(&long, 3, 16), [" ❯ one two", "   three four", "   five six█"]);
    }

    #[test]
    fn a_comment_in_wide_characters_stays_inside_the_pane() {
        // Sixteen columns leave twelve for the text, which is six of
        // these characters and not twelve.
        let wide = draft("日本語日本語日本語");
        assert_eq!(height(&wide, 16, 5), 2);
        let rows = lines(&wide, 2, 16);
        assert_eq!(text(&wide, 2, 16), [" ❯ 日本語日本語", "   日本語█"]);
        assert!(rows.iter().all(|row| row.width() <= 16));
    }

    #[test]
    fn a_comment_too_long_for_its_rows_shows_its_end() {
        let long = draft("one two three four five six");
        assert_eq!(height(&long, 16, 2), 2);
        assert_eq!(text(&long, 2, 16), [" … three four", "   five six█"]);
        // Even a pane with no room to spare gives it a row.
        assert_eq!(height(&long, 16, 0), 1);
    }
}
