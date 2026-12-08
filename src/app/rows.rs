//! The rows of a screen. The main page lists the changed files, each with
//! its diff under it when the diff is open. A file that has the screen to
//! itself shows only its diff. Either way, comments sit under the lines
//! they are about, and so do the comments a reviewing agent suggests.

use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::git::{DiffLine, FileChange, FileDiff, Hunk, LineKind};
use crate::review::{Anchor, Review, Side};

/// A diff with at most this many rows starts open on the main page.
const LARGEST_OPEN_DIFF: usize = 30;

/// How far a diff is indented under its file's name on the main page.
pub const NESTED_INDENT: usize = 4;

/// What a suggestion's first row starts with, to tell it from a comment.
pub const SUGGESTION_MARK: &str = "✦ ";

/// A suggestion's text is given at least this many columns, however narrow
/// the screen.
const NARROWEST_SUGGESTION: usize = 16;

/// How many columns come before the mark of a comment, after the row's
/// marker: the diff's indent, two line numbers of `number_width` digits,
/// the space after each, and the sign and its space.
pub fn comment_gutter(indent: usize, number_width: usize) -> usize {
    indent + 2 * number_width + 4
}

/// What is said before a comment or a suggestion that is shown above the
/// diff, because its line isn't in it. `state` is how the line isn't, such
/// as "no longer in the diff".
pub fn detached_label(anchor: Anchor, state: &str) -> String {
    let side = match anchor.side {
        Side::Old => "old line",
        Side::New => "line",
    };
    format!("{side} {}, {state}: ", anchor.line)
}

/// How a suggestion's line isn't in the diff. The reviewer may have named
/// a line that never was.
pub const SUGGESTION_DETACHED: &str = "not in the diff";

/// A changed file as the app shows it.
pub struct FileView {
    pub change: FileChange,
    pub diff: FileDiff,
    /// Whether the diff was opened or closed by hand on the main page.
    /// Until it is, the size of the diff decides, and a reviewed file's is
    /// closed.
    pub fold: Option<bool>,
    /// The file hasn't changed since it was last reviewed.
    pub reviewed: bool,
    /// How many digits the largest line number of the diff has.
    pub number_width: usize,
}

impl FileView {
    pub fn new(change: FileChange, diff: FileDiff) -> Self {
        let number_width = diff.last_line_number().to_string().len();
        Self { change, diff, fold: None, reviewed: false, number_width }
    }

    pub fn path(&self) -> &str {
        &self.change.path
    }

    /// Whether the main page shows the diff under the file's name.
    pub fn is_open(&self) -> bool {
        self.fold.unwrap_or(!self.reviewed && self.diff.row_count() <= LARGEST_OPEN_DIFF)
    }
}

/// The file at `path`, if it is one of the changed files.
pub fn file_at<'a>(files: &'a [FileView], path: &str) -> Option<&'a FileView> {
    files.iter().find(|file| file.path() == path)
}

/// A comment that is being written and isn't part of the review yet.
pub struct Draft {
    pub path: String,
    pub anchor: Anchor,
    /// The text of the line the comment is about.
    pub quoted: String,
    pub text: String,
    /// The draft began as the suggestion on its line, and takes that
    /// suggestion's place when it is saved.
    pub suggested: bool,
}

/// One row of a screen, and the file it belongs to.
pub struct ViewRow<'a> {
    pub file: &'a FileView,
    pub kind: RowKind<'a>,
}

