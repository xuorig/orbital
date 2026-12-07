//! Drawing. This module reads the app's state and renders it, and decides
//! nothing else: what a key does lives in `app`, and what changed in `git`.

mod comment_summary;
mod picker;
mod review_status;
mod rows;
mod screen;
mod theme;

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::agent::Agent;
use crate::app::{App, Notice};
use crate::review::comment_count;

/// Key hints for the footer: the keys, then what they do.
type Hints = &'static [(&'static str, &'static str)];

pub fn draw(frame: &mut Frame, app: &mut App) {
    // A review by another agent has a row of its own under the header, for
    // as long as there is something to say about one.
    let review_status = review_status::of(app);
    let [header, top_rule, status, body, bottom_rule, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(review_status.is_some() as u16),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    // While a review is awaited, the rules take the colour of the bar that
    // says so, and the three of them frame the page.
    let rule_style = if app.reviewing.is_some() { theme::SUGGESTION } else { theme::RULE };
    for rule in [top_rule, bottom_rule] {
        draw_rule(frame, rule, rule_style);
    }

    // How wide the screen is decides how many rows a suggestion takes.
    app.set_columns(body.width as usize);
    let view = &*app;
    let screen = screen::of(view);
    let rows = view.rows();

    // The main page shares the screen with a summary of the comments, which
    // sits right under the last file. What is drawn over the page has all
    // of the room between the rules.
    let whole_body = body;
    let (body, summary) = match view.focus {
        Some(_) => (body, Rect::default()),
        None => {
            let summary_height = comment_summary::height(&view.review, body.height);
            // A page with nothing on it still needs two rows, to say so.
            let wanted = rows.len().max(2);
            let page_height = wanted.min((body.height - summary_height) as usize);
            let [page, summary, _] = Layout::vertical([
                Constraint::Length(page_height as u16),
                Constraint::Length(summary_height),
                Constraint::Min(0),
            ])
            .areas(body);
            (page, summary)
        }
    };

    // How far to scroll depends on how tall the body is, which is only
    // known here.
    let height = body.height as usize;
    let mut cursor = view.cursor();
    cursor.fit(height, rows.len());

    if rows.is_empty() {
        draw_message(frame, body, &screen.empty_message);
    } else {
        rows::render(frame, body, &rows, cursor, screen.indent, &view.review, &view.suggestions);
    }
    if view.focus.is_none() {
        comment_summary::render(frame, summary, &view.review);
    }
    if let Some((reviewers, selected)) = view.picker() {
        let author = view.agent.as_ref().and_then(|agent| agent.program());
        picker::render(frame, whole_body, reviewers, selected, author);
    }
    draw_header(frame, header, screen.title, view);
    if let Some(review_status) = &review_status {
        review_status::render(frame, status, review_status);
    }
    draw_footer(frame, footer, screen.hints, view.notice.as_ref());

    app.set_window(height, cursor.offset);
}

/// The screen's title on the left. On the right, a newer release if there
/// is one, how many comments are waiting to be sent, and the agent's pane.
fn draw_header(frame: &mut Frame, area: Rect, title: Line, app: &App) {
    let mut status = Vec::new();
    if let Some(version) = &app.update {
        // The command to run, and the version it gets.
        status.push(Span::styled(format!("orbital update → {version}  "), theme::KEY));
    }
    if !app.review.is_empty() {
        let count = comment_count(app.review.len());
        status.push(Span::styled(format!("{count}  "), theme::COMMENT));
    }
    if let Some(agent) = &app.agent {
        status.extend(agent_label(agent));
    }
    let status = Line::from(status);

    // A title too long for the pane is cut, with room left before the status.
    let [left, _, right] = Layout::horizontal([
        Constraint::Min(0),
        Constraint::Length(2),
        Constraint::Length(status.width() as u16),
    ])
    .areas(area);
    frame.render_widget(title, left);
    frame.render_widget(status, right);
}

/// A thin line across the pane, which sets the page apart from the header
/// and the footer.
fn draw_rule(frame: &mut Frame, area: Rect, style: Style) {
    let rule = "─".repeat(area.width as usize);
    frame.render_widget(Line::styled(rule, style), area);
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
        None => Line::from(hint_spans(hints)),
    };
    frame.render_widget(line, area);
}

/// Key hints, each as its keys and then what they do.
fn hint_spans(hints: Hints) -> Vec<Span<'static>> {
    let spans = hints.iter().flat_map(|(keys, action)| {
        [
            Span::styled(format!(" {keys}"), theme::KEY),
            Span::styled(format!(" {action} "), theme::DIM),
        ]
    });
    spans.collect()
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
