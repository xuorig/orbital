//! The app's state and what each command does to it. Nothing here draws:
//! the `ui` module reads this state and renders it.

mod place;
mod rows;
#[cfg(test)]
mod tests;

use std::path::PathBuf;

use crate::agent::Agent;
use crate::cursor::Cursor;
use crate::git::{FileChange, FileDiff, Repo};
use crate::keys::{Command, Edit, Motion};
use crate::review::{Comment, Review, comment_count};

use place::{Place, PlaceKind, find_place, follow, place_at, reanchor};
use rows::{file_at, screen_rows};
pub use rows::{CommentRow, Draft, FileView, RowKind, ViewRow};

pub struct App {
    /// The directory orbital was started in.
    pub dir: PathBuf,
    /// The work tree that holds `dir`, when there is one.
    pub repo: Option<Repo>,
    /// The changed files, sorted by path.
    pub files: Vec<FileView>,
    /// The file that has the screen to itself. The main page, which lists
    /// every file, shows when it's `None`.
    pub focus: Option<Focus>,
    /// The comment being written, if one is.
    pub draft: Option<Draft>,
    /// The comments written and not yet sent.
    pub review: Review,
    pub agent: Option<Agent>,
    /// What the last command has to say. The next command clears it.
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The selected row of the screen, and how far the screen is scrolled.
    cursor: Cursor,
    /// The last command asked whether to quit and lose the unsent comments.
    confirming_quit: bool,
    /// How many rows of the screen show the page, which sizes a half page.
    window_height: usize,
}

/// A file that has the screen to itself.
pub struct Focus {
    pub path: String,
    /// How far the main page was scrolled when the file took the screen,
    /// so that leaving the file finds the page as it was.
    page_offset: usize,
}

pub enum Notice {
    Info(String),
    Error(String),
}

impl App {
    pub fn new(dir: PathBuf, agent: Option<Agent>) -> Self {
        let mut app = Self {
            dir,
            repo: None,
            files: Vec::new(),
            focus: None,
            draft: None,
            review: Review::default(),
            agent,
            notice: None,
            should_quit: false,
            cursor: Cursor::default(),
            confirming_quit: false,
            window_height: 0,
        };
        app.reload();
        app
    }

