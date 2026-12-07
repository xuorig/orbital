//! The list a reviewer is picked from, drawn over the middle of the page.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Paragraph};

use super::theme;
use crate::providers::Reviewer;

/// Draws the reviewers in a box in the middle of `area`, each with its
/// number, and a bar beside the `selected` one. `author` is the program of
/// the agent that made the changes, which is pointed out when it is one of
/// them: a review by another agent is worth more.
pub fn render(frame: &mut Frame, area: Rect, reviewers: &[Reviewer], selected: usize, author: Option<&str>) {
    let name_width = reviewers.iter().map(|reviewer| reviewer.name.len()).max().unwrap_or(0);
    let lines: Vec<Line> = reviewers
        .iter()
        .enumerate()
        .map(|(index, reviewer)| {
            let name = format!("{:name_width$}", reviewer.name);
            let name = if index == selected { Span::raw(name).bold() } else { Span::raw(name) };
            let mut spans = vec![
                theme::marker(index == selected),
                Span::styled(format!("{} ", index + 1), theme::KEY),
                name,
                Span::styled(format!("  {}", reviewer.program), theme::DIM),
            ];
            if Some(reviewer.program) == author {
                spans.push(Span::styled("  made the changes", theme::DIM));
            }
            spans.push(Span::raw(" "));
            Line::from(spans)
        })
        .collect();

    let title = " Review with ";
    let widest = lines.iter().map(Line::width).max().unwrap_or(0).max(title.len() + 2);
    // The box is the lines and a border around them, and never larger than
    // the page.
    let width = (widest as u16 + 2).min(area.width);
    let height = (lines.len() as u16 + 2).min(area.height);
    let around = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let block = Block::bordered().title(title).border_style(theme::SUGGESTION);
    frame.render_widget(Clear, around);
    frame.render_widget(Paragraph::new(lines).block(block), around);
}
