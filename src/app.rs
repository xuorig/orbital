//! The app's state and what each command does to it. Nothing here draws:
//! the `ui` module reads this state and renders it.

mod open_file;

use std::path::PathBuf;

use crate::agent::Agent;
use crate::cursor::Cursor;
use crate::git::{FileChange, Repo};
use crate::keys::{Command, Edit, Motion};
use crate::review::{Anchor, Comment, Review, comment_count};

pub use open_file::{CommentRow, Draft, OpenFile, ViewRow, anchor_of};

pub struct App {
    /// The directory orbital was started in.
    pub dir: PathBuf,
    /// The work tree that holds `dir`, when there is one.
    pub repo: Option<Repo>,
    pub changes: Vec<FileChange>,
    /// The selection in the file list.
    pub files: Cursor,
    /// The file whose diff is on screen. The file list shows when it's `None`.
    pub open: Option<OpenFile>,
    /// The comments written and not yet sent.
    pub review: Review,
    pub agent: Option<Agent>,
    /// What the last command has to say. The next command clears it.
    pub notice: Option<Notice>,
    pub should_quit: bool,
    /// The last command asked whether to quit and lose the unsent comments.
    confirming_quit: bool,
    /// How many rows the list or diff has on screen, which sizes a half page.
    body_height: usize,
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
            changes: Vec::new(),
            files: Cursor::default(),
            open: None,
            review: Review::default(),
            agent,
            notice: None,
            should_quit: false,
            confirming_quit: false,
            body_height: 0,
        };
        app.refresh();
        app
    }

    pub fn handle(&mut self, command: Command) {
        self.notice = None;
        let confirming_quit = std::mem::take(&mut self.confirming_quit);
        match command {
            Command::Move(motion) => self.move_cursor(motion),
            Command::Open if self.open.is_none() => self.open_diff(self.files.selected),
            Command::Open => {}
            Command::Back => self.open = None,
            Command::Close if self.open.is_some() => self.open = None,
            Command::Close if self.review.is_empty() || confirming_quit => self.should_quit = true,
            Command::Close => {
                self.confirming_quit = true;
                self.info(format!(
                    "Quitting loses {} not sent yet. Press q again to quit.",
                    comment_count(self.review.len())
                ));
            }
            Command::Quit => self.should_quit = true,
            Command::Refresh => self.refresh(),
            Command::Comment => self.start_comment(),
            Command::DeleteComment => self.delete_comment(),
            Command::Send => self.send_review(),
        }
    }

    /// Whether a comment is being written. Keys then go to [`App::edit`].
    pub fn is_editing(&self) -> bool {
        self.open.as_ref().is_some_and(|open| open.draft.is_some())
    }

    /// Changes the comment being written, or finishes it.
    pub fn edit(&mut self, edit: Edit) {
        let Some(open) = &mut self.open else {
            return;
        };
        let Some(draft) = &mut open.draft else {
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
            Edit::Cancel => {
                let anchor = draft.anchor;
                open.draft = None;
                self.leave_comment_row(anchor);
            }
            Edit::Submit => {
                let Some(Draft { anchor, quoted, text }) = open.draft.take() else {
                    return;
                };
                let path = &open.change.path;
                // Saving a comment with nothing in it removes the comment.
                match text.trim() {
                    "" => self.review.remove(path, anchor),
                    text => self.review.set(path, Comment { anchor, quoted, text: text.to_string() }),
                }
                self.leave_comment_row(anchor);
            }
        }
    }

    /// Runs between key presses, to keep the connection to Rex alive.
    pub fn tick(&mut self) {
        if let Some(agent) = &mut self.agent {
            agent.poll();
        }
    }

    /// Records how many rows the list or diff has on screen, and scrolls so
    /// that the selected row is one of them.
    pub fn set_body_height(&mut self, height: usize) {
        self.body_height = height;
        let len = self.row_count();
        let cursor = self.cursor();
        // The list may have become shorter than where the selection was.
        cursor.move_to(cursor.selected, len);
        cursor.fit(height, len);
    }

    /// Reads the changes again. The selection stays on the same file when
    /// that file is still changed, and an open diff is reloaded.
    pub fn refresh(&mut self) {
        self.notice = None;
        if self.repo.is_none() {
            self.repo = Repo::discover(&self.dir).ok();
        }
        let Some(repo) = &self.repo else {
            return;
        };

        let selected = self.changes.get(self.files.selected).map(|change| change.path.clone());
        match repo.changes() {
            Ok(changes) => self.changes = changes,
            Err(err) => return self.error(err),
        }
        let row = selected
            .and_then(|path| self.changes.iter().position(|change| change.path == path))
            .unwrap_or(self.files.selected);
        self.files.move_to(row, self.changes.len());

        // An open file that is no longer changed has no diff to show, so the
        // file list takes its place.
        if let Some(open) = self.open.take() {
            if let Some(index) = self.changes.iter().position(|c| c.path == open.change.path) {
                self.open_diff(index);
            }
            if let Some(reloaded) = &mut self.open {
                reloaded.cursor = open.cursor;
            }
        }
    }

    /// Loads the diff of the file at `index` in the list and shows it.
    fn open_diff(&mut self, index: usize) {
        let (Some(repo), Some(change)) = (&self.repo, self.changes.get(index)) else {
            return;
        };
        match repo.diff(change) {
            Ok(diff) => self.open = Some(OpenFile::new(change.clone(), diff)),
            Err(err) => self.error(err),
        }
    }

    fn move_cursor(&mut self, motion: Motion) {
        let half_page = (self.body_height / 2).max(1) as isize;
        let len = self.row_count();
        let cursor = self.cursor();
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
        let Some(open) = &mut self.open else {
            return self.info("Open a file to comment on one of its lines.");
        };
        let path = &open.change.path;
        let target = match open.rows(&self.review).get(open.cursor.selected) {
            Some(ViewRow::Line(line)) => anchor_of(line).map(|anchor| (anchor, line.text.clone())),
            Some(ViewRow::Comment(row)) => self
                .review
                .get(path, row.anchor)
                .map(|comment| (comment.anchor, comment.quoted.clone())),
            Some(ViewRow::Hunk(_)) | None => None,
        };
        let Some((anchor, quoted)) = target else {
            return self.info("Move to a line to comment on it.");
        };
        let text = self
            .review
            .get(path, anchor)
            .map(|comment| comment.text.clone())
            .unwrap_or_default();
        open.draft = Some(Draft { anchor, quoted, text });

        // Select the draft's row, so that it scrolls into view.
        let rows = open.rows(&self.review);
        let draft_row = rows
            .iter()
            .position(|row| matches!(row, ViewRow::Comment(comment) if comment.editing));
        let len = rows.len();
        if let Some(draft_row) = draft_row {
            open.cursor.move_to(draft_row, len);
        }
    }

    /// Removes the comment on the selected line.
    fn delete_comment(&mut self) {
        let Some(open) = &self.open else {
            return;
        };
        let path = &open.change.path;
        let (anchor, on_comment_row) = match open.rows(&self.review).get(open.cursor.selected) {
            Some(ViewRow::Line(line)) => (anchor_of(line), false),
            Some(ViewRow::Comment(row)) => (Some(row.anchor), true),
            Some(ViewRow::Hunk(_)) | None => (None, false),
        };
        let Some(anchor) = anchor.filter(|anchor| self.review.get(path, *anchor).is_some()) else {
            return self.info("There is no comment on this line.");
        };
        self.review.remove(path, anchor);
        if on_comment_row {
            self.leave_comment_row(anchor);
        }
    }

    /// Called with the cursor on the row of the comment at `anchor`, after
    /// that comment was saved, cancelled or removed. If its row is gone, the
    /// cursor steps back to the line the comment was about.
    fn leave_comment_row(&mut self, anchor: Anchor) {
        let Some(open) = &mut self.open else {
            return;
        };
        let rows = open.rows(&self.review);
        let still_there = matches!(
            rows.get(open.cursor.selected),
            Some(ViewRow::Comment(row)) if row.anchor == anchor
        );
        let len = rows.len();
        if !still_there {
            open.cursor.move_to(open.cursor.selected.saturating_sub(1), len);
        }
    }

    /// Sends the review to the agent as a message. The comments are done
    /// with once they have been sent.
    fn send_review(&mut self) {
        let count = self.review.len();
        if count == 0 {
            return self.info("There are no comments to send. Press c on a line to write one.");
        }
        let Some(agent) = &mut self.agent else {
            return self.error("There is no agent pane to send to: start orbital with --agent-block.");
        };
        if let Err(err) = agent.send(&self.review.to_prompt()) {
            return self.error(err);
        }
        let agent = agent.program().unwrap_or("the agent").to_string();
        self.review.clear();
        self.info(format!("Sent {} to {agent}.", comment_count(count)));
    }

    /// How many rows the current screen has.
    fn row_count(&self) -> usize {
        match &self.open {
            Some(open) => open.rows(&self.review).len(),
            None => self.changes.len(),
        }
    }

    /// The current screen's cursor.
    fn cursor(&mut self) -> &mut Cursor {
        match &mut self.open {
            Some(open) => &mut open.cursor,
            None => &mut self.files,
        }
    }

    fn info(&mut self, message: impl Into<String>) {
        self.notice = Some(Notice::Info(message.into()));
    }

    fn error(&mut self, error: impl std::fmt::Display) {
        self.notice = Some(Notice::Error(format!("{error:#}")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::{Status, parse_diff};
    use crate::review::Side;

    const DIFF: &str = "\
@@ -1,3 +1,3 @@
 first
-second
+SECOND
 third
";

    /// An app with one file's diff open, as if `enter` was pressed on it.
    fn app_with_open_diff() -> App {
        let mut app = App::new(PathBuf::from("/nonexistent/orbital-test"), None);
        let change = FileChange {
            path: "a.rs".to_string(),
            old_path: None,
            status: Status::Modified,
        };
        app.open = Some(OpenFile::new(change, parse_diff(DIFF)));
        app
    }

    fn type_text(app: &mut App, text: &str) {
        for character in text.chars() {
            app.edit(Edit::Insert(character));
        }
    }

    fn selected(app: &App) -> usize {
        app.open.as_ref().unwrap().cursor.selected
    }

    /// The kinds of the rows on screen: h for a hunk, l for a line, c for a
    /// comment and e for the comment being edited.
    fn row_kinds(app: &App) -> String {
        let rows = app.open.as_ref().unwrap().rows(&app.review);
        rows.iter()
            .map(|row| match row {
                ViewRow::Hunk(_) => 'h',
                ViewRow::Line(_) => 'l',
                ViewRow::Comment(comment) if comment.editing => 'e',
                ViewRow::Comment(_) => 'c',
            })
            .collect()
    }

    #[test]
    fn a_comment_is_saved_under_its_line() {
        let mut app = app_with_open_diff();
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        assert!(app.is_editing());
        assert_eq!(row_kinds(&app), "hllell");
        assert_eq!(selected(&app), 3);

        type_text(&mut app, "  Why?  ");
        app.edit(Edit::Submit);
        assert!(!app.is_editing());
        assert_eq!(row_kinds(&app), "hllcll");
        assert_eq!(selected(&app), 3);

        // The second row of the hunk is the removed line, old line 2.
        let anchor = Anchor { line: 2, side: Side::Old };
        let comment = app.review.get("a.rs", anchor).unwrap();
        assert_eq!((comment.text.as_str(), comment.quoted.as_str()), ("Why?", "second"));
    }

    #[test]
    fn cancelling_a_new_comment_returns_to_the_line() {
        let mut app = app_with_open_diff();
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        type_text(&mut app, "never mind");
        app.edit(Edit::Cancel);
        assert_eq!(row_kinds(&app), "hllll");
        assert_eq!(selected(&app), 1);
        assert!(app.review.is_empty());
    }

    #[test]
    fn a_comment_can_be_edited_and_emptied() {
        let mut app = app_with_open_diff();
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        type_text(&mut app, "one two");
        app.edit(Edit::Submit);

        // From the comment's own row, c edits it.
        app.handle(Command::Comment);
        app.edit(Edit::DeleteWord);
        type_text(&mut app, "three");
        app.edit(Edit::Submit);
        let anchor = Anchor { line: 1, side: Side::New };
        assert_eq!(app.review.get("a.rs", anchor).unwrap().text, "one three");

        // Saving it empty removes it, and the cursor returns to the line.
        app.handle(Command::Comment);
        app.edit(Edit::Clear);
        app.edit(Edit::Submit);
        assert!(app.review.is_empty());
        assert_eq!(selected(&app), 1);
    }

    #[test]
    fn x_deletes_from_the_line_or_from_the_comment() {
        let mut app = app_with_open_diff();
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        type_text(&mut app, "first");
        app.edit(Edit::Submit);
        assert_eq!(selected(&app), 2);
        app.handle(Command::DeleteComment);
        assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllll", 1));

        app.handle(Command::Comment);
        type_text(&mut app, "again");
        app.edit(Edit::Submit);
        app.handle(Command::Move(Motion::Up));
        app.handle(Command::DeleteComment);
        assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllll", 1));
        assert!(app.review.is_empty());
    }

    #[test]
    fn a_hunk_header_takes_no_comment() {
        let mut app = app_with_open_diff();
        app.handle(Command::Comment);
        assert!(!app.is_editing());
        assert!(matches!(app.notice, Some(Notice::Info(_))));
    }

    #[test]
    fn a_comment_whose_line_left_the_diff_is_shown_first() {
        let mut app = app_with_open_diff();
        let anchor = Anchor { line: 40, side: Side::New };
        app.review.set("a.rs", Comment { anchor, quoted: String::new(), text: "stale".into() });
        assert_eq!(row_kinds(&app), "chllll");

        let rows = app.open.as_ref().unwrap().rows(&app.review);
        assert!(matches!(&rows[0], ViewRow::Comment(row) if row.detached));
    }

    #[test]
    fn quitting_with_unsent_comments_asks_first() {
        let mut app = app_with_open_diff();
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        type_text(&mut app, "keep me");
        app.edit(Edit::Submit);

        app.handle(Command::Close);
        assert!(app.open.is_none() && !app.should_quit);
        app.handle(Command::Close);
        assert!(!app.should_quit);
        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Close);
        assert!(!app.should_quit);
        app.handle(Command::Close);
        assert!(app.should_quit);
    }

    #[test]
    fn sending_needs_comments_and_an_agent() {
        let mut app = app_with_open_diff();
        app.handle(Command::Send);
        assert!(matches!(app.notice, Some(Notice::Info(_))));

        app.handle(Command::Move(Motion::Down));
        app.handle(Command::Comment);
        type_text(&mut app, "hello");
        app.edit(Edit::Submit);
        app.handle(Command::Send);
        assert!(matches!(app.notice, Some(Notice::Error(_))));
        assert_eq!(app.review.len(), 1);
    }
}
