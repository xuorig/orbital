//! The app's state and what each command does to it. Nothing here draws:
//! the `ui` module reads this state and renders it.

mod place;
mod rows;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use crate::agent::Agent;
use crate::config::{self, Config};
use crate::cursor::Cursor;
use crate::git::{FileChange, FileDiff, Repo};
use crate::keys::{Command, Edit, Motion, Pick};
use crate::providers::{Activity, Model, ModelChoice, Reviewer};
use crate::review::{Anchor, Comment, Review, comment_count, location};
use crate::reviewer::{self, Outcome, RepoInstructions, Request};
use crate::saved::{Saved, Store};
use crate::summary;

use place::{Place, PlaceKind, add_suggestion, find_place, follow, place_at, place_suggestions, reanchor, suggestion_for};
use rows::{anchor_of, file_at, screen_rows};
pub use rows::{
    CommentRow, Draft, FileView, NESTED_INDENT, RowKind, SUGGESTION_DETACHED, SUGGESTION_MARK, SuggestionRow,
    ViewRow, comment_gutter, detached_label, wrap,
};

/// How often the agent's pane is asked which directory it is working in.
const ASK_DIR_EVERY: Duration = Duration::from_secs(1);

/// How long it is left alone after it couldn't say.
const ASK_DIR_AGAIN_AFTER: Duration = Duration::from_secs(10);

pub struct App {
    /// The directory whose changes are shown: the one orbital was started
    /// in, and then wherever the agent goes to work.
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
    /// The comments that a reviewing agent suggests. They are no part of
    /// the review until they are accepted.
    pub suggestions: Review,
    /// The review by another agent that is under way, if one is.
    pub reviewing: Option<Reviewing>,
    /// How the last review by another agent ended. The screen says so
    /// until the review is sent or another one starts.
    pub last_review: Option<Reviewed>,
    /// The installed agents that can review. Finding them takes a moment,
    /// so they aren't known right from the start.
    reviewers: Option<Vec<Reviewer>>,
    /// The models that each of them can review with, by its program, once
    /// its program has said. Asking takes longer than finding them does.
    models: HashMap<&'static str, Vec<Model>>,
    /// The model that each reviewer reviews with and the effort it puts
    /// in, by its program, where one was picked in this repository. One
    /// that wasn't reviews as the user's settings say.
    choices: BTreeMap<String, ModelChoice>,
    /// The files whose changes the reviewer of the review under way was
    /// given.
    review_paths: HashSet<String>,
    /// The files with suggestions that are still as the reviewer wrote
    /// them: their files weren't among the changes when the review ended,
    /// so there was no diff to find their lines in.
    unplaced: HashSet<String>,
    /// The reviewer that is selected, while one is being picked.
    picking: Option<usize>,
    /// The reviewer of the review that is under way.
    reviewer: Option<Reviewer>,
    /// The program of the reviewer that was picked last, which is the one
    /// offered first the next time.
    last_reviewer: Option<String>,
    pub agent: Option<Agent>,
    /// The directory the agent was last found working in.
    agent_dir: Option<PathBuf>,
    /// When the agent's pane is next asked for its directory.
    ask_dir_at: Instant,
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
    /// How many columns the screen has, which is where a suggestion's text
    /// goes on to another row. 0 until the screen is drawn.
    columns: usize,
    /// What a reviewer is to be given, once a review is to start. The main
    /// loop takes it, and runs the review on a thread of its own.
    review_request: Option<Request>,
    /// Where the agent leaves the summary of its work that a review asks
    /// it for.
    summary_path: Option<PathBuf>,
    /// The last commit when the repository was found, which is the base
    /// that keeps what the agent commits in view.
    start: Option<String>,
    /// The start of each work tree that was shown, by its root, so that
    /// one the agent comes back to still has the start it had.
    starts: HashMap<PathBuf, String>,
    /// The snapshot of the work tree when it was last reviewed: when the
    /// review was sent, or the changes were marked as reviewed.
    reviewed_tree: Option<String>,
    /// The snapshot that the files on screen were read from.
    shown_tree: Option<String>,
    /// Where the review is kept between runs.
    store: Option<Store>,
    /// The user's settings.
    config: Config,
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

/// How far a review by another agent has got, and since when.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewing {
    /// The agent was asked to sum up its work, for the reviewer to know
    /// what the changes are for, and hasn't answered yet. `agent` is what
    /// to call it.
    Summary { agent: String, since: Instant },
    /// The reviewer, which has this name, is at work. What it is doing is
    /// known once it has said.
    Reviewer { name: &'static str, since: Instant, doing: Option<Activity> },
}

/// How a review by another agent ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reviewed {
    /// The reviewer suggested `count` comments. It had `elsewhere` more
    /// things to say, about files that aren't among the changes.
    Suggested { reviewer: &'static str, count: usize, elsewhere: usize },
    /// Why it failed.
    Failed(String),
}

/// A reviewer that can be picked, and what it would review with.
pub struct Offered<'a> {
    pub reviewer: &'a Reviewer,
    /// The name of the model that was picked for it. None when the model
    /// is left to the agent.
    pub model: Option<&'a str>,
    /// The effort that was picked for it, likewise.
    pub effort: Option<&'a str>,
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
    pub fn new(dir: PathBuf, agent: Option<Agent>, config: Config) -> Self {
        let mut app = Self {
            dir,
            repo: None,
            base: Base::Start,
            base_label: String::new(),
            files: Vec::new(),
            focus: None,
            draft: None,
            review: Review::default(),
            suggestions: Review::default(),
            reviewing: None,
            last_review: None,
            review_paths: HashSet::new(),
            unplaced: HashSet::new(),
            reviewers: None,
            models: HashMap::new(),
            choices: BTreeMap::new(),
            picking: None,
            reviewer: None,
            last_reviewer: None,
            agent,
            agent_dir: None,
            ask_dir_at: Instant::now(),
            notice: None,
            update: None,
            should_quit: false,
            cursor: Cursor::default(),
            confirming: None,
            window_height: 0,
            columns: 0,
            review_request: None,
            summary_path: None,
            start: None,
            starts: HashMap::new(),
            reviewed_tree: None,
            shown_tree: None,
            store: None,
            config,
        };
        app.reload();
        app
    }

