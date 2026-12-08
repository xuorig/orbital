//! The line under the header that says where a review by another agent
//! stands: what is being waited for and for how long, or how the review
//! ended and how many of its suggestions are left to deal with.
//!
//! While a review is awaited the line is a bar across the pane, with a
//! mark that turns, so that waiting doesn't look like nothing happening.

use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::Block;

use super::theme::{self, Tints};
use super::{Hints, hint_spans};
use crate::app::{App, Reviewed, Reviewing, SUGGESTION_MARK};
use crate::providers::Activity;
use crate::review::comment_count;

/// What the line says, and the keys that go with it.
#[derive(Debug, PartialEq, Eq)]
pub struct Status {
    text: String,
    state: State,
    hints: Hints,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// A review is awaited, and has been for this long.
    Waiting(Duration),
    Ended,
    /// The review failed, and the text says why.
    Failed,
}

/// The mark that turns while a review is awaited, one step at a time.
const TURNING: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// How long each step of the turning mark shows.
const STEP: Duration = Duration::from_millis(120);

/// The keys that deal with suggestions.
const SUGGESTION_HINTS: Hints = &[("n", "next"), ("a", "accept"), ("c", "edit"), ("x", "dismiss")];

/// The key for suggestions that have no row to press a key on.
const HIDDEN_HINTS: Hints = &[("X", "dismiss them")];

/// The keys while the agent's summary is awaited.
const SUMMARY_HINTS: Hints = &[("R", "review without waiting")];

/// What there is to say about a review, if anything.
pub fn of(app: &App) -> Option<Status> {
    let (left, hidden) = app.suggestion_counts();
    status(app.reviewing.as_ref(), app.last_review.as_ref(), left, hidden, Instant::now())
}

/// What there is to say at the time `now`. `left` suggestions are neither
/// accepted nor dismissed, and `hidden` more are on files that aren't
/// among the changes on screen. A review under way comes before how the
/// last one ended.
fn status(
    reviewing: Option<&Reviewing>,
    last: Option<&Reviewed>,
    left: usize,
    hidden: usize,
    now: Instant,
) -> Option<Status> {
    let waiting = |what: String, since: &Instant, hints: Hints| {
        let waited = now.saturating_duration_since(*since);
        Some(Status { text: format!("{what} · {}", elapsed(waited)), state: State::Waiting(waited), hints })
    };
    // The keys are for suggestions, so they show while some can be gone to.
    let hints = match (left, hidden) {
        (0, 0) => &[],
        (0, _) => HIDDEN_HINTS,
        _ => SUGGESTION_HINTS,
    };
    let not_shown = match hidden {
        0 => String::new(),
        hidden => format!(" · {hidden} on files not shown"),
    };
    let ended = |text: String| Some(Status { text: text + &not_shown, state: State::Ended, hints });
    match (reviewing, last) {
        (Some(Reviewing::Summary { agent, since }), _) => {
            waiting(format!("Waiting for {agent} to sum up its work"), since, SUMMARY_HINTS)
        }
        (Some(Reviewing::Reviewer { name, since, doing }), _) => {
            // What it is doing comes last, where a narrow pane cuts it
            // and not the time.
            let mut status = waiting(format!("{name} is reviewing the changes"), since, &[])?;
            if let Some(doing) = doing {
                status.text += &format!(" · {}", activity(doing));
            }
            Some(status)
        }
        (None, Some(Reviewed::Failed(why))) => {
            Some(Status { text: format!("The review failed: {why}. R tries again."), state: State::Failed, hints: &[] })
        }
        (None, Some(Reviewed::Suggested { reviewer, count, elsewhere })) => {
            let mut text = match (count, elsewhere) {
                (0, 0) => format!("{reviewer} found nothing to comment on"),
                (0, _) => format!("{reviewer} suggested nothing on these files"),
                (count, _) if left == 0 => format!("{reviewer} suggested {} · none left", comment_count(*count)),
                (count, _) => format!("{reviewer} suggested {} · {left} left", comment_count(*count)),
            };
            if *elsewhere > 0 {
                text += &format!(" · {elsewhere} more about files not among the changes");
            }
            ended(text)
        }
        // Suggestions that were saved, from a review in an earlier run.
        (None, None) if left + hidden > 0 => ended(format!("{} suggested by an earlier review", comment_count(left + hidden))),
        (None, None) => None,
    }
}

/// What the reviewer is doing, in a few words.
fn activity(doing: &Activity) -> String {
    match doing {
        Activity::Reading(path) => format!("reading {path}"),
        Activity::Searching(what) => format!("searching for {what}"),
        Activity::Running(command) => format!("running {command}"),
        Activity::Thinking => "thinking".to_string(),
        Activity::Answering => "writing up what it found".to_string(),
    }
}