pub enum RowKind<'a> {
    /// An empty row on the main page between an open diff and the next
    /// file, which belongs to that next file. The cursor passes over it.
    Gap,
    /// The file's name, on the main page.
    File,
    /// A hunk's header. `position` counts the hunks of the file's diff.
    Hunk { position: usize, hunk: &'a Hunk },
    Line(&'a DiffLine),
    Comment(CommentRow<'a>),
    Suggestion(SuggestionRow<'a>),
}

/// A comment, shown under the line it is about.
pub struct CommentRow<'a> {
    pub anchor: Anchor,
    pub text: &'a str,
    /// This is the draft, still being written.
    pub editing: bool,
    /// The comment's line is no longer in the diff, or no longer says what
    /// the comment quotes, so the comment is shown above the diff instead.
    pub detached: bool,
}

/// One row of a suggestion: a comment that a reviewing agent proposes,
/// shown under the line it is about. Unlike a comment, a suggestion is
/// there to be read, so one too long for a row takes as many as it needs.
///
/// A suggestion whose line isn't in the diff is shown above the diff, as
/// such a comment is. Its first row says which line it is about, and has
/// none of its text.
pub struct SuggestionRow<'a> {
    pub anchor: Anchor,
    /// The part of the suggestion's text that is on this row.
    pub text: &'a str,
    /// This is the first of the suggestion's rows.
    pub first: bool,
    /// As for a comment: the suggestion's line isn't in the diff.
    pub detached: bool,
}

/// The rows of the screen. With a file in `focus`, they are that file's
/// diff. Without one they are the main page: every file's name, and under
/// it the file's diff when it is open. A file with a comment being written
/// on it counts as open.
///
/// `columns` is how wide the screen is, which decides where a suggestion's
/// text goes on to another row. At 0, for a width that isn't known yet,
/// each suggestion has one row.
pub fn screen_rows<'a>(
    files: &'a [FileView],
    focus: Option<&str>,
    review: &'a Review,
    suggestions: &'a Review,
    draft: Option<&'a Draft>,
    columns: usize,
) -> Vec<ViewRow<'a>> {
    // How many columns a suggestion's text has in a diff set in by `indent`:
    // what the marker, the gutter and the mark leave.
    let room = |file: &FileView, indent: usize| match columns {
        0 => usize::MAX,
        columns => {
            let before = 1 + comment_gutter(indent, file.number_width) + SUGGESTION_MARK.width();
            columns.saturating_sub(before).max(NARROWEST_SUGGESTION)
        }
    };
    let mut rows = Vec::new();
    if let Some(path) = focus {
        if let Some(file) = file_at(files, path) {
            push_diff_rows(&mut rows, file, review, suggestions, draft, room(file, 0));
        }
        return rows;
    }
    for file in files {
        // An open diff ends with space before the next file's name.
        if rows.last().is_some_and(|row: &ViewRow| !matches!(row.kind, RowKind::File)) {
            rows.push(ViewRow { file, kind: RowKind::Gap });
        }
        rows.push(ViewRow { file, kind: RowKind::File });
        if file.is_open() || draft.is_some_and(|draft| draft.path == file.path()) {
            push_diff_rows(&mut rows, file, review, suggestions, draft, room(file, NESTED_INDENT));
        }
    }
    rows
}

/// Adds the rows of one file's diff, with each comment under its line, and
/// each suggestion under that. The draft takes the place of the comment it
/// edits, or of the suggestion it began as. `room` is how many columns a
/// suggestion's text has.
fn push_diff_rows<'a>(
    rows: &mut Vec<ViewRow<'a>>,
    file: &'a FileView,
    review: &'a Review,
    suggestions: &'a Review,
    draft: Option<&'a Draft>,
    room: usize,
) {
    let path = file.path();
    let draft = draft.filter(|draft| draft.path == path);
    let comment_row = |anchor: Anchor, detached: bool| {
        let (text, editing) = match draft.filter(|draft| draft.anchor == anchor) {
            Some(draft) => (draft.text.as_str(), true),
            None => (review.get(path, anchor)?.text.as_str(), false),
        };
        let kind = RowKind::Comment(CommentRow { anchor, text, editing, detached });
        Some(ViewRow { file, kind })
    };

    // A comment is shown under its line while that line still has the text
    // the comment quotes. The others come first, so that none is out of
    // sight.
    let quotes = quotes_in(path, review, draft);
    let has_its_line = |(anchor, quoted): &(Anchor, &str)| has_line(file, *anchor, quoted);
    let detached = quotes.iter().filter(|quote| !has_its_line(quote));
    rows.extend(detached.filter_map(|(anchor, _)| comment_row(*anchor, true)));

    // Suggestions are placed as comments are. One that the draft began as
    // is out of sight while the draft is written.
    let drafted = draft.filter(|draft| draft.suggested).map(|draft| draft.anchor);
    let suggested = suggestions.in_file(path).iter().filter(|suggestion| Some(suggestion.anchor) != drafted);
    let suggested: Vec<(Anchor, &str)> =
        suggested.map(|suggestion| (suggestion.anchor, suggestion.quoted.as_str())).collect();
    let suggestion_rows = |anchor: Anchor, detached: bool| {
        let parts = suggestions.get(path, anchor).map(|suggestion| wrap(&suggestion.text, room));
        // Which line a detached one is about takes a row of its own, so
        // that the text below has the full width.
        let label = detached.then_some("");
        label.into_iter().chain(parts.unwrap_or_default()).enumerate().map(move |(index, text)| {
            let kind = RowKind::Suggestion(SuggestionRow { anchor, text, first: index == 0, detached });
            ViewRow { file, kind }
        })
    };
    for (anchor, _) in suggested.iter().filter(|quote| !has_its_line(quote)) {
        rows.extend(suggestion_rows(*anchor, true));
    }

    for (position, hunk) in file.diff.hunks.iter().enumerate() {
        rows.push(ViewRow { file, kind: RowKind::Hunk { position, hunk } });
        for line in &hunk.lines {
            rows.push(ViewRow { file, kind: RowKind::Line(line) });
            let Some(quote) = anchor_of(line).map(|anchor| (anchor, line.text.as_str())) else {
                continue;
            };
            if quotes.contains(&quote) {
                rows.extend(comment_row(quote.0, false));
            }
            if suggested.contains(&quote) {
                rows.extend(suggestion_rows(quote.0, false));
            }
        }
    }
}