    /// The rows of the screen: one file's diff when a file has the screen
    /// to itself, and otherwise every file, with the diffs that are open.
    pub fn rows(&self) -> Vec<ViewRow<'_>> {
        let focus = self.focus.as_ref().map(|focus| focus.path.as_str());
        screen_rows(&self.files, focus, &self.review, &self.suggestions, self.draft.as_ref(), self.columns)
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
            Command::Review => self.request_review(),
            Command::Accept => self.accept_suggestion(),
            Command::NextSuggestion => self.next_suggestion(),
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

    /// Runs between key presses, to keep the connection to Rex alive, to
    /// go where the agent has gone, and to take the agent's summary once
    /// it is there.
    pub fn tick(&mut self) {
        if let Some(agent) = &mut self.agent {
            agent.poll();
            let now = Instant::now();
            if now >= self.ask_dir_at {
                let dir = agent.dir();
                self.ask_dir_at = now + if dir.is_some() { ASK_DIR_EVERY } else { ASK_DIR_AGAIN_AFTER };
                if let Some(dir) = dir {
                    self.follow(dir);
                }
            }
        }
        if matches!(self.reviewing, Some(Reviewing::Summary { .. }))
            && let Some(summary) = self.summary_path.as_deref().and_then(summary::take)
        {
            self.start_reviewer(Some(summary));
        }
    }

    /// Goes where the agent went. `dir` is the directory the agent is
    /// working in now. When that is in another work tree than the one on
    /// screen, as it is once the agent has entered a git worktree or left
    /// one, the changes of that work tree are shown instead. The review of
    /// the one that is left is saved there, for when the agent is back.
    pub fn follow(&mut self, dir: PathBuf) {
        if self.agent_dir.as_ref() == Some(&dir) {
            return;
        }
        // A comment being written and a review under way are about the
        // work tree on screen, which stays until they are done.
        if self.draft.is_some() || self.picking.is_some() || self.reviewing.is_some() {
            return;
        }
        // An agent that is in no repository has nothing to show, so what
        // it last worked on stays.
        let found = Repo::discover(&dir).ok();
        let shown = self.repo.as_ref().map(|repo| repo.root());
        let Some(repo) = found.filter(|found| Some(found.root()) != shown) else {
            self.agent_dir = Some(dir);
            return;
        };
        // A work tree that the agent made is usually inside the one it left.
        let inside = shown.and_then(|shown| repo.root().strip_prefix(shown).ok());
        let to = inside.unwrap_or(repo.root()).display().to_string();
        // Comments that can't be saved would be lost by leaving, so the
        // work tree stays until they are sent or deleted.
        self.persist();
        let saved = self.store.as_ref().is_some_and(|store| !store.failed);
        let kept = self.review.len();
        if kept > 0 && !saved {
            return;
        }

        self.close_repo();
        self.agent_dir = Some(dir.clone());
        self.dir = dir;
        self.repo = Some(repo);
        self.open_repo();
        self.reload();

        // What went wrong with reading the changes is worth more than this.
        if matches!(self.notice, Some(Notice::Error(_))) {
            return;
        }
        let agent = self.agent.as_ref().and_then(|agent| agent.program()).unwrap_or("the agent");
        let mut message = format!("Following {agent} to {to}.");
        if kept > 0 {
            message += &format!(" {} saved for when it is back.", comment_count(kept));
        }
        if !self.review.is_empty() {
            message += &format!(" Restored {} from last time.", comment_count(self.review.len()));
        }
        self.info(message);
    }

