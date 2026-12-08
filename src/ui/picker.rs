//! The list a reviewer is picked from, drawn over the middle of the page.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding, Paragraph};

use super::theme::{self, Tints};
use crate::app::Offered;

/// What stands for a model that is left to the agent.
const OWN_MODEL: &str = "default model";

/// Draws the reviewers in a box in the middle of `area`, each with its
/// number and what it would review with, and a bar beside the `selected`
/// one. `author` is the program of the agent that made the changes, which
/// is pointed out when it is one of them: a review by another agent is
/// worth more. With `tints`, the box is a shade apart from the page.
pub fn render(
    frame: &mut Frame,
    area: Rect,
    offered: &[Offered],
    selected: usize,
    author: Option<&str>,
    tints: Option<&Tints>,
) {
    let lines = lines(offered, selected, author);
    let title = " Review with ";
    let widest = lines.iter().map(Line::width).max().unwrap_or(0).max(title.len() + 2);
    // The box is the lines, a column on each side of them and a border
    // around that, and never larger than the page.
    let width = (widest as u16 + 4).min(area.width);
    let height = (lines.len() as u16 + 2).min(area.height);
    let around = Rect {
        x: area.x + (area.width - width) / 2,
        y: area.y + (area.height - height) / 2,
        width,
        height,
    };
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .border_style(theme::SUGGESTION)
        .title(Line::from(title).bold())
        .padding(Padding::horizontal(1))
        .style(tints.map_or(Style::new(), |tints| Style::new().bg(tints.panel)));
    frame.render_widget(Clear, around);
    frame.render_widget(Paragraph::new(lines).block(block), around);
}

/// A line for each reviewer: its number, its name, its program, and the
/// model and effort it would review with.
fn lines<'a>(offered: &[Offered<'a>], selected: usize, author: Option<&str>) -> Vec<Line<'a>> {
    let widest = |text: fn(&Offered) -> &'static str| offered.iter().map(|offered| text(offered).len()).max();
    let name_width = widest(|offered| offered.reviewer.name).unwrap_or(0);
    let program_width = widest(|offered| offered.reviewer.program).unwrap_or(0);
    let lines = offered.iter().enumerate().map(|(index, offered)| {
        let reviewer = offered.reviewer;
        let name = format!("{:name_width$}", reviewer.name);
        let name = if index == selected { Span::raw(name).bold() } else { Span::raw(name) };
        let mut spans = vec![
            theme::marker(index == selected),
            Span::styled(format!("{} ", index + 1), theme::KEY),
            name,
            Span::styled(format!("  {:program_width$}  ", reviewer.program), theme::DIM),
            match offered.model {
                Some(model) => Span::raw(model),
                None => Span::styled(OWN_MODEL, theme::DIM),
            },
        ];
        if let Some(effort) = offered.effort {
            spans.extend([Span::styled(" · ", theme::DIM), Span::raw(effort)]);
        }
        if Some(reviewer.program) == author {
            spans.push(Span::styled("  made the changes", theme::DIM));
        }
        spans.push(Span::raw(" "));
        Line::from(spans)
    });
    lines.collect()
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use anyhow::bail;

    use super::*;
    use crate::providers::{Recipe, Reviewer};

    /// An installed agent that can review, which is never run.
    fn reviewer(name: &'static str, program: &'static str) -> Reviewer {
        let recipe = Recipe {
            command: |program, _, _, _| Ok(program()),
            models: |_| Vec::new(),
            runs_commands: false,
            activity: |_| None,
            answer: |_, _| bail!("unused"),
        };
        Reviewer { name, program, path: PathBuf::from("/nonexistent").join(program), recipe, dirs: Vec::new() }
    }

    #[test]
    fn each_reviewer_is_listed_with_what_it_reviews_with() {
        let (claude, codex) = (reviewer("Claude Code", "claude"), reviewer("Codex", "codex"));
        let agy = reviewer("Antigravity", "agy");
        let offered = [
            Offered { reviewer: &claude, model: Some("Opus"), effort: Some("high") },
            Offered { reviewer: &codex, model: None, effort: Some("low") },
            Offered { reviewer: &agy, model: None, effort: None },
        ];
        let lines: Vec<String> = lines(&offered, 1, Some("agy")).iter().map(Line::to_string).collect();
        assert_eq!(
            lines,
            [
                " 1 Claude Code  claude  Opus · high ",
                "▌2 Codex        codex   default model · low ",
                " 3 Antigravity  agy     default model  made the changes ",
            ]
        );
    }
}
