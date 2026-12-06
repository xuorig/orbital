//! Places: what a row shows, in terms that outlast the row. Rows come and
//! go as diffs open, comments are written and the files are read again. A
//! place is how the cursor finds its row afterwards.

use super::rows::{Draft, FileView, RowKind, ViewRow, anchor_of, file_at, quotes_in};
use crate::git::FileDiff;
use crate::review::{Anchor, Review, relocate, relocate_all};

/// What a row shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    pub path: String,
    pub kind: PlaceKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlaceKind {
    File,
    /// A hunk's header, by the hunk's position in the file's diff.
    Hunk(usize),
    /// A line, and its text.
    Line(Anchor, String),
    Comment(Anchor),
}

impl PlaceKind {
    /// The line a comment here is about: the line itself, or the line of
    /// the comment.
    pub fn anchor(&self) -> Option<Anchor> {
        match self {
            PlaceKind::Line(anchor, _) | PlaceKind::Comment(anchor) => Some(*anchor),
            PlaceKind::File | PlaceKind::Hunk(_) => None,
        }
    }
}

/// What the row at `index` shows.
pub fn place_at(rows: &[ViewRow], index: usize) -> Option<Place> {
    let row = rows.get(index)?;
    let kind = match &row.kind {
        RowKind::Gap | RowKind::File => PlaceKind::File,
        RowKind::Hunk { position, .. } => PlaceKind::Hunk(*position),
        RowKind::Line(line) => PlaceKind::Line(anchor_of(line)?, line.text.clone()),
        RowKind::Comment(comment) => PlaceKind::Comment(comment.anchor),
    };
    Some(Place { path: row.file.path().to_string(), kind })
}

/// The row that shows `place`. When no row does, the nearest thing stands
/// in: for a comment, its line. Failing that, the first row of the file,
/// such as its name when its diff is closed. And when the file isn't
/// listed any more, the first row of the file listed after it.
pub fn find_place(rows: &[ViewRow], place: &Place) -> Option<usize> {
    let find = |kind: &PlaceKind| {
        let shows = |row: &ViewRow| match (&row.kind, kind) {
            (RowKind::File, PlaceKind::File) => true,
            (RowKind::Hunk { position, .. }, PlaceKind::Hunk(other)) => position == other,
            (RowKind::Line(line), PlaceKind::Line(anchor, _)) => anchor_of(line) == Some(*anchor),
            (RowKind::Comment(comment), PlaceKind::Comment(anchor)) => comment.anchor == *anchor,
            _ => false,
        };
        rows.iter().position(|row| row.file.path() == place.path && shows(row))
    };
    let line_of_comment = || match place.kind {
        PlaceKind::Comment(anchor) => find(&PlaceKind::Line(anchor, String::new())),
        _ => None,
    };
    // Rows are in the order of their files' paths.
    let file_or_next = || {
        let mut rows = rows.iter();
        rows.position(|row| !matches!(row.kind, RowKind::Gap) && row.file.path() >= place.path.as_str())
    };
    find(&place.kind).or_else(line_of_comment).or_else(file_or_next)
}

/// A comment or draft that moved to another line of its file.
pub struct Move {
    pub path: String,
    pub from: Anchor,
    pub to: Anchor,
}

/// Where `place` is now that the files were read again: a line is followed
/// by its text, and a comment by where it moved.
pub fn follow(place: Place, files: &[FileView], moves: &[Move]) -> Place {
    let Place { path, kind } = place;
    let kind = match kind {
        PlaceKind::Line(anchor, text) => {
            let lines = file_at(files, &path).map(|file| lines_of(&file.diff));
            let found = relocate(anchor, &text, &lines.unwrap_or_default());
            PlaceKind::Line(found.unwrap_or(anchor), text)
        }
        PlaceKind::Comment(anchor) => {
            let moved = moves.iter().find(|moved| moved.path == path && moved.from == anchor);
            PlaceKind::Comment(moved.map_or(anchor, |moved| moved.to))
        }
        kind => kind,
    };
    Place { path, kind }
}

/// Moves the comments on `file`, and the draft if it is on that file, to
/// where their lines are now. Returns each move.
///
/// A comment stays where its line still has the text it quotes. One whose
/// line moved goes to the nearest line with that text. One whose text is
/// gone stays put.
pub fn reanchor(file: &FileView, review: &mut Review, draft: Option<&mut Draft>) -> Vec<Move> {
    let path = file.path();
    let quotes = quotes_in(path, review, draft.as_deref());
    if quotes.is_empty() {
        return Vec::new();
    }
    let found = relocate_all(&quotes, &lines_of(&file.diff));
    let moves = quotes.iter().zip(found).map(|((from, _), to)| (*from, to));
    let moves: Vec<(Anchor, Anchor)> = moves.filter(|(from, to)| from != to).collect();

    // A draft that edits a comment is on that comment's line, and goes
    // where it goes.
    review.move_comments(path, &moves);
    if let Some(draft) = draft.filter(|draft| draft.path == path)
        && let Some((_, to)) = moves.iter().find(|(from, _)| *from == draft.anchor)
    {
        draft.anchor = *to;
    }
    let moves = moves.into_iter();
    moves.map(|(from, to)| Move { path: path.to_string(), from, to }).collect()
}

/// The lines of a diff that a comment can be about, with their text.
fn lines_of(diff: &FileDiff) -> Vec<(Anchor, &str)> {
    diff.lines()
        .filter_map(|line| Some((anchor_of(line)?, line.text.as_str())))
        .collect()
}
