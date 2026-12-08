//! What differs between the two screens apart from their rows: the title,
//! the key hints, and what the screen says when it has no rows.

use ratatui::style::Stylize;
use ratatui::text::{Line, Span};

use super::{Hints, display_path, theme};
use crate::app::{App, FileView, NESTED_INDENT};
use crate::git::Unshown;

/// The parts of a screen that depend on which screen it is.
pub struct Screen<'a> {
    pub title: Line<'a>,
    pub hints: Hints,
    /// What to say in place of the rows when there are none.
    pub empty_message: String,
    /// How far the rows of a diff are set in from the left.
    pub indent: usize,
}

const MAIN_HINTS: Hints = &[
    ("j/k", "move"),
    ("[/]", "file"),
    ("tab", "fold"),
    ("enter", "open"),
    ("c", "comment"),
    ("R", "review"),
    ("S", "send"),
    ("m", "reviewed"),
    ("b", "base"),
    ("q", "quit"),
];

const FILE_HINTS: Hints = &[
    ("j/k", "move"),
    ("[/]", "file"),
    ("c", "comment"),
    ("x", "delete comment"),
    ("R", "review"),
    ("S", "send"),
    ("q", "back"),
];

/// The hints while a reviewer is being picked, on either screen.
const PICKING_HINTS: Hints =
    &[("j/k", "move"), ("m", "model"), ("e", "effort"), ("enter", "review"), ("1-9", "pick"), ("esc", "cancel")];

/// The hints while the cursor is on a suggestion, on either screen.
const SUGGESTION_HINTS: Hints = &[
    ("a", "accept"),
    ("c", "accept and edit"),
    ("x", "dismiss"),
    ("n", "next"),
    ("j/k", "move"),
    ("S", "send"),
];

/// The hints while a comment is being written, on either screen.
const EDITING_HINTS: Hints = &[("enter", "save"), ("esc", "cancel")];

/// The screen the app is on: a file's own, or the main page.
pub fn of(app: &App) -> Screen<'_> {
    let screen = match app.focused_file() {
        Some(file) => Screen {
            title: file_title(file),
            hints: FILE_HINTS,
            empty_message: match file.diff.unshown {
                Some(Unshown::Binary) => "Binary file.",
                Some(Unshown::TooLarge) => "This file is too large to show.",
                None => "No changed lines.",
            }
            .to_string(),
            indent: 0,
        },
        None => Screen {
            title: main_title(app),
            hints: MAIN_HINTS,
            empty_message: match app.repo {
                Some(_) => format!("No changes {}.", app.base_label),
                None => "This directory is not in a git repository.".to_string(),
            },
            indent: NESTED_INDENT,
        },
    };
    if app.is_editing() {
        Screen { hints: EDITING_HINTS, ..screen }
    } else if app.is_picking() {
        Screen { hints: PICKING_HINTS, ..screen }
    } else if app.on_suggestion() {
        Screen { hints: SUGGESTION_HINTS, ..screen }
    } else {
        screen
    }
}

fn file_title(file: &FileView) -> Line<'_> {
    let mut spans = vec![
        Span::raw(" "),
        theme::status(file.change.status),
        Span::raw("  "),
    ];
    spans.extend(theme::renamed_from(&file.change));
    spans.push(Span::raw(file.path()).bold());
    spans.extend(theme::line_counts(&file.diff));
    Line::from(spans)
}

fn main_title(app: &App) -> Line<'static> {
    let Some(repo) = &app.repo else {
        return Line::from(vec![
            Span::raw(" No repository").bold(),
            Span::styled(format!("  {}", display_path(&app.dir)), theme::DIM),
        ]);
    };
    let count = match app.files.len() {
        0 => "No changed files".to_string(),
        1 => "1 changed file".to_string(),
        n => format!("{n} changed files"),
    };
    let mut spans = vec![
        Span::raw(format!(" {count}")).bold(),
        Span::raw(format!(" {}", app.base_label)),
    ];
    let reviewed = app.files.iter().filter(|file| file.reviewed).count();
    if reviewed > 0 {
        spans.push(Span::styled(format!("  ✓ {reviewed} reviewed"), theme::DIM));
    }
    spans.push(Span::styled(format!("  {}", display_path(repo.root())), theme::DIM));
    Line::from(spans)
}