/// Whether the diff of `file` has the line at `anchor`, with the text
/// `quoted`. A comment or a suggestion about such a line is shown under it,
/// and any other above the diff.
pub fn has_line(file: &FileView, anchor: Anchor, quoted: &str) -> bool {
    file.diff.lines().any(|line| anchor_of(line) == Some(anchor) && line.text == quoted)
}

/// Breaks `text` into rows of at most `room` columns, between words where
/// it can. A word longer than a row is broken where the row ends. Columns
/// are counted as the terminal shows them, where a character may take two.
pub fn wrap(text: &str, room: usize) -> Vec<&str> {
    let room = room.max(1);
    let mut rows = Vec::new();
    let mut rest = text.trim();
    while rest.width() > room {
        // Where the first character that doesn't fit starts. The first of
        // a row is given its place even when it is wider than the row.
        let mut columns = 0;
        let mut past = rest.char_indices().skip_while(|(at, character)| {
            columns += character.width().unwrap_or(0);
            *at == 0 || columns <= room
        });
        let limit = past.next().map_or(rest.len(), |(at, _)| at);
        let fits_whole = rest[limit..].starts_with(char::is_whitespace);
        let last_space = rest[..limit].rfind(char::is_whitespace).filter(|_| !fits_whole);
        let end = last_space.unwrap_or(limit);
        rows.push(rest[..end].trim_end());
        rest = rest[end..].trim_start();
    }
    // Nothing is left over when the last character was wider than its row.
    if !rest.is_empty() || rows.is_empty() {
        rows.push(rest);
    }
    rows
}

/// The lines of the file at `path` that have a comment, each with the text
/// its comment quotes. The draft counts as a comment, unless it edits one,
/// and then comes last.
pub fn quotes_in<'a>(
    path: &str,
    review: &'a Review,
    draft: Option<&'a Draft>,
) -> Vec<(Anchor, &'a str)> {
    let comments = review.in_file(path).iter();
    let mut quotes: Vec<(Anchor, &str)> =
        comments.map(|comment| (comment.anchor, comment.quoted.as_str())).collect();
    if let Some(draft) = draft.filter(|draft| draft.path == path)
        && !quotes.iter().any(|(anchor, _)| *anchor == draft.anchor)
    {
        quotes.push((draft.anchor, &draft.quoted));
    }
    quotes
}

/// Where a comment on this line of a diff attaches. A removed line exists
/// only in the old file, so it is numbered there.
pub fn anchor_of(line: &DiffLine) -> Option<Anchor> {
    let (number, side) = match line.kind {
        LineKind::Removed => (line.old_line, Side::Old),
        LineKind::Added | LineKind::Context => (line.new_line, Side::New),
    };
    number.map(|line| Anchor { line, side })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_broken_between_words() {
        assert_eq!(wrap("one two three", 20), ["one two three"]);
        assert_eq!(wrap("one two three", 7), ["one two", "three"]);
        assert_eq!(wrap("one two three", 8), ["one two", "three"]);
        assert_eq!(wrap("one two three", 5), ["one", "two", "three"]);
        assert_eq!(wrap("  one   two  ", 3), ["one", "two"]);
    }

    #[test]
    fn a_word_longer_than_a_row_is_broken() {
        assert_eq!(wrap("a unbreakable", 5), ["a", "unbre", "akabl", "e"]);
        assert_eq!(wrap("éééé", 3), ["ééé", "é"]);
        // Even a row of no width makes progress.
        assert_eq!(wrap("ab", 0), ["a", "b"]);
        assert_eq!(wrap("", 5), [""]);
    }

    #[test]
    fn a_wide_character_counts_for_the_two_columns_it_takes() {
        // Six characters, and twelve columns.
        assert_eq!(wrap("日本語日本語", 6), ["日本語", "日本語"]);
        assert_eq!(wrap("日本語日本語", 5), ["日本", "語日", "本語"]);
        assert_eq!(wrap("ab 日本語", 6), ["ab", "日本語"]);
        // One that is wider than a row has a row to itself.
        assert_eq!(wrap("日本", 1), ["日", "本"]);
    }
}
