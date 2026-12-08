//! Colors and marks shared by the screens. Text is in the terminal's own
//! named colors, so the pane follows the terminal's theme. Behind the text
//! are shades mixed from those same colors, when the terminal says what
//! they are.

use ratatui::style::{Color, Style};
use ratatui::text::Span;

use crate::git::{FileChange, FileDiff, Status};
use crate::terminal::{Colors, Rgb};

pub const DIM: Style = Style::new().fg(Color::DarkGray);
pub const KEY: Style = Style::new().fg(Color::Cyan);
pub const ERROR: Style = Style::new().fg(Color::Red);
pub const ADDED: Style = Style::new().fg(Color::Green);
pub const REMOVED: Style = Style::new().fg(Color::Red);
pub const HUNK: Style = Style::new().fg(Color::Cyan);
pub const COMMENT: Style = Style::new().fg(Color::Yellow);
pub const SUGGESTION: Style = Style::new().fg(Color::Magenta);
/// A bar across the pane, for while a review is awaited, on a terminal
/// that has no shade for one.
pub const WAITING: Style = Style::new().fg(Color::Black).bg(Color::Magenta);
pub const RULE: Style = Style::new().fg(Color::DarkGray);

/// How much of a color goes into the background to make each shade.
const LINE_SHARE: f32 = 0.18;
const HUNK_SHARE: f32 = 0.09;
const NOTE_SHARE: f32 = 0.13;
const WAITING_SHARE: f32 = 0.30;
const PILL_SHARE: f32 = 0.22;
const PANEL_SHARE: f32 = 0.05;
const SELECTED_SHARE: f32 = 0.10;

/// Backgrounds for rows, each the terminal's background with some of one
/// of its colors mixed in. They follow the terminal's theme as its named
/// colors do, light or dark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tints {
    colors: Colors,
    /// Behind an added line, and behind a removed one.
    pub added: Color,
    pub removed: Color,
    /// Behind a hunk's header.
    pub hunk: Color,
    /// Behind a comment, and behind a comment that a reviewer suggests.
    pub comment: Color,
    pub suggestion: Color,
    /// The bar that says a review is awaited.
    pub waiting: Color,
    /// Behind a box drawn over the page.
    pub panel: Color,
}

impl Tints {
    pub fn new(colors: Colors) -> Self {
        let shade = |color: Rgb, share: f32| shown(mix(colors.background, color, share));
        Self {
            colors,
            added: shade(colors.green, LINE_SHARE),
            removed: shade(colors.red, LINE_SHARE),
            hunk: shade(colors.cyan, HUNK_SHARE),
            comment: shade(colors.yellow, NOTE_SHARE),
            suggestion: shade(colors.magenta, NOTE_SHARE),
            waiting: shade(colors.magenta, WAITING_SHARE),
            panel: shade(colors.foreground, PANEL_SHARE),
        }
    }

    /// The background of the selected row, which is lighter on a dark
    /// theme and darker on a light one than `under`, the row's background
    /// when it isn't selected.
    pub fn selected(&self, under: Option<Color>) -> Color {
        let under = match under {
            Some(Color::Rgb(red, green, blue)) => Rgb(red, green, blue),
            _ => self.colors.background,
        };
        shown(mix(under, self.colors.foreground, SELECTED_SHARE))
    }

    /// The background of a pill whose text is in the named color `hue`.
    fn pill(&self, hue: Color) -> Color {
        let hue = match hue {
            Color::Red => self.colors.red,
            Color::Green => self.colors.green,
            Color::Yellow => self.colors.yellow,
            Color::Magenta => self.colors.magenta,
            Color::Cyan => self.colors.cyan,
            _ => self.colors.foreground,
        };
        shown(mix(self.colors.background, hue, PILL_SHARE))
    }
}

/// The color that is `share` of the way from one color to another.
fn mix(from: Rgb, to: Rgb, share: f32) -> Rgb {
    let part = |from: u8, to: u8| (from as f32 + (to as f32 - from as f32) * share).round() as u8;
    Rgb(part(from.0, to.0), part(from.1, to.1), part(from.2, to.2))
}

fn shown(Rgb(red, green, blue): Rgb) -> Color {
    Color::Rgb(red, green, blue)
}