    /// The rows of the screen: one file's diff when a file has the screen
    /// to itself, and otherwise every file, with the diffs that are open.
    pub fn rows(&self) -> Vec<ViewRow<'_>> {
        let focus = self.focus.as_ref().map(|focus| focus.path.as_str());
        screen_rows(&self.files, focus, &self.review, self.draft.as_ref())
    }

    pub fn cursor(&self) -> Cursor {
        self.cursor
    }

    /// The file that has the screen to itself, if one does.
    pub fn focused_file(&self) -> Option<&FileView> {
        file_at(&self.files, &self.focus.as_ref()?.path)
    }

    pub fn handle(&mut self, command: Command) {
        self.notice = None;
        let confirming_quit = std::mem::take(&mut self.confirming_quit);
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Open => self.open_focus(),
            Command::Back => self.close_focus(),
            Command::Close if self.focus.is_some() => self.close_focus(),
            Command::Close if self.review.is_empty() || confirming_quit => self.should_quit = true,
            Command::Close => {
                self.confirming_quit = true;
                self.info(format!(
                    "Quitting loses {} not sent yet. Press q again to quit.",
                    comment_count(self.review.len())
                ));
            }
            Command::Quit => self.should_quit = true,
            Command::ToggleFold => self.toggle_fold(),
            Command::NextFile => self.jump_file(1),
            Command::PreviousFile => self.jump_file(-1),
            Command::Refresh => self.reload(),
            Command::Comment => self.start_comment(),
            Command::DeleteComment => self.delete_comment(),
            Command::Send => self.send_review(),
        }
    }

    /// Whether a comment is being written. Keys then go to [`App::edit`].
    pub fn is_editing(&self) -> bool {
        self.draft.is_some()
    }

    /// Changes the comment being written, or finishes it.
    pub fn edit(&mut self, edit: Edit) {
        let Some(draft) = &mut self.draft else {
            return;
        };
        match edit {
            Edit::Insert(character) => draft.text.push(character),
            Edit::Backspace => {
                draft.text.pop();
            }
            Edit::DeleteWord => {
                let before_word = draft
                    .text
                    .trim_end()
                    .trim_end_matches(|character: char| !character.is_whitespace())
                    .len();
                draft.text.truncate(before_word);
            }
            Edit::Clear => draft.text.clear(),
            Edit::Submit => self.finish_comment(true),
            Edit::Cancel => self.finish_comment(false),
        }
    }

    /// Runs between key presses, to keep the connection to Rex alive.
    pub fn tick(&mut self) {
        if let Some(agent) = &mut self.agent {
            agent.poll();
        }
    }

    /// Records what the screen was drawn with: how many of its rows show
    /// the page, and how far the page is scrolled to keep the selected row
    /// among them.
    pub fn set_window(&mut self, height: usize, offset: usize) {
        self.window_height = height;
        self.cursor.offset = offset;
    }

    /// Reads the changed files and their diffs again. Any notice stays in
    /// place unless the reading fails.
    pub fn reload(&mut self) {
        if self.repo.is_none() {
            self.repo = Repo::discover(&self.dir).ok();
        }
        let Some(repo) = &self.repo else {
            return;
        };
        match repo.changes() {
            Ok(changes) => self.replace_files(changes),
            Err(err) => self.error(err),
        }
    }

    pub fn error(&mut self, error: impl std::fmt::Display) {
        self.notice = Some(Notice::Error(format!("{error:#}")));
    }

    /// Takes a new reading of the changed files in place of the last one.
    /// What can carry over does: which diffs are open, and the comments,
    /// the comment being written and the cursor, which move with their
    /// lines.
    fn replace_files(&mut self, changes: Vec<(FileChange, FileDiff)>) {
        let place = self.selected_place();

        let mut old = std::mem::take(&mut self.files);
        let mut files: Vec<FileView> = changes
            .into_iter()
            .map(|(change, diff)| {
                let fold = file_at(&old, &change.path).and_then(|file| file.fold);
                FileView { fold, ..FileView::new(change, diff) }
            })
            .collect();
        // A file that is no longer changed stays as it was while a comment
        // is being written on it, so that the words have somewhere to be.
        if let Some(draft) = &self.draft
            && file_at(&files, &draft.path).is_none()
            && let Some(index) = old.iter().position(|file| file.path() == draft.path)
        {
            files.push(old.swap_remove(index));
            files.sort_by(|a, b| a.path().cmp(b.path()));
        }
        self.files = files;

        let mut moves = Vec::new();
        for file in &self.files {
            moves.extend(reanchor(file, &mut self.review, self.draft.as_mut()));
        }

        // A file that has the screen but is no longer changed has no diff
        // to show, so the main page takes its place.
        if let Some(focus) = &self.focus
            && self.focused_file().is_none()
        {
            let message = format!("{} has no changes any more.", focus.path);
            self.focus = None;
            self.info(message);
        }

        if let Some(place) = place {
            self.select_in_place(&follow(place, &self.files, &moves));
        }
    }

    /// Gives the screen to the file the cursor is on, with the cursor on
    /// the same line there when the main page showed the file's diff.
    fn open_focus(&mut self) {
        if self.focus.is_some() {
            return;
        }
        let Some(place) = self.selected_place() else {
            return;
        };
        let path = place.path.clone();
        self.focus = Some(Focus { path, page_offset: self.cursor.offset });
        self.select_in_place(&place);
    }

    /// Returns to the main page, with the cursor on the line it was on, or
    /// on the file's name when the main page doesn't show the file's diff.
    fn close_focus(&mut self) {
        if self.focus.is_none() {
            return;
        }
        let place = self.selected_place();
        let Some(Focus { path, page_offset }) = self.focus.take() else {
            return;
        };
        self.cursor.offset = page_offset;
        self.select(&place.unwrap_or(Place { path, kind: PlaceKind::File }));
    }

    /// Opens or closes the diff under the file the cursor is on.
    fn toggle_fold(&mut self) {
        if self.focus.is_some() {
            return;
        }
        let Some(Place { path, .. }) = self.selected_place() else {
            return;
        };
        let Some(file) = self.files.iter_mut().find(|file| file.path() == path) else {
            return;
        };
        file.fold = Some(!file.is_open());
        self.select(&Place { path, kind: PlaceKind::File });
    }

    /// Moves to the next file, or with -1 to the one before. On the main
    /// page the cursor goes to the file's name. A file that has the screen
    /// hands it to its neighbor.
    fn jump_file(&mut self, direction: isize) {
        let (current, on_name) = match &self.focus {
            Some(focus) => (Some(focus.path.clone()), false),
            None => {
                let place = self.selected_place();
                let on_name = place.as_ref().is_some_and(|place| place.kind == PlaceKind::File);
                (place.map(|place| place.path), on_name)
            }
        };
        let index = current.and_then(|path| self.files.iter().position(|file| file.path() == path));
        let Some(index) = index else {
            return;
        };
        // Going back from inside a diff on the main page stops at the name
        // of that diff's file before it moves on to the file above.
        let target = match direction {
            -1 if self.focus.is_none() && !on_name => Some(index),
            direction => index.checked_add_signed(direction),
        };
        let Some(file) = target.and_then(|target| self.files.get(target)) else {
            return;
        };
        let path = file.path().to_string();
        match &mut self.focus {
            Some(focus) => {
                focus.path = path;
                self.cursor = Cursor::default();
            }
            None => self.select(&Place { path, kind: PlaceKind::File }),
        }
    }

    fn move_cursor(&mut self, motion: Motion) {
        let half_page = (self.window_height / 2).max(1) as isize;
        let len = self.rows().len();
        let cursor = &mut self.cursor;
        match motion {
            Motion::Down => cursor.move_by(1, len),
            Motion::Up => cursor.move_by(-1, len),
            Motion::HalfPageDown => cursor.move_by(half_page, len),
            Motion::HalfPageUp => cursor.move_by(-half_page, len),
            Motion::Top => cursor.move_to(0, len),
            Motion::Bottom => cursor.move_to(usize::MAX, len),
        }
    }

    /// Starts a comment on the selected line, or opens the one already
    /// there for editing.
    fn start_comment(&mut self) {
        let line = self.selected_place().and_then(|place| Some((place.kind.anchor()?, place)));
        let Some((anchor, Place { path, kind })) = line else {
            return self.info("Move to a line of a diff to comment on it.");
        };
        let existing = self.review.get(&path, anchor);
        let text = existing.map(|comment| comment.text.clone()).unwrap_or_default();
        // A comment written from a line quotes the line as it is now.
        let quoted = match kind {
            PlaceKind::Line(_, text) => text,
            _ => existing.map(|comment| comment.quoted.clone()).unwrap_or_default(),
        };
        let draft_row = Place { path: path.clone(), kind: PlaceKind::Comment(anchor) };
        self.draft = Some(Draft { path, anchor, quoted, text });
        self.select(&draft_row);
    }

    /// Stops writing the comment, and keeps what was written if `save`.
    /// The cursor stays on the comment, or returns to its line when there
    /// is no comment to be on.
    fn finish_comment(&mut self, save: bool) {
        let Some(Draft { path, anchor, quoted, text }) = self.draft.take() else {
            return;
        };
        if save {
            // Saving a comment with nothing in it removes the comment.
            match text.trim() {
                "" => self.review.remove(&path, anchor),
                text => {
                    let comment = Comment { anchor, quoted, text: text.to_string() };
                    self.review.set(&path, comment);
                }
            }
        }
        self.select(&Place { path, kind: PlaceKind::Comment(anchor) });
    }

    /// Removes the comment on the selected line.
    fn delete_comment(&mut self) {
        let commented = self.selected_place().and_then(|place| {
            let anchor = place.kind.anchor()?;
            self.review.get(&place.path, anchor)?;
            Some((anchor, place))
        });
        let Some((anchor, place)) = commented else {
            return self.info("There is no comment on this line.");
        };
        self.review.remove(&place.path, anchor);
        self.select(&place);
    }

    /// Sends the review to the agent as a message. The comments are done
    /// with once they have been sent.
    fn send_review(&mut self) {
        let count = self.review.len();
        if count == 0 {
            return self.info("There are no comments to send. Press c on a line to write one.");
        }
        let place = self.selected_place();
        let Some(agent) = &mut self.agent else {
            return self.error("There is no agent pane to send to: start orbital with --agent-block.");
        };
        if let Err(err) = agent.send(&self.review.to_prompt()) {
            return self.error(err);
        }
        let agent = agent.program().unwrap_or("the agent").to_string();
        self.review.clear();
        self.info(format!("Sent {} to {agent}.", comment_count(count)));
        if let Some(place) = place {
            self.select_in_place(&place);
        }
    }

    /// What the selected row shows.
    fn selected_place(&self) -> Option<Place> {
        place_at(&self.rows(), self.cursor.selected)
    }

    /// Moves the cursor to the row that shows `place`, or to what stands in
    /// for it. The screen then scrolls only as far as it must to show that
    /// row.
    fn select(&mut self, place: &Place) {
        let rows = self.rows();
        let row = find_place(&rows, place).unwrap_or(self.cursor.selected);
        let len = rows.len();
        self.cursor.move_to(row, len);
    }

    /// Moves the cursor to the row that shows `place`, and scrolls so that
    /// the row is as far down the screen as the cursor was. This is for
    /// when rows above the cursor may have come or gone, which would
    /// otherwise make the row jump.
    fn select_in_place(&mut self, place: &Place) {
        let screen_row = self.cursor.selected.saturating_sub(self.cursor.offset);
        self.select(place);
        self.cursor.offset = self.cursor.selected.saturating_sub(screen_row);
    }

    fn info(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice::Info(message.into()));
    }
}
