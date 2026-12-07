//! The app's state and what each command does to it. Nothing here draws:
//! the `ui` module reads this state and renders it.

mod place;
mod rows;
#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::path::PathBuf;

use anyhow::Result;

use crate::agent::Agent;
use crate::cursor::Cursor;
use crate::git::{FileChange, FileDiff, Repo};
use crate::keys::{Command, Edit, Motion};
use crate::review::{Comment, Review, comment_count};
use crate::saved::{Saved, Store};

use place::{Place, PlaceKind, find_place, follow, place_at, reanchor};
use rows::{file_at, screen_rows};
pub use rows::{CommentRow, Draft, FileView, RowKind, ViewRow};

pub struct App {
    /// The directory orbital was started in.
    pub dir: PathBuf,
    /// The work tree that holds `dir`, when there is one.
    pub repo: Option<Repo>,
    /// What the changes are compared with.
    pub base: Base,
    /// The base in words, to follow "changes", such as "since main".
    pub base_label: String,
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
    /// The version of a release newer than this build, once one is known.
    pub update: Option<String>,
    pub should_quit: bool,
    /// The selected row of the screen, and how far the screen is scrolled.
    cursor: Cursor,
    /// What the last command asked to have confirmed by pressing its key
    /// again.
    confirming: Option<Confirm>,
    /// How many rows of the screen show the page, which sizes a half page.
    window_height: usize,
    /// The last commit when the repository was found, which is the base
    /// that keeps what the agent commits in view.
    start: Option<String>,
    /// The snapshot of the work tree when it was last reviewed: when the
    /// review was sent, or the changes were marked as reviewed.
    reviewed_tree: Option<String>,
    /// The snapshot that the files on screen were read from.
    shown_tree: Option<String>,
    /// Where the review is kept between runs.
    store: Option<Store>,
}

/// What the changes can be compared with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Base {
    /// The last commit when orbital started, so that the agent's commits
    /// stay in view.
    Start,
    /// The work tree when it was last reviewed, to show only what changed
    /// after.
    LastReview,
    /// Where the branch left the main branch.
    Branch,
    /// The last commit.
    LastCommit,
}

/// The bases in the order the `b` key goes through them.
const BASES: [Base; 4] = [Base::Start, Base::LastReview, Base::Branch, Base::LastCommit];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Confirm {
    Quit,
    DeleteAllComments,
}

