//! The rows of a screen. The main page lists the changed files, each with
//! its diff under it when the diff is open. A file that has the screen to
//! itself shows only its diff. Either way, comments sit under the lines
//! they are about.

use crate::git::{DiffLine, FileChange, FileDiff, Hunk, LineKind};
use crate::review::{Anchor, Review, Side};

/// A diff with at most this many rows starts open on the main page.
const LARGEST_OPEN_DIFF: usize = 30;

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

/// The rows of the screen. With a file in `focus`, they are that file's
/// diff. Without one they are the main page: every file's name, and under
/// it the file's diff when it is open. A file with a comment being written
/// on it counts as open.
pub fn screen_rows<'a>(
    files: &'a [FileView],
    focus: Option<&str>,
    review: &'a Review,
    draft: Option<&'a Draft>,
) -> Vec<ViewRow<'a>> {
    let mut rows = Vec::new();
    if let Some(path) = focus {
        if let Some(file) = file_at(files, path) {
            push_diff_rows(&mut rows, file, review, draft);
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
            push_diff_rows(&mut rows, file, review, draft);
        }
    }
    rows
}

/// Adds the rows of one file's diff, with each comment under its line. The
/// draft takes the place of the comment it edits.
fn push_diff_rows<'a>(
    rows: &mut Vec<ViewRow<'a>>,
    file: &'a FileView,
    review: &'a Review,
    draft: Option<&'a Draft>,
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
    let has_its_line = |(anchor, quoted): &(Anchor, &str)| {
        let mut lines = file.diff.lines();
        lines.any(|line| anchor_of(line) == Some(*anchor) && line.text == *quoted)
    };
    let detached = quotes.iter().filter(|quote| !has_its_line(quote));
    rows.extend(detached.filter_map(|(anchor, _)| comment_row(*anchor, true)));

    for (position, hunk) in file.diff.hunks.iter().enumerate() {
        rows.push(ViewRow { file, kind: RowKind::Hunk { position, hunk } });
        for line in &hunk.lines {
            rows.push(ViewRow { file, kind: RowKind::Line(line) });
            let quote = anchor_of(line).map(|anchor| (anchor, line.text.as_str()));
            if let Some((anchor, _)) = quote.filter(|quote| quotes.contains(quote)) {
                rows.extend(comment_row(anchor, false));
            }
        }
    }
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