/// A few words set apart from what is beside them: on a shade of their
/// own color where there are shades, and in that color alone otherwise.
pub fn pill(text: String, hue: Color, tints: Option<&Tints>) -> Span<'static> {
    match tints {
        Some(tints) => Span::styled(format!(" {text} "), Style::new().fg(hue).bg(tints.pill(hue))),
        None => Span::styled(text, Style::new().fg(hue)),
    }
}

/// The letter and color that stand for a file's status.
pub fn status(status: Status) -> Span<'static> {
    let (letter, color) = match status {
        Status::Added => ("A", Color::Green),
        Status::Modified => ("M", Color::Yellow),
        Status::Deleted => ("D", Color::Red),
        Status::Renamed => ("R", Color::Blue),
        Status::Untracked => ("?", Color::Green),
        Status::Conflicted => ("U", Color::Magenta),
    };
    Span::styled(letter, Style::new().fg(color))
}

/// The path a renamed file had before, with an arrow to lead to its new one.
pub fn renamed_from(change: &FileChange) -> Option<Span<'static>> {
    let old_path = change.old_path.as_ref()?;
    Some(Span::styled(format!("{old_path} → "), DIM))
}

/// How many lines a diff adds and removes, as `+3 -1`. A count of zero is
/// left out, so a new file shows only `+12`.
pub fn line_counts(diff: &FileDiff) -> Vec<Span<'static>> {
    let (added, removed) = diff.line_counts();
    let mut spans = Vec::new();
    let mut gap = "  ";
    if added > 0 {
        spans.push(Span::styled(format!("{gap}+{added}"), ADDED));
        gap = " ";
    }
    if removed > 0 {
        spans.push(Span::styled(format!("{gap}-{removed}"), REMOVED));
    }
    spans
}

/// The first column of a row: a bar on the selected row.
pub fn marker(selected: bool) -> Span<'static> {
    if selected {
        Span::styled("▌", KEY)
    } else {
        Span::raw(" ")
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// The colors of a dark theme.
    pub const DARK: Colors = Colors {
        background: Rgb(20, 20, 30),
        foreground: Rgb(220, 220, 210),
        red: Rgb(200, 100, 100),
        green: Rgb(100, 200, 100),
        yellow: Rgb(220, 200, 120),
        magenta: Rgb(180, 150, 240),
        cyan: Rgb(120, 200, 250),
    };

    #[test]
    fn a_shade_is_the_background_with_some_of_a_color_in_it() {
        assert_eq!(mix(Rgb(0, 0, 0), Rgb(200, 100, 50), 0.5), Rgb(100, 50, 25));
        assert_eq!(mix(Rgb(255, 255, 255), Rgb(55, 155, 255), 0.25), Rgb(205, 230, 255));

        let tints = Tints::new(DARK);
        // Mostly the background, pulled toward green and toward red.
        assert_eq!(tints.added, Color::Rgb(34, 52, 43));
        assert_eq!(tints.removed, Color::Rgb(52, 34, 43));
    }

    #[test]
    fn the_selected_row_stands_out_from_what_is_under_it() {
        let tints = Tints::new(DARK);
        // Lighter than the background on a dark theme, and lighter still
        // over a shade.
        assert_eq!(tints.selected(None), Color::Rgb(40, 40, 48));
        assert_eq!(tints.selected(Some(tints.added)), Color::Rgb(53, 69, 60));

        // Darker than the background on a light theme.
        let light = Tints::new(Colors { background: Rgb(250, 250, 250), foreground: Rgb(30, 30, 30), ..DARK });
        assert_eq!(light.selected(None), Color::Rgb(228, 228, 228));
    }

    #[test]
    fn a_pill_has_a_shade_only_where_there_are_shades() {
        let tints = Tints::new(DARK);
        let pill = pill("3 comments".to_string(), Color::Yellow, Some(&tints));
        assert_eq!(pill.content, " 3 comments ");
        assert_eq!(pill.style, Style::new().fg(Color::Yellow).bg(Color::Rgb(64, 60, 50)));

        let plain = super::pill("3 comments".to_string(), Color::Yellow, None);
        assert_eq!(plain.content, "3 comments");
        assert_eq!(plain.style, COMMENT);
    }
}
