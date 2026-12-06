//! The list of changed files.

use ratatui::Frame;
use ratatui::layout::Rect;
use ratatui::style::Stylize;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use super::{Hints, display_path, draw_message, theme};
use crate::app::App;
use crate::git::FileChange;
use crate::review::comment_count;

pub const HINTS: Hints = &[
    ("j/k", "move"),
    ("enter", "open"),
    ("S", "send review"),
    ("r", "refresh"),
    ("q", "quit"),
];

pub fn title(app: &App) -> Line<'static> {
    let Some(repo) = &app.repo else {
        return Line::from(vec![
            Span::raw(" No repository").bold(),
            Span::styled(format!("  {}", display_path(&app.dir)), theme::DIM),
        ]);
    };
    let count = match app.changes.len() {
        1 => "1 changed file".to_string(),
        n => format!("{n} changed files"),
    };
    Line::from(vec![
        Span::raw(format!(" {count}")).bold(),
        Span::styled(format!("  {}", display_path(repo.root())), theme::DIM),
    ])
}

pub fn render(frame: &mut Frame, area: Rect, app: &App) {
    if app.repo.is_none() {
        return draw_message(frame, area, "This directory is not in a git repository.");
    }
    if app.changes.is_empty() {
        return draw_message(frame, area, "No changes since the last commit.");
    }
    let rows = app
        .changes
        .iter()
        .enumerate()
        .skip(app.files.offset)
        .take(area.height as usize)
        .map(|(index, change)| {
            let comments = app.review.in_file(&change.path).len();
            row(change, comments, index == app.files.selected)
        });
    frame.render_widget(Paragraph::new(rows.collect::<Vec<_>>()), area);
}

fn row(change: &FileChange, comments: usize, selected: bool) -> Line<'_> {
    // Dim the directories so the file names line up as the thing to read.
    let name_start = change.path.rfind('/').map_or(0, |slash| slash + 1);
    let (directory, name) = change.path.split_at(name_start);

    let mut spans = vec![
        theme::marker(selected),
        Span::raw(" "),
        theme::status(change.status),
        Span::raw("  "),
    ];
    if let Some(old_path) = &change.old_path {
        spans.push(Span::styled(format!("{old_path} → "), theme::DIM));
    }
    spans.push(Span::styled(directory, theme::DIM));
    spans.push(Span::raw(name));
    if comments > 0 {
        spans.push(Span::styled(format!("  {}", comment_count(comments)), theme::COMMENT));
    }

    let line = Line::from(spans);
    if selected { line.bold() } else { line }
}