    /// Records how wide the screen is. The cursor stays on what it was on,
    /// though suggestions may now take more rows, or fewer.
    pub fn set_columns(&mut self, columns: usize) {
        if columns == self.columns {
            return;
        }
        let place = self.selected_place();
        self.columns = columns;
        if let Some(place) = place {
            self.select_in_place(&place);
        }
    }

    /// How many suggestions are on files among the changes on screen, and
    /// how many are not. The second kind have no row, so they can't be
    /// gone to, accepted or dismissed until their files are shown again.
    pub fn suggestion_counts(&self) -> (usize, usize) {
        let shown = self.suggestions.iter().filter(|(path, _)| file_at(&self.files, path).is_some()).count();
        (shown, self.suggestions.len() - shown)
    }

    /// Whether the cursor is on a suggestion.
    pub fn on_suggestion(&self) -> bool {
        matches!(self.selected_place(), Some(Place { kind: PlaceKind::Suggestion(_), .. }))
    }

    /// What a reviewer is to be given, when a review is to start. It is
    /// handed over once.
    pub fn take_review_request(&mut self) -> Option<Request> {
        self.review_request.take()
    }

    /// Notes what the reviewer went on to do.
    pub fn reviewer_doing(&mut self, activity: Activity) {
        if let Some(Reviewing::Reviewer { doing, .. }) = &mut self.reviewing {
            *doing = Some(activity);
        }
    }

    /// Takes the installed agents that can review, once they are found.
    pub fn set_reviewers(&mut self, reviewers: Vec<Reviewer>) {
        self.reviewers = Some(reviewers);
    }

    /// Takes the models that the reviewer with this program can review
    /// with, once its program has said. None when it couldn't say.
    pub fn set_models(&mut self, program: &'static str, models: Vec<Model>) {
        self.models.insert(program, models);
    }

    /// Whether a reviewer is being picked. Keys then go to [`App::pick`].
    pub fn is_picking(&self) -> bool {
        self.reviewers.is_some() && self.picking.is_some()
    }

    /// The reviewers to pick from, each with what it would review with,
    /// and the one selected, while one is being picked.
    pub fn picker(&self) -> Option<(Vec<Offered<'_>>, usize)> {
        let (reviewers, selected) = (self.reviewers.as_deref()?, self.picking?);
        let offered = reviewers.iter().map(|reviewer| {
            let picked = self.choice(reviewer.program);
            let id = picked.and_then(|picked| picked.model.as_deref());
            let models = self.models.get(reviewer.program).map(Vec::as_slice).unwrap_or_default();
            // A model that the reviewer doesn't list is named by what its
            // program takes it by.
            let name = models.iter().find(|model| Some(model.id.as_str()) == id).map(|model| model.name.as_str());
            Offered { reviewer, model: name.or(id), effort: picked.and_then(|picked| picked.effort.as_deref()) }
        });
        Some((offered.collect(), selected))
    }

    /// Changes which reviewer is selected or what it reviews with, or
    /// settles on one and starts the review, or gives up picking.
    pub fn pick(&mut self, pick: Pick) {
        let (Some(reviewers), Some(selected)) = (&self.reviewers, self.picking) else {
            return;
        };
        self.notice = None;
        let count = reviewers.len();
        match pick {
            Pick::Up => self.picking = Some(selected.saturating_sub(1)),
            Pick::Down => self.picking = Some((selected + 1).min(count.saturating_sub(1))),
            Pick::Cancel => self.picking = None,
            Pick::Choose => self.begin_review(selected),
            // The reviewers are numbered from 1.
            Pick::Number(number) if (1..=count).contains(&number) => self.begin_review(number - 1),
            Pick::Number(_) => {}
            Pick::NextModel => self.turn_model(selected, false),
            Pick::PreviousModel => self.turn_model(selected, true),
            Pick::NextEffort => self.turn_effort(selected, false),
            Pick::PreviousEffort => self.turn_effort(selected, true),
        }
    }