/// The changes, read against a base.
struct Reading {
    /// The base they were read against, which differs from the one asked
    /// for when that one is no longer there.
    base: Base,
    label: String,
    /// The snapshot that was read.
    tree: String,
    changes: Vec<(FileChange, FileDiff)>,
    /// The files that haven't changed since they were last reviewed.
    reviewed: HashSet<String>,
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
            base: Base::Start,
            base_label: String::new(),
            files: Vec::new(),
            focus: None,
            draft: None,
            review: Review::default(),
            agent,
            notice: None,
            update: None,
            should_quit: false,
            cursor: Cursor::default(),
            confirming: None,
            window_height: 0,
            start: None,
            reviewed_tree: None,
            shown_tree: None,
            store: None,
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
        let confirming = self.confirming.take();
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Open => self.open_focus(),
            Command::Back => self.close_focus(),
            Command::Close if self.focus.is_some() => self.close_focus(),
            Command::Close => self.quit(confirming == Some(Confirm::Quit)),
            Command::Quit => self.should_quit = true,
            Command::ToggleFold => self.toggle_fold(),
            Command::NextFile => self.jump_file(1),
            Command::PreviousFile => self.jump_file(-1),
            Command::Refresh => self.reload(),
            Command::Comment => self.start_comment(),
            Command::DeleteComment => self.delete_comment(),
            Command::DeleteAllComments => {
                self.delete_all_comments(confirming == Some(Confirm::DeleteAllComments));
            }
            Command::Send => self.send_review(),
            Command::MarkReviewed => self.mark_reviewed(),
            Command::CycleBase => self.cycle_base(),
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
            self.open_repo();
        }
        let Some(repo) = &self.repo else {
            return;
        };
        match self.read(repo) {
            Ok(reading) => {
                self.base = reading.base;
                self.base_label = reading.label;
                self.shown_tree = Some(reading.tree);
                self.replace_files(reading.changes, &reading.reviewed);
            }
            Err(err) => self.error(err),
        }
    }

    /// Saves the review, if it changed since it was last saved.
    pub fn persist(&mut self) {
        let Some(store) = &mut self.store else {
            return;
        };
        let saved = Saved::new(&self.review, self.reviewed_tree.as_deref());
        if let Err(err) = store.write(&saved) {
            self.error(err);
        }
    }

    /// Takes up a repository that was just found: notes where it started,
    /// and restores the review saved there.
    fn open_repo(&mut self) {
        let Some(repo) = &self.repo else {
            return;
        };
        self.start = repo.head().ok();
        let opened = repo.git_path("orbital/review.json").and_then(Store::open);
        let (store, saved) = match opened {
            Ok(opened) => opened,
            Err(err) => return self.error(format!("{err:#}. The review won't be saved.")),
        };
        // A snapshot that git has since cleaned away can't be a base.
        let reviewed_tree = saved.reviewed_tree.as_ref().filter(|tree| repo.has_tree(tree));
        self.reviewed_tree = reviewed_tree.cloned();
        self.review = saved.review();
        self.store = Some(store);
        if !self.review.is_empty() {
            let count = comment_count(self.review.len());
            self.info(format!("Restored {count} from last time."));
        }
    }

    /// Reads the changes against the base. A base that is no longer there,
    /// such as a branch that was deleted, gives way to the start.
    fn read(&self, repo: &Repo) -> Result<Reading> {
        let now = repo.snapshot()?;
        let (base, (id, label)) = match self.resolve(repo, self.base)? {
            Some(found) => (self.base, found),
            None => (Base::Start, self.resolve(repo, Base::Start)?.unwrap_or_default()),
        };
        let changes = repo.changes(&id, &now)?;

        // Against the last review, everything listed changed after it. A
        // review whose snapshot git has cleaned away marks nothing.
        let changed = match &self.reviewed_tree {
            Some(reviewed) if base != Base::LastReview => repo.changed_paths(reviewed, &now).ok(),
            _ => None,
        };
        let reviewed = match changed {
            Some(changed) => {
                let paths = changes.iter().map(|(change, _)| &change.path);
                paths.filter(|path| !changed.contains(*path)).cloned().collect()
            }
            None => HashSet::new(),
        };
        Ok(Reading { base, label, tree: now.tree, changes, reviewed })
    }

    /// The tree or commit that `base` stands for, and how to say so. None
    /// when the base isn't there.
    fn resolve(&self, repo: &Repo, base: Base) -> Result<Option<(String, String)>> {
        Ok(match base {
            Base::Start => {
                let start = match &self.start {
                    Some(start) => start.clone(),
                    None => repo.head()?,
                };
                let label = format!("since start ({})", short_id(&start));
                Some((start, label))
            }
            Base::LastReview => {
                // Snapshots belong to no branch, so git may clean them away.
                let tree = self.reviewed_tree.clone().filter(|tree| repo.has_tree(tree));
                tree.map(|tree| (tree, "since your last review".to_string()))
            }
            Base::Branch => repo.branch_base().map(|(branch, id)| (id, format!("since {branch}"))),
            Base::LastCommit => Some((repo.head()?, "since the last commit".to_string())),
        })
    }

    pub fn error(&mut self, error: impl std::fmt::Display) {
        self.notice = Some(Notice::Error(format!("{error:#}")));
    }

    /// Takes a new reading of the changed files in place of the last one.
    /// What can carry over does: which diffs are open, and the comments,
    /// the comment being written and the cursor, which move with their
    /// lines.
    ///
    /// `reviewed` holds the files that haven't changed since they were last
    /// reviewed. One that has changed since decides again whether its diff
    /// is open.
    fn replace_files(&mut self, changes: Vec<(FileChange, FileDiff)>, reviewed: &HashSet<String>) {
        let place = self.selected_place();

        let mut old = std::mem::take(&mut self.files);
        let mut files: Vec<FileView> = changes
            .into_iter()
            .map(|(change, diff)| {
                let reviewed = reviewed.contains(&change.path);
                let before = file_at(&old, &change.path);
                let fold = before.filter(|file| reviewed || !file.reviewed).and_then(|file| file.fold);
                FileView { fold, reviewed, ..FileView::new(change, diff) }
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
        let upward = matches!(motion, Motion::Up | Motion::HalfPageUp);
        self.step_off_gap(upward);
    }

    /// Moves the cursor off a gap between files: up to the end of the diff
    /// above when `upward`, and otherwise down to the next file's name,
    /// which always follows a gap.
    fn step_off_gap(&mut self, upward: bool) {
        let rows = self.rows();
        if !rows.get(self.cursor.selected).is_some_and(|row| matches!(row.kind, RowKind::Gap)) {
            return;
        }
        let len = rows.len();
        self.cursor.move_by(if upward { -1 } else { 1 }, len);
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
        if let Some(place) = place {
            self.select_in_place(&place);
        }
        let shown = match self.set_reviewed() {
            true => " Showing what changes from here on; b shows the rest.",
            false => "",
        };
        // A failure to read the changes again is worth more than this.
        if self.notice.is_none() {
            self.info(format!("Sent {} to {agent}.{shown}", comment_count(count)));
        }
    }

    /// Takes the changes on screen as reviewed, without sending anything.
    fn mark_reviewed(&mut self) {
        if self.shown_tree.is_none() {
            return self.info("There are no changes to mark as reviewed.");
        }
        if self.set_reviewed() && self.notice.is_none() {
            self.info("Marked the changes as reviewed. Showing what changes from here on; b shows the rest.");
        }
    }

    /// Takes the snapshot on screen as the last one reviewed, and compares
    /// the changes with it from then on, so that only what is new shows.
    /// Returns whether there was a snapshot to take.
    fn set_reviewed(&mut self) -> bool {
        let Some(tree) = self.shown_tree.clone() else {
            return false;
        };
        self.reviewed_tree = Some(tree);
        self.base = Base::LastReview;
        self.reload();
        true
    }

    /// Compares the changes with the next base that is there and shows
    /// something else. Bases that are one commit count as one, and the
    /// first of them in [`BASES`] stands for the rest: before the agent
    /// commits, the start and the last commit are the same.
    fn cycle_base(&mut self) {
        let Some(repo) = &self.repo else {
            return self.info("This directory is not in a git repository.");
        };
        let mut distinct: Vec<(Base, String)> = Vec::new();
        for base in BASES {
            if let Ok(Some((id, _))) = self.resolve(repo, base)
                && !distinct.iter().any(|(_, other)| *other == id)
            {
                distinct.push((base, id));
            }
        }
        // The base on screen, or the one that stands for it.
        let current = self.resolve(repo, self.base).ok().flatten().map(|(id, _)| id);
        let at = distinct.iter().position(|(_, id)| Some(id) == current.as_ref());
        let next = match at {
            Some(at) => distinct.get((at + 1) % distinct.len()).filter(|_| distinct.len() > 1),
            None => distinct.first(),
        };
        let Some(&(next, _)) = next else {
            return self.info("Every other base shows the same changes as this one.");
        };
        self.base = next;
        self.reload();
        if self.notice.is_none() {
            self.info(format!("Showing the changes {}.", self.base_label));
        }
    }

    /// Quits, unless that loses comments: those that could not be saved.
    /// Then it asks first, and quits when `confirmed`.
    fn quit(&mut self, confirmed: bool) {
        self.persist();
        let saved = self.store.as_ref().is_some_and(|store| !store.failed);
        if self.review.is_empty() || saved || confirmed {
            self.should_quit = true;
            return;
        }
        self.confirming = Some(Confirm::Quit);
        let count = comment_count(self.review.len());
        self.info(format!("Quitting loses {count}, which could not be saved. Press q again to quit."));
    }

    /// Deletes every comment, once `confirmed`, and asks first otherwise.
    fn delete_all_comments(&mut self, confirmed: bool) {
        if self.review.is_empty() {
            return self.info("There are no comments to delete.");
        }
        let count = comment_count(self.review.len());
        if !confirmed {
            self.confirming = Some(Confirm::DeleteAllComments);
            return self.info(format!("Press X again to delete {count}."));
        }
        let place = self.selected_place();
        self.review.clear();
        if let Some(place) = place {
            self.select_in_place(&place);
        }
        self.info(format!("Deleted {count}."));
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
        self.step_off_gap(false);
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

/// The first seven characters of a git ID, which is how git abbreviates them.
fn short_id(id: &str) -> &str {
    id.get(..7).unwrap_or(id)
}