/// A length of time as `42s` or `3m 05s`.
fn elapsed(time: Duration) -> String {
    let seconds = time.as_secs();
    match seconds / 60 {
        0 => format!("{seconds}s"),
        minutes => format!("{minutes}m {:02}s", seconds % 60),
    }
}

/// Draws the status on the left of its row, and its keys on the right. In
/// a row too narrow for both, the keys are what is cut. With `tints`, the
/// bar of a review that is awaited is a shade of the color it would be.
pub fn render(frame: &mut Frame, area: Rect, status: &Status, tints: Option<&Tints>) {
    let (text, hints) = match status.state {
        State::Waiting(waited) => {
            // The whole row is a bar. Without a shade for it, everything
            // on it is in one style.
            let bar = tints.map_or(theme::WAITING, |tints| Style::new().bg(tints.waiting));
            frame.render_widget(Block::new().style(bar), area);
            let turning = TURNING[(waited.as_millis() / STEP.as_millis()) as usize % TURNING.len()];
            let mark = match tints {
                Some(_) => Span::styled(format!(" {turning} "), theme::SUGGESTION),
                None => Span::raw(format!(" {turning} ")),
            };
            let keys = status.hints.iter().map(|(keys, action)| format!(" {keys} {action} "));
            (Line::from(vec![mark, Span::raw(status.text.as_str())]).bold(), Line::from(keys.collect::<String>()))
        }
        State::Ended | State::Failed => {
            let style = if status.state == State::Failed { theme::ERROR } else { Style::new() };
            let text = Line::from(vec![
                Span::styled(format!(" {SUGGESTION_MARK}"), theme::SUGGESTION).bold(),
                Span::styled(status.text.as_str(), style),
            ]);
            (text, Line::from(hint_spans(status.hints)))
        }
    };
    let both_fit = text.width() + 2 + hints.width() <= area.width as usize;
    let [left, _, right] = match both_fit {
        true => Layout::horizontal([Constraint::Min(0), Constraint::Length(2), Constraint::Length(hints.width() as u16)]),
        false => Layout::horizontal([Constraint::Length(text.width() as u16), Constraint::Length(1), Constraint::Min(0)]),
    }
    .areas(area);
    frame.render_widget(text, left);
    frame.render_widget(hints, right);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(reviewing: Option<&Reviewing>, last: Option<&Reviewed>, left: usize, hidden: usize) -> String {
        status(reviewing, last, left, hidden, Instant::now()).map(|status| status.text).unwrap_or_default()
    }

    #[test]
    fn says_what_a_review_under_way_waits_for_and_for_how_long() {
        let since = Instant::now();
        let later = |seconds| since + Duration::from_secs(seconds);

        let summary = Reviewing::Summary { agent: "claude".to_string(), since };
        let waiting = status(Some(&summary), None, 0, 0, later(12)).unwrap();
        assert_eq!(waiting.text, "Waiting for claude to sum up its work · 12s");
        assert_eq!(waiting.state, State::Waiting(Duration::from_secs(12)));
        assert_eq!(waiting.hints, SUMMARY_HINTS);

        let reviewer = |doing| Reviewing::Reviewer { name: "Antigravity", since, doing };
        let reviewing = reviewer(None);
        let waiting = status(Some(&reviewing), None, 0, 0, later(185)).unwrap();
        assert_eq!(waiting.text, "Antigravity is reviewing the changes · 3m 05s");

        // What the reviewer is doing follows, once it has said.
        let doing = |doing| status(Some(&reviewer(Some(doing))), None, 0, 0, later(7)).unwrap().text;
        let so_far = "Antigravity is reviewing the changes · 7s";
        assert_eq!(doing(Activity::Reading("src/app.rs".to_string())), format!("{so_far} · reading src/app.rs"));
        assert_eq!(doing(Activity::Searching("fn main".to_string())), format!("{so_far} · searching for fn main"));
        assert_eq!(doing(Activity::Running("rg -n main src".to_string())), format!("{so_far} · running rg -n main src"));
        assert_eq!(doing(Activity::Thinking), format!("{so_far} · thinking"));
        assert_eq!(doing(Activity::Answering), format!("{so_far} · writing up what it found"));

        // The review under way comes before how the last one ended.
        let failed = Reviewed::Failed("no answer".to_string());
        let waiting = status(Some(&reviewing), Some(&failed), 2, 0, later(0)).unwrap();
        assert_eq!(waiting.text, "Antigravity is reviewing the changes · 0s");
    }

    #[test]
    fn says_how_a_review_ended_and_what_is_left_of_it() {
        let now = Instant::now();
        let suggested = |count, elsewhere| Reviewed::Suggested { reviewer: "Antigravity", count, elsewhere };

        let some_left = status(None, Some(&suggested(5, 0)), 3, 0, now).unwrap();
        assert_eq!(some_left.text, "Antigravity suggested 5 comments · 3 left");
        assert_eq!(some_left.state, State::Ended);
        assert_eq!(some_left.hints, SUGGESTION_HINTS);
        let none_left = status(None, Some(&suggested(1, 0)), 0, 0, now).unwrap();
        assert_eq!(none_left.text, "Antigravity suggested 1 comment · none left");
        assert!(none_left.hints.is_empty());

        assert_eq!(text(None, Some(&suggested(0, 0)), 0, 0), "Antigravity found nothing to comment on");
        assert_eq!(
            text(None, Some(&suggested(0, 2)), 0, 0),
            "Antigravity suggested nothing on these files · 2 more about files not among the changes"
        );

        let failed = status(None, Some(&Reviewed::Failed("Antigravity printed nothing".to_string())), 0, 0, now).unwrap();
        assert_eq!(failed.text, "The review failed: Antigravity printed nothing. R tries again.");
        assert_eq!(failed.state, State::Failed);
    }

    #[test]
    fn suggestions_on_files_that_are_not_shown_are_told_apart() {
        let now = Instant::now();
        let suggested = Reviewed::Suggested { reviewer: "Antigravity", count: 5, elsewhere: 0 };

        // They aren't counted as left, since n can't go to them.
        let some_hidden = status(None, Some(&suggested), 1, 2, now).unwrap();
        assert_eq!(some_hidden.text, "Antigravity suggested 5 comments · 1 left · 2 on files not shown");
        assert_eq!(some_hidden.hints, SUGGESTION_HINTS);
        // With only those left, the one key that reaches them is shown.
        let all_hidden = status(None, Some(&suggested), 0, 2, now).unwrap();
        assert_eq!(all_hidden.text, "Antigravity suggested 5 comments · none left · 2 on files not shown");
        assert_eq!(all_hidden.hints, HIDDEN_HINTS);
        assert_eq!(text(None, None, 0, 2), "2 comments suggested by an earlier review · 2 on files not shown");
    }

    #[test]
    fn a_review_under_way_is_a_bar_across_the_pane_with_a_mark_that_turns() {
        use ratatui::Terminal;
        use ratatui::backend::TestBackend;
        use ratatui::style::Color;

        let since = Instant::now();
        let reviewing = Reviewing::Reviewer { name: "Antigravity", since, doing: None };
        let drawn = |waited: Duration, width: u16| {
            let status = status(Some(&reviewing), None, 0, 0, since + waited).unwrap();
            let mut terminal = Terminal::new(TestBackend::new(width, 1)).unwrap();
            terminal.draw(|frame| render(frame, frame.area(), &status, None)).unwrap();
            terminal.backend().buffer().clone()
        };
        let text = |buffer: &ratatui::buffer::Buffer| buffer.content.iter().map(|cell| cell.symbol()).collect::<String>();

        let bar = drawn(Duration::ZERO, 50);
        assert_eq!(text(&bar).trim_end(), " ⠋ Antigravity is reviewing the changes · 0s");
        // Every cell of the row is part of the bar, the empty ones too.
        assert!(bar.content.iter().all(|cell| cell.bg == Color::Magenta));
        // The mark moves on with each step, and comes around again.
        assert!(text(&drawn(STEP, 50)).starts_with(" ⠙ "));
        assert!(text(&drawn(STEP * TURNING.len() as u32, 50)).starts_with(" ⠋ "));

        // Where the terminal says its colors, the bar is a shade of
        // magenta, and the text on it is the terminal's own.
        let tints = Tints::new(crate::ui::theme::tests::DARK);
        let waiting = status(Some(&reviewing), None, 0, 0, since).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(50, 1)).unwrap();
        terminal.draw(|frame| render(frame, frame.area(), &waiting, Some(&tints))).unwrap();
        let shaded = terminal.backend().buffer();
        assert_eq!(text(shaded), text(&bar));
        assert!(shaded.content.iter().all(|cell| cell.bg == tints.waiting));
        assert_eq!((shaded[(1, 0)].fg, shaded[(3, 0)].fg), (Color::Magenta, Color::Reset));

        // How a review ended is no bar.
        let ended = status(None, Some(&Reviewed::Failed("no answer".to_string())), 0, 0, since).unwrap();
        let mut terminal = Terminal::new(TestBackend::new(50, 1)).unwrap();
        terminal.draw(|frame| render(frame, frame.area(), &ended, None)).unwrap();
        assert!(terminal.backend().buffer().content.iter().all(|cell| cell.bg == Color::Reset));
    }

    #[test]
    fn says_nothing_without_a_review_unless_suggestions_were_saved() {
        assert_eq!(status(None, None, 0, 0, Instant::now()), None);
        assert_eq!(text(None, None, 2, 0), "2 comments suggested by an earlier review");
    }
}