    /// Has the reviewer at `index` review with the next of its models, or
    /// with `back` the one before.
    fn turn_model(&mut self, index: usize, back: bool) {
        let Some(reviewer) = self.reviewers.as_ref().and_then(|reviewers| reviewers.get(index)) else {
            return;
        };
        let name = reviewer.name;
        match self.models.get(reviewer.program).map(Vec::is_empty) {
            None => self.info(format!("Still asking {name} which models it has. Press m again in a moment.")),
            Some(true) => self.info(format!("{name} didn't say which models it has, so it reviews with its own.")),
            Some(false) => self.turn(index, |choice, models| choice.turn_model(models, back)),
        }
    }

    /// Has the reviewer at `index` put in the next effort that its model
    /// can be run at, or with `back` the one before.
    fn turn_effort(&mut self, index: usize, back: bool) {
        let Some(reviewer) = self.reviewers.as_ref().and_then(|reviewers| reviewers.get(index)) else {
            return;
        };
        let (name, program) = (reviewer.name, reviewer.program);
        let before = self.choice(program).cloned();
        self.turn(index, |choice, models| choice.turn_effort(models, back));
        // There was no other effort to go to.
        if self.choice(program) == before.as_ref() {
            match self.models.contains_key(program) {
                true => self.info(format!("{name} has no effort to pick apart from its model.")),
                false => self.info(format!("Still asking {name} which models it has. Press e again in a moment.")),
            }
        }
    }

    /// Changes what the reviewer at `index` reviews with as `turn` does,
    /// given the models it has.
    fn turn(&mut self, index: usize, turn: impl FnOnce(&mut ModelChoice, &[Model])) {
        let Some(reviewer) = self.reviewers.as_ref().and_then(|reviewers| reviewers.get(index)) else {
            return;
        };
        let program = reviewer.program;
        let models = self.models.get(program).map(Vec::as_slice).unwrap_or_default();
        let settled = self.config.models.get(program).cloned().unwrap_or_default();
        let mut choice = self.choices.remove(program).unwrap_or_else(|| settled.clone());
        turn(&mut choice, models);
        // One that is what the user's settings say anyway, or that leaves
        // both to the agent when they say nothing, is no choice to keep.
        if choice != settled {
            self.choices.insert(program.to_string(), choice);
        }
    }

    /// What the reviewer with this program reviews with: what was picked
    /// for it in this repository, or else what the user's settings say.
    /// None when both leave it to the agent.
    fn choice(&self, program: &str) -> Option<&ModelChoice> {
        self.choices.get(program).or_else(|| self.config.models.get(program))
    }

