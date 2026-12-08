//! Drawing. This module reads the app's state and renders it, and decides
//! nothing else: what a key does lives in `app`, and what changed in `git`.

mod comment_summary;
mod composer;
mod picker;
mod review_status;
mod rows;
mod screen;
mod theme;

use std::path::Path;

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

pub use theme::Tints;

use crate::agent::Agent;
use crate::app::{App, Notice};
use crate::review::comment_count;

/// Key hints for the footer: the keys, then what they do.
type Hints = &'static [(&'static str, &'static str)];

/// Draws the pane. With `tints`, which a terminal that says what its
/// colors are has, rows have shades behind them.
pub fn draw(frame: &mut Frame, app: &mut App, tints: Option<&Tints>) {
    // A review by another agent has a row of its own under the header, for
    // as long as there is something to say about one.
    let review_status = review_status::of(app);
    // A comment that is being written has rows of its own above the key
    // hints, between two rules: at most a third of the pane.
    let area = frame.area();
    let writing = app.draft.as_ref().map(|draft| composer::height(draft, area.width, area.height / 3));
    let [header, top_rule, status, body, bottom_rule, composer, composer_rule, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Length(1),
        Constraint::Length(review_status.is_some() as u16),
        Constraint::Min(0),
        Constraint::Length(1),
        Constraint::Length(writing.unwrap_or(0)),
        Constraint::Length(writing.is_some() as u16),
        Constraint::Length(1),
    ])
    .areas(area);
    // While a review is awaited, the rules take the colour of the bar that
    // says so, and the three of them frame the page.
    let rule_style = if app.reviewing.is_some() { theme::SUGGESTION } else { theme::RULE };
    draw_rule(frame, top_rule, rule_style);
    match &app.draft {
        // The rules around a comment are in a comment's colour, and the
        // first says which line the comment is about.
        Some(draft) => {
            draw_titled_rule(frame, bottom_rule, &composer::title(draft), theme::COMMENT);
            draw_rule(frame, composer_rule, theme::COMMENT);
        }
        None => draw_rule(frame, bottom_rule, rule_style),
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
        rows::render(frame, body, &rows, cursor, screen.indent, &view.review, &view.suggestions, tints);
    }
    if view.focus.is_none() {
        comment_summary::render(frame, summary, &view.review);
    }
    if let Some((offered, selected)) = view.picker() {
        let author = view.agent.as_ref().and_then(|agent| agent.program());
        picker::render(frame, whole_body, &offered, selected, author, tints);
    }
    draw_header(frame, header, screen.title, view, tints);
    if let Some(review_status) = &review_status {
        review_status::render(frame, status, review_status, tints);
    }
    if let Some(draft) = &view.draft {
        composer::render(frame, composer, draft);
    }
    draw_footer(frame, footer, screen.hints, view.notice.as_ref());

    app.set_window(height, cursor.offset);
}

/// The screen's title on the left. On the right, a newer release if there
/// is one, how many comments are waiting to be sent, and the agent's pane.
fn draw_header(frame: &mut Frame, area: Rect, title: Line, app: &App, tints: Option<&Tints>) {
    let mut parts = Vec::new();
    if let Some(version) = &app.update {
        // The command to run, and the version it gets.
        parts.push(vec![theme::pill(format!("orbital update → {version}"), Color::Cyan, tints)]);
    }
    if !app.review.is_empty() {
        parts.push(vec![theme::pill(comment_count(app.review.len()), Color::Yellow, tints)]);
    }
    if let Some(agent) = &app.agent {
        parts.push(agent_label(agent));
    }
    // Two columns between the parts, and one after the last.
    let mut status = Vec::new();
    for part in parts {
        if !status.is_empty() {
            status.push(Span::raw("  "));
        }
        status.extend(part);
    }
    if !status.is_empty() {
        status.push(Span::raw(" "));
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

/// A rule with a few words set into its start, which say what is under it.
fn draw_titled_rule(frame: &mut Frame, area: Rect, title: &str, style: Style) {
    let rest = (area.width as usize).saturating_sub(title.chars().count() + 4);
    let rule = Line::from(vec![
        Span::styled("── ", style),
        Span::styled(title, style).bold(),
        Span::styled(format!(" {}", "─".repeat(rest)), style),
    ]);
    frame.render_widget(rule, area);
}

/// The agent's program and the end of its pane's ID, after a dot that is
/// lit while the pane can be sent to.
fn agent_label(agent: &Agent) -> Vec<Span<'static>> {
    let id = short_id(agent.block());
    if !agent.is_connected() {
        return vec![Span::styled(format!("○ agent {id} not connected"), theme::DIM)];
    }
    let program = agent.program().unwrap_or("agent").to_string();
    vec![
        Span::styled("● ", theme::ADDED),
        Span::raw(program),
        Span::styled(format!(" {id}"), theme::DIM),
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
