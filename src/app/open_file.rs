//! The file whose diff is on screen: its diff, the comments shown in it,
//! and the comment being written.

use std::collections::HashSet;

use crate::cursor::Cursor;
use crate::git::{DiffLine, FileChange, FileDiff, Hunk, LineKind, Row};
use crate::review::{Anchor, Review, Side};

pub struct OpenFile {
    pub change: FileChange,
    pub diff: FileDiff,
    /// The selected row, counted in the rows that [`OpenFile::rows`] gives.
    pub cursor: Cursor,
    /// The comment being written, if one is.
    pub draft: Option<Draft>,
}

/// A comment that is being written and isn't part of the review yet.
pub struct Draft {
    pub anchor: Anchor,
    /// The text of the line the comment is about.
    pub quoted: String,
    pub text: String,
}

/// One row of the diff screen.
pub enum ViewRow<'a> {
    Hunk(&'a Hunk),
    Line(&'a DiffLine),
    Comment(CommentRow<'a>),
}

/// A comment, shown under the line it is about.
pub struct CommentRow<'a> {
    pub anchor: Anchor,
    pub text: &'a str,
    /// This is the draft, still being written.
    pub editing: bool,
    /// The comment's line is no longer in the diff, so the comment is shown
    /// above the diff instead.
    pub detached: bool,
}

impl OpenFile {
    pub fn new(change: FileChange, diff: FileDiff) -> Self {
        Self {
            change,
            diff,
            cursor: Cursor::default(),
            draft: None,
        }
    }

    /// The rows to show: the diff, with each comment under its line. The
    /// draft takes the place of the comment it edits.
    pub fn rows<'a>(&'a self, review: &'a Review) -> Vec<ViewRow<'a>> {
        let comments = review.in_file(&self.change.path);
        let comment_row = |anchor: Anchor, detached: bool| {
            let draft = self.draft.as_ref().filter(|draft| draft.anchor == anchor);
            let (text, editing) = match draft {
                Some(draft) => (draft.text.as_str(), true),
                None => {
                    let comment = comments.iter().find(|comment| comment.anchor == anchor)?;
                    (comment.text.as_str(), false)
                }
            };
            Some(ViewRow::Comment(CommentRow { anchor, text, editing, detached }))
        };

        let mut rows = Vec::with_capacity(self.diff.row_count() + comments.len() + 1);
        if !comments.is_empty() {
            let in_diff: HashSet<Anchor> = self
                .diff
                .rows()
                .filter_map(|row| match row {
                    Row::Line(line) => anchor_of(line),
                    Row::Hunk(_) => None,
                })
                .collect();
            let detached = comments.iter().filter(|comment| !in_diff.contains(&comment.anchor));
            rows.extend(detached.filter_map(|comment| comment_row(comment.anchor, true)));
        }
        for row in self.diff.rows() {
            match row {
                Row::Hunk(hunk) => rows.push(ViewRow::Hunk(hunk)),
                Row::Line(line) => {
                    rows.push(ViewRow::Line(line));
                    rows.extend(anchor_of(line).and_then(|anchor| comment_row(anchor, false)));
                }
            }
        }
        rows
    }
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