    /// Takes in a review that has finished: its findings become the
    /// suggestions, in place of any from the review before, and the cursor
    /// goes to the first of them. A review that failed leaves the
    /// suggestions as they were.
    pub fn reviewed(&mut self, outcome: Result<Outcome>) {
        self.reviewing = None;
        let Outcome { reviewer, findings } = match outcome {
            Ok(outcome) => outcome,
            Err(err) => return self.last_review = Some(Reviewed::Failed(format!("{err:#}"))),
        };
        let place = self.selected_place();
        self.suggestions.clear();
        self.unplaced.clear();
        // A comment being written that began as a suggestion goes on as a
        // comment of its own: the suggestion is gone, and one that this
        // review makes on the same line is another.
        if let Some(draft) = &mut self.draft {
            draft.suggested = false;
        }
        let root = self.repo.as_ref().map(|repo| repo.root().to_path_buf());
        // Findings about files that weren't among the changes have no
        // line to be shown under.
        let mut elsewhere = 0;
        for mut finding in findings {
            // A reviewer may write a path from the root of the file system.
            let from_root = root.as_ref().and_then(|root| std::path::Path::new(&finding.path).strip_prefix(root).ok());
            if let Some(path) = from_root.and_then(|path| path.to_str()) {
                finding.path = path.to_string();
            }
            let path = finding.path.trim_start_matches("./").to_string();
            let suggestion = match file_at(&self.files, &path) {
                Some(file) => suggestion_for(file, finding),
                // The file was among the changes the reviewer was given,
                // and has left the screen since: after S, m or b, say. The
                // finding is kept for when the file shows again.
                None if self.review_paths.contains(&path) => {
                    self.unplaced.insert(path.clone());
                    Comment { anchor: finding.anchor, quoted: finding.quoted, text: finding.text, from_review: true }
                }
                None => {
                    elsewhere += 1;
                    continue;
                }
            };
            add_suggestion(&mut self.suggestions, &path, suggestion);
        }
        self.last_review = Some(Reviewed::Suggested { reviewer, count: self.suggestions.len(), elsewhere });

        // The suggestions are what the review was asked for, so the first
        // one is where the cursor goes: in the file that has the screen if
        // it has any. A comment being written keeps the cursor.
        let order = self.suggestions_in_order();
        let focused = self.focus.as_ref().map(|focus| focus.path.as_str());
        let in_focus = order.iter().find(|(path, ..)| Some(*path) == focused);
        let first = in_focus.or(order.first()).map(|(path, anchor, _)| (path.to_string(), *anchor));
        match first {
            Some((path, anchor)) if self.draft.is_none() => self.show_suggestion(path, anchor),
            _ => {
                if let Some(place) = place {
                    self.select_in_place(&place);
                }
            }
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
        let mut saved = Saved::new(&self.review, &self.suggestions, self.reviewed_tree.as_deref());
        saved.reviewer = self.last_reviewer.clone();
        saved.models = self.choices.clone();
        if let Err(err) = store.write(&saved) {
            self.error(err);
        }
    }

    /// Lets go of the work tree on screen, and of everything that is about
    /// it: its changes, its review and where the cursor was. What is kept
    /// between runs must have been saved first.
    fn close_repo(&mut self) {
        self.repo = None;
        self.store = None;
        self.base = Base::Start;
        self.base_label.clear();
        self.files.clear();
        self.focus = None;
        self.review.clear();
        self.suggestions.clear();
        self.unplaced.clear();
        self.review_paths.clear();
        self.last_review = None;
        self.last_reviewer = None;
        self.choices.clear();
        self.cursor = Cursor::default();
        self.confirming = None;
        self.summary_path = None;
        self.start = None;
        self.reviewed_tree = None;
        self.shown_tree = None;
    }

    /// Takes up a repository that was just found: notes where it started,
    /// and restores the review saved there.
    fn open_repo(&mut self) {
        let Some(repo) = &self.repo else {
            return;
        };
        // A work tree that was shown before starts where it did then.
        let root = repo.root();
        if !self.starts.contains_key(root)
            && let Ok(head) = repo.head()
        {
            self.starts.insert(root.to_path_buf(), head);
        }
        self.start = self.starts.get(root).cloned();
        self.summary_path = summary::path(repo).ok();
        let opened = repo.git_path("orbital/review.json").and_then(Store::open);
        let (store, saved) = match opened {
            Ok(opened) => opened,
            Err(err) => return self.error(format!("{err:#}. The review won't be saved.")),
        };
        // A snapshot that git has since cleaned away can't be a base.
        let reviewed_tree = saved.reviewed_tree.as_ref().filter(|tree| repo.has_tree(tree));
        self.reviewed_tree = reviewed_tree.cloned();
        self.review = saved.review();
        self.suggestions = saved.suggestions();
        self.last_reviewer = saved.reviewer;
        // The file is one that anything can write, and what it names goes
        // into the command that runs a reviewer.
        self.choices = saved.models.into_iter().filter(|(_, choice)| choice.is_plain()).collect();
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
    /// the suggestions, the comment being written and the cursor, which
    /// move with their lines.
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

        let (mut moves, mut suggestion_moves) = (Vec::new(), Vec::new());
        for file in &self.files {
            moves.extend(reanchor(file, &mut self.review, self.draft.as_mut()));
            // Suggestions that were made while the file wasn't on screen
            // have their lines found now that it is.
            if self.unplaced.remove(file.path()) {
                place_suggestions(file, &mut self.suggestions);
            }
            suggestion_moves.extend(reanchor(file, &mut self.suggestions, None));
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
            self.select_in_place(&follow(place, &self.files, &moves, &suggestion_moves));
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
    /// there for editing. On a suggestion, the comment starts as what is
    /// suggested, after any comment the line has.
    fn start_comment(&mut self) {
        let line = self.selected_place().and_then(|place| Some((place.kind.anchor()?, place)));
        let Some((anchor, Place { path, kind })) = line else {
            return self.info("Move to a line of a diff to comment on it.");
        };
        let existing = self.review.get(&path, anchor);
        let suggestion = match kind {
            PlaceKind::Suggestion(_) => self.suggestions.get(&path, anchor),
            _ => None,
        };
        let texts = [existing, suggestion].into_iter().flatten().map(|comment| comment.text.as_str());
        let text = texts.collect::<Vec<_>>().join(" ");
        // A comment written from a line quotes the line as it is now.
        let quoted = match kind {
            PlaceKind::Line(_, text) => text,
            _ => existing.or(suggestion).map(|comment| comment.quoted.clone()).unwrap_or_default(),
        };
        let suggested = suggestion.is_some();
        let draft_row = Place { path: path.clone(), kind: PlaceKind::Comment(anchor) };
        self.draft = Some(Draft { path, anchor, quoted, text, suggested });
        self.select(&draft_row);
    }

    /// Stops writing the comment, and keeps what was written if `save`.
    /// The cursor stays on the comment, or returns to its line when there
    /// is no comment to be on. From a suggestion that was not taken after
    /// all, it returns to the suggestion.
    fn finish_comment(&mut self, save: bool) {
        let Some(Draft { path, anchor, quoted, text, suggested }) = self.draft.take() else {
            return;
        };
        if save {
            // The comment is what became of the suggestion.
            if suggested {
                self.suggestions.remove(&path, anchor);
            }
            // Saving a comment with nothing in it removes the comment.
            match text.trim() {
                "" => self.review.remove(&path, anchor),
                text => {
                    // What began as a suggestion is still the reviewer's
                    // once it is edited, and so is a comment that already
                    // held one.
                    let from_review = suggested || self.review.get(&path, anchor).is_some_and(|held| held.from_review);
                    let comment = Comment { anchor, quoted, text: text.to_string(), from_review };
                    self.review.set(&path, comment);
                }
            }
        }
        let kind = match suggested && !save {
            true => PlaceKind::Suggestion(anchor),
            false => PlaceKind::Comment(anchor),
        };
        self.select(&Place { path, kind });
    }

    /// Removes the comment on the selected line. On a suggestion, it is the
    /// suggestion that goes.
    fn delete_comment(&mut self) {
        let place = self.selected_place();
        if let Some(Place { path, kind: PlaceKind::Suggestion(anchor) }) = &place {
            self.suggestions.remove(path, *anchor);
            return self.select(&Place { path: path.clone(), kind: PlaceKind::Suggestion(*anchor) });
        }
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

    /// Takes the suggestion on the selected line into the review, as a
    /// comment that is sent as the reviewer's. It goes after a comment the
    /// line already has, which is then sent as the reviewer's with it.
    fn accept_suggestion(&mut self) {
        let suggested = self.selected_place().and_then(|place| {
            let suggestion = self.suggestions.get(&place.path, place.kind.anchor()?)?.clone();
            Some((place.path, suggestion))
        });
        let Some((path, suggestion)) = suggested else {
            return self.info("There is no suggestion on this line.");
        };
        let anchor = suggestion.anchor;
        self.suggestions.remove(&path, anchor);
        let comment = match self.review.get(&path, anchor) {
            Some(comment) => {
                let text = format!("{} {}", comment.text, suggestion.text);
                Comment { text, from_review: true, ..comment.clone() }
            }
            None => suggestion,
        };
        self.review.set(&path, comment);
        self.select(&Place { path, kind: PlaceKind::Comment(anchor) });
    }

    /// Moves to the next suggestion after the cursor, in the order the
    /// screen shows them, and from the last to the first.
    fn next_suggestion(&mut self) {
        let order = self.suggestions_in_order();
        let next = match self.selected_place() {
            // From a suggestion, the one after it.
            Some(Place { path, kind: PlaceKind::Suggestion(anchor) }) => {
                let at = order.iter().position(|(other, at, _)| *other == path && *at == anchor);
                at.map(|at| at + 1).filter(|next| *next < order.len())
            }
            // From anything else, the first one at or below it. A suggestion
            // is under its line, and one whose line isn't in the diff is
            // above every line.
            Some(Place { path, kind }) => {
                // How far down its file's diff the cursor is, counted in
                // lines. Nothing on the file's name and above the diff,
                // where all of the file's suggestions are below.
                let file = file_at(&self.files, &path);
                let here = file.and_then(|file| match &kind {
                    PlaceKind::Hunk(position) => {
                        Some(file.diff.hunks.iter().take(*position).map(|hunk| hunk.lines.len()).sum())
                    }
                    kind => {
                        let anchor = kind.anchor()?;
                        file.diff.lines().position(|line| anchor_of(line) == Some(anchor))
                    }
                });
                order.iter().position(|(other, _, line)| {
                    let below = match (here, line) {
                        (None, _) => true,
                        (Some(here), Some(line)) => *line >= here,
                        (Some(_), None) => false,
                    };
                    *other > path.as_str() || (*other == path && below)
                })
            }
            None => None,
        };
        let Some((path, anchor)) = order.get(next.unwrap_or(0)).map(|(path, anchor, _)| (path.to_string(), *anchor))
        else {
            return self.info(match self.suggestions.is_empty() {
                true => "There are no suggestions. Press R to have the changes reviewed.",
                false => "The suggestions left are on files that aren't among these changes. X dismisses them.",
            });
        };
        self.show_suggestion(path, anchor);
    }

    /// The suggestions in the order the screen shows them: file by file,
    /// and in a file those whose lines aren't in the diff first, and then
    /// the others as their lines come in the diff. That isn't the order of
    /// their line numbers, since removed lines are numbered in the old file.
    ///
    /// Each has its file, its line, and how many lines down the file's diff
    /// that line is, or nothing when it isn't in the diff. A suggestion on
    /// a file that isn't among the changes has no row to go to, and is left
    /// out.
    fn suggestions_in_order(&self) -> Vec<(&str, Anchor, Option<usize>)> {
        let mut order = Vec::new();
        for file in &self.files {
            let line_of = |suggestion: &Comment| {
                let mut lines = file.diff.lines();
                lines.position(|line| anchor_of(line) == Some(suggestion.anchor) && line.text == suggestion.quoted)
            };
            let suggestions = self.suggestions.in_file(file.path()).iter();
            let mut placed: Vec<(Option<usize>, Anchor)> =
                suggestions.map(|suggestion| (line_of(suggestion), suggestion.anchor)).collect();
            // Nothing sorts before something, as the screen has it.
            placed.sort();
            order.extend(placed.into_iter().map(|(line, anchor)| (file.path(), anchor, line)));
        }
        order
    }

    /// Moves to the suggestion on the line `anchor` of the file at `path`.
    /// A diff that is closed is opened to show it, and a file that has the
    /// screen gives it to the suggestion's file.
    fn show_suggestion(&mut self, path: String, anchor: Anchor) {
        match &mut self.focus {
            Some(focus) if focus.path != path => {
                focus.path = path.clone();
                self.cursor = Cursor::default();
            }
            Some(_) => {}
            None => {
                if let Some(file) = self.files.iter_mut().find(|file| file.path() == path) {
                    file.fold = Some(true);
                }
            }
        }
        self.select(&Place { path, kind: PlaceKind::Suggestion(anchor) });

        // Scroll far enough to show all of the suggestion's rows, when the
        // window has room for them, and not only the first.
        let rows = self.rows();
        let len = rows.len();
        let its_rows = rows.iter().skip(self.cursor.selected);
        let its_rows = its_rows.take_while(|row| matches!(&row.kind, RowKind::Suggestion(row) if row.anchor == anchor));
        let last = self.cursor.selected + its_rows.count().saturating_sub(1);
        if self.window_height > 0 {
            self.cursor.fit(self.window_height, len);
            let shows_last = (last + 1).saturating_sub(self.window_height);
            self.cursor.offset = self.cursor.offset.max(shows_last).min(self.cursor.selected);
        }
    }

    /// Starts a review of the changes by another agent, which is picked
    /// first, along with the model it reviews with. Asked again while the
    /// agent's summary is awaited, the review starts without it.
    fn request_review(&mut self) {
        match self.reviewing {
            Some(Reviewing::Reviewer { .. }) => return self.info("A review is already under way."),
            Some(Reviewing::Summary { .. }) => return self.start_reviewer(None),
            None => {}
        }
        if self.files.is_empty() {
            return self.info("There are no changes to review.");
        }
        let Some(reviewers) = &self.reviewers else {
            return self.info("Still finding out which agents are installed. Press R again in a moment.");
        };
        match reviewers.len() {
            0 => self.error("None of the agents Orbital can review with is installed. Run orbital agents to list them."),
            // Even the only one installed is picked, since that is where
            // its model is.
            _ => self.picking = Some(self.offered_reviewer(reviewers)),
        }
    }

    /// The reviewer that the picker starts on: the one picked last time,
    /// or else the one that the user's settings name. Failing that, the
    /// first that isn't the agent that made the changes, since another
    /// agent has other blind spots.
    fn offered_reviewer(&self, reviewers: &[Reviewer]) -> usize {
        let last = self.last_reviewer.as_deref().or(self.config.reviewer.as_deref());
        let author = self.agent.as_ref().and_then(|agent| agent.program());
        let picked_last = reviewers.iter().position(|reviewer| Some(reviewer.program) == last);
        let another = || reviewers.iter().position(|reviewer| Some(reviewer.program) != author);
        picked_last.or_else(another).unwrap_or(0)
    }

    /// Starts a review by the reviewer at `index` of those installed. First
    /// the agent that made the changes is asked to sum up its work, for the
    /// reviewer to know what the changes are for.
    fn begin_review(&mut self, index: usize) {
        self.picking = None;
        let Some(reviewer) = self.reviewers.as_ref().and_then(|reviewers| reviewers.get(index)) else {
            return;
        };
        self.last_reviewer = Some(reviewer.program.to_string());
        self.reviewer = Some(reviewer.clone());
        self.last_review = None;
        match self.ask_for_summary() {
            Ok(agent) => self.reviewing = Some(Reviewing::Summary { agent, since: Instant::now() }),
            Err(err) => {
                self.info(format!("Reviewing without a summary of the work: {err:#}."));
                // What goes wrong with starting is said in place of that.
                self.start_reviewer(None);
            }
        }
    }

    /// Asks the agent to sum up its work, and to leave the summary where
    /// [`App::tick`] looks for it. Returns what to call the agent.
    fn ask_for_summary(&mut self) -> Result<String> {
        let (Some(agent), Some(path)) = (&mut self.agent, &self.summary_path) else {
            bail!("there is no agent pane to ask");
        };
        let program = std::env::current_exe().context("orbital could not tell where it is installed")?;
        // A summary left from an earlier request isn't the answer to this one.
        summary::forget(path);
        agent.send(&summary::request(&program))?;
        Ok(agent.program().unwrap_or("the agent").to_string())
    }

    /// Readies what the reviewer is given, for the main loop to take: the
    /// changes on screen, the agent's `summary` of its work if there is
    /// one, the comments written so far, and what the user and the
    /// repository ask of a review.
    fn start_reviewer(&mut self, summary: Option<String>) {
        if self.files.is_empty() {
            self.reviewing = None;
            return self.info("There are no changes to review any more.");
        }
        let Some(reviewer) = self.reviewer.clone() else {
            self.reviewing = None;
            return self.error("No reviewer was picked. Press R to pick one.");
        };
        let name = reviewer.name;
        let with = self.choice(reviewer.program).cloned().unwrap_or_default();
        let repo_instructions = self.repo_instructions();
        let root = self.repo.as_ref().map_or(self.dir.as_path(), |repo| repo.root());
        let files = self.files.iter().map(|file| (&file.change, &file.diff));
        let comments = self.review.iter();
        let comments = comments.map(|(path, comment)| format!("{}: {}", location(path, comment.anchor), comment.text));
        self.review_paths = self.files.iter().map(|file| file.path().to_string()).collect();
        self.review_request = Some(Request {
            reviewer,
            with,
            root: root.to_path_buf(),
            changes: reviewer::changes(files),
            summary,
            comments: comments.collect(),
            instructions: self.config.instructions.clone(),
            repo_instructions,
        });
        self.reviewing = Some(Reviewing::Reviewer { name, since: Instant::now(), doing: None });
        self.last_review = None;
    }

    /// What the repository asks of its reviews, as its file says now: the
    /// file is in the work tree, and changes as the rest of it does. A file
    /// with a mistake in it asks nothing, and the mistake is said.
    fn repo_instructions(&mut self) -> Option<RepoInstructions> {
        let asked = config::repo_instructions(self.repo.as_ref()?.root());
        let text = match asked {
            Ok(text) => text?,
            Err(err) => {
                self.error(format!("Reviewing without the instructions in {}: {err:#}.", config::REPO_FILE));
                return None;
            }
        };
        let changed = self.files.iter().any(|file| file.path() == config::REPO_FILE);
        Some(RepoInstructions { text, changed })
    }

    /// Sends the review to the agent as a message. The comments are done
    /// with once they have been sent, and so are the suggestions that were
    /// not taken up.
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
        self.suggestions.clear();
        self.last_review = None;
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
    /// With no comments, it is the suggestions that go, which is the only
    /// way to be rid of those on files that aren't on screen.
    fn delete_all_comments(&mut self, confirmed: bool) {
        if self.review.is_empty() {
            let count = match self.suggestions.len() {
                0 => return self.info("There are no comments to delete."),
                1 => "1 suggestion".to_string(),
                count => format!("{count} suggestions"),
            };
            if !confirmed {
                self.confirming = Some(Confirm::DeleteAllComments);
                return self.info(format!("Press X again to dismiss {count}."));
            }
            let place = self.selected_place();
            self.suggestions.clear();
            self.unplaced.clear();
            if let Some(place) = place {
                self.select_in_place(&place);
            }
            return self.info(format!("Dismissed {count}."));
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
