//! Drawing. This module reads the app's state and renders it, and decides
//! nothing else: what a key does lives in `app`, and what changed in `git`.

mod comment_summary;
mod diff_view;
mod file_list;
mod theme;

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::agent::Agent;
use crate::app::{App, Notice};
use crate::review::comment_count;

/// Key hints for the footer: the keys, then what they do.
type Hints = &'static [(&'static str, &'static str)];

pub fn draw(frame: &mut Frame, app: &mut App) {
    let [header, body, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    // The file list shares its screen with a summary of the comments, which
    // sits right under the last file.
    let (body, summary) = match app.open {
        Some(_) => (body, Rect::default()),
        None => {
            let summary_height = comment_summary::height(&app.review, body.height);
            // An empty list still needs two rows, to say that it is empty.
            let list_height = app.changes.len().max(2).min((body.height - summary_height) as usize);
            let [list, summary, _] = Layout::vertical([
                Constraint::Length(list_height as u16),
                Constraint::Length(summary_height),
                Constraint::Min(0),
            ])
            .areas(body);
            (list, summary)
        }
    };

    // Scrolling depends on how tall the body is, which is only known here.
    app.set_body_height(body.height as usize);
    let app = &*app;

    let (title, hints) = match &app.open {
        Some(open) => {
            diff_view::render(frame, body, open, &app.review);
            (diff_view::title(open), diff_view::hints(open))
        }
        None => {
            file_list::render(frame, body, app);
            comment_summary::render(frame, summary, &app.review);
            (file_list::title(app), file_list::HINTS)
        }
    };
    draw_header(frame, header, title, app);
    draw_footer(frame, footer, hints, app.notice.as_ref());
}

/// The screen's title on the left. On the right, how many comments are
/// waiting to be sent, and the agent's pane.
fn draw_header(frame: &mut Frame, area: Rect, title: Line, app: &App) {
    let mut status = Vec::new();
    if !app.review.is_empty() {
        let count = comment_count(app.review.len());
        status.push(Span::styled(format!("{count}  "), theme::COMMENT));
    }
    if let Some(agent) = &app.agent {
        status.extend(agent_label(agent));
    }
    let status = Line::from(status);

    let [left, right] =
        Layout::horizontal([Constraint::Min(0), Constraint::Length(status.width() as u16)])
            .areas(area);
    frame.render_widget(title, left);
    frame.render_widget(status, right);
}

fn agent_label(agent: &Agent) -> Vec<Span<'static>> {
    let id = short_id(agent.block());
    if !agent.is_connected() {
        return vec![Span::styled(format!("agent {id} not connected "), theme::DIM)];
    }
    let program = agent.program().unwrap_or("agent").to_string();
    vec![
        Span::raw(program),
        Span::styled(format!(" {id} "), theme::DIM),
    ]
}

/// The key hints, or what the last command had to say in their place.
fn draw_footer(frame: &mut Frame, area: Rect, hints: Hints, notice: Option<&Notice>) {
    let line = match notice {
        Some(Notice::Error(error)) => Line::styled(format!(" {error}"), theme::ERROR),
        Some(Notice::Info(message)) => Line::raw(format!(" {message}")),
        None => {
            let spans = hints.iter().flat_map(|(keys, action)| {
                [
                    Span::styled(format!(" {keys}"), theme::KEY),
                    Span::styled(format!(" {action} "), theme::DIM),
                ]
            });
            Line::from(spans.collect::<Vec<_>>())
        }
    };
    frame.render_widget(line, area);
}

/// Fills a screen that has nothing to list with a short explanation.
fn draw_message(frame: &mut Frame, area: Rect, message: &str) {
    let lines = vec![Line::default(), Line::styled(format!("  {message}"), theme::DIM)];
    frame.render_widget(Paragraph::new(lines), area);
}

/// The last six characters of a Rex ID, which is how Rex abbreviates them.
fn short_id(id: &str) -> &str {
    id.get(id.len().saturating_sub(6)..).unwrap_or(id)
}

/// The path with the home directory written as `~`.
fn display_path(path: &Path) -> String {
    let home = std::env::var_os("HOME").filter(|home| !home.is_empty());
    match home.and_then(|home| path.strip_prefix(home).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".to_string(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}
