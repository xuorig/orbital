//! The comments waiting to be sent, listed under the files on the main page.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::rows::start_of;
use super::theme;
use crate::review::{Review, location};

/// The rows above the comments: a blank one, then the heading.
const HEADING_ROWS: usize = 2;

/// How many rows the summary takes of the `available` ones: none without
/// comments, and never more than a third, so the files keep most of them.
pub fn height(review: &Review, available: u16) -> u16 {
    if review.is_empty() {
        return 0;
    }
    let wanted = HEADING_ROWS + review.len();
    wanted.min(available as usize / 3) as u16
}

pub fn render(frame: &mut Frame, area: Rect, review: &Review) {
    let lines = lines(review, area.height as usize, area.width as usize);
    frame.render_widget(Paragraph::new(lines), area);
}

/// The summary in `height` rows of `columns`. When the comments don't all
/// fit, the last row says how many are left out, and a comment too long
/// for its row ends in `…`.
fn lines(review: &Review, height: usize, columns: usize) -> Vec<Line<'_>> {
    let room = height.saturating_sub(HEADING_ROWS);
    let shown = if review.len() > room { room.saturating_sub(1) } else { review.len() };

    let locations: Vec<String> = review
        .iter()
        .take(shown)
        .map(|(path, comment)| location(path, comment.anchor))
        .collect();
    let width = locations.iter().map(|location| location.chars().count()).max().unwrap_or(0);

    let mut lines = vec![Line::default(), Line::from(" Comments".bold())];
    for (location, (_, comment)) in locations.into_iter().zip(review.iter()) {
        let room = columns.saturating_sub(width + 4);
        lines.push(Line::from(vec![
            Span::styled(format!("  {location:<width$}  "), theme::DIM),
            Span::styled(start_of(&comment.text, room), theme::COMMENT),
        ]));
    }
    if shown < review.len() {
        let more = review.len() - shown;
        lines.push(Line::styled(format!("  … and {more} more"), theme::DIM));
    }
    lines.truncate(height);
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::review::{Anchor, Comment, Side};

    fn review_of(count: u32) -> Review {
        let mut review = Review::default();
        for line in 1..=count {
            let anchor = Anchor { line, side: Side::New };
            let text = format!("comment {line}");
            review.set("src/a.rs", Comment { anchor, quoted: String::new(), text, from_review: false });
        }
        review
    }

    fn text(review: &Review, height: usize) -> Vec<String> {
        lines(review, height, 80).iter().map(Line::to_string).collect()
    }

    #[test]
    fn takes_no_room_without_comments() {
        assert_eq!(height(&Review::default(), 40), 0);
    }

    #[test]
    fn takes_a_row_per_comment_up_to_a_third_of_the_screen() {
        assert_eq!(height(&review_of(3), 40), 5);
        assert_eq!(height(&review_of(30), 40), 13);
    }

    #[test]
    fn lists_each_comment_beside_its_location() {
        let mut review = review_of(1);
        let anchor = Anchor { line: 12, side: Side::Old };
        review.set("b.rs", Comment { anchor, quoted: String::new(), text: "why?".into(), from_review: false });
        assert_eq!(
            text(&review, 4),
            [
                "",
                " Comments",
                "  b.rs:12 (removed line)  why?",
                "  src/a.rs:1              comment 1",
            ]
        );
    }

    #[test]
    fn says_how_many_comments_did_not_fit() {
        assert_eq!(
            text(&review_of(5), 5),
            [
                "",
                " Comments",
                "  src/a.rs:1  comment 1",
                "  src/a.rs:2  comment 2",
                "  … and 3 more",
            ]
        );
    }
}
