use super::*;
use crate::git::{Status, parse_diff};
use crate::review::{Anchor, Side, location};
use crate::providers::{Activity, Recipe};
use crate::reviewer::Finding;
use std::time::Instant;

const DIFF: &str = "\
@@ -1,3 +1,3 @@
 first
-second
+SECOND
 third
";

/// The same change after two lines were added at the top of the file.
const DIFF_WITH_TWO_MORE_LINES: &str = "\
@@ -1,3 +1,5 @@
+zero
+half
 first
-second
+SECOND
 third
";

fn change(path: &str) -> FileChange {
    FileChange {
        path: path.to_string(),
        old_path: None,
        status: Status::Modified,
    }
}

/// A diff too long to start open on the main page.
fn long_diff() -> FileDiff {
    let lines: Vec<String> = (1..=40).map(|number| format!("line {number}")).collect();
    FileDiff::added(&lines.join("\n"))
}

/// An app on the main page, with these files changed.
fn app_with(files: Vec<(&str, FileDiff)>) -> App {
    let mut app = App::new(PathBuf::from("/nonexistent/orbital-test"), None, Config::default());
    reread(&mut app, files.into_iter().map(|(path, diff)| (change(path), diff)).collect());
    app
}

/// Gives the app a new reading of the files, none of them reviewed.
fn reread(app: &mut App, changes: Vec<(FileChange, FileDiff)>) {
    app.replace_files(changes, &HashSet::new());
}

/// An app with `a.rs` changed and given the screen, as if `enter` was
/// pressed on it.
fn app_with_open_diff() -> App {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF))]);
    app.handle(Command::Open);
    app
}

fn press(app: &mut App, commands: &[Command]) {
    for command in commands {
        app.handle(*command);
    }
}

fn type_text(app: &mut App, text: &str) {
    for character in text.chars() {
        app.edit(Edit::Insert(character));
    }
}

fn comment(app: &mut App, text: &str) {
    app.handle(Command::Comment);
    type_text(app, text);
    app.edit(Edit::Submit);
}

fn selected(app: &App) -> usize {
    app.cursor().selected
}

/// The kinds of the rows on screen: f for a file, h for a hunk, l for a
/// line, c for a comment and e for the comment being edited.
fn row_kinds(app: &App) -> String {
    app.rows()
        .iter()
        .map(|row| match &row.kind {
            RowKind::Gap => ' ',
            RowKind::File => 'f',
            RowKind::Hunk { .. } => 'h',
            RowKind::Line(_) => 'l',
            RowKind::Comment(comment) if comment.editing => 'e',
            RowKind::Comment(_) => 'c',
            RowKind::Suggestion(_) => 's',
        })
        .collect()
}

const DOWN: Command = Command::Move(Motion::Down);
const UP: Command = Command::Move(Motion::Up);

#[test]
fn a_comment_is_saved_under_its_line() {
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, DOWN, Command::Comment]);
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
    press(&mut app, &[DOWN, Command::Comment]);
    type_text(&mut app, "never mind");
    app.edit(Edit::Cancel);
    assert_eq!(row_kinds(&app), "hllll");
    assert_eq!(selected(&app), 1);
    assert!(app.review.is_empty());
}

#[test]
fn a_comment_can_be_edited_and_emptied() {
    let mut app = app_with_open_diff();
    app.handle(DOWN);
    comment(&mut app, "one two");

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
    app.handle(DOWN);
    comment(&mut app, "first");
    assert_eq!(selected(&app), 2);
    app.handle(Command::DeleteComment);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllll", 1));

    comment(&mut app, "again");
    press(&mut app, &[UP, Command::DeleteComment]);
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
    app.review.set("a.rs", Comment { anchor, quoted: String::new(), text: "stale".into(), from_review: false });
    assert_eq!(row_kinds(&app), "chllll");
    assert!(matches!(&app.rows()[0].kind, RowKind::Comment(row) if row.detached));
}

#[test]
fn quitting_with_unsent_comments_asks_first() {
    let mut app = app_with_open_diff();
    app.handle(DOWN);
    comment(&mut app, "keep me");

    app.handle(Command::Close);
    assert!(app.focus.is_none() && !app.should_quit);
    app.handle(Command::Close);
    assert!(!app.should_quit);
    press(&mut app, &[DOWN, Command::Close]);
    assert!(!app.should_quit);
    app.handle(Command::Close);
    assert!(app.should_quit);
}

#[test]
fn sending_needs_comments_and_an_agent() {
    let mut app = app_with_open_diff();
    app.handle(Command::Send);
    assert!(matches!(app.notice, Some(Notice::Info(_))));

    app.handle(DOWN);
    comment(&mut app, "hello");
    app.handle(Command::Send);
    assert!(matches!(app.notice, Some(Notice::Error(_))));
    assert_eq!(app.review.len(), 1);
}

#[test]
fn the_main_page_shows_small_diffs_under_their_files() {
    let app = app_with(vec![("a.rs", parse_diff(DIFF)), ("big.rs", long_diff())]);
    assert_eq!(row_kinds(&app), "fhllll f");
}

#[test]
fn a_diff_can_be_closed_and_opened() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("big.rs", long_diff())]);
    // From a line of a.rs, closing its diff leaves the cursor on its name.
    press(&mut app, &[DOWN, DOWN, DOWN, Command::ToggleFold]);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("ff", 0));
    app.handle(Command::ToggleFold);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("fhllll f", 0));

    // A large diff opens the same way.
    press(&mut app, &[Command::NextFile, Command::ToggleFold]);
    assert_eq!(app.rows().len(), 6 + 1 + 1 + 41);
}

#[test]
fn a_line_can_be_commented_on_from_the_main_page() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("b.rs", parse_diff(DIFF))]);
    // Onto the first line of b.rs.
    press(&mut app, &[Command::NextFile, DOWN, DOWN]);
    comment(&mut app, "in b");
    assert_eq!(row_kinds(&app), "fhllll fhlclll");
    assert_eq!(app.review.in_file("b.rs").len(), 1);
    assert!(app.review.in_file("a.rs").is_empty());
}

#[test]
fn a_file_name_takes_no_comment() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF))]);
    app.handle(Command::Comment);
    assert!(!app.is_editing());
}

#[test]
fn opening_a_file_keeps_the_cursor_on_its_line() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("b.rs", parse_diff(DIFF))]);
    // The removed line of b.rs: the eleventh row of the page, after a.rs
    // and the gap below it.
    press(&mut app, &[Command::NextFile, DOWN, DOWN, DOWN]);
    assert_eq!(selected(&app), 10);

    app.handle(Command::Open);
    assert_eq!(app.focus.as_ref().unwrap().path, "b.rs");
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllll", 2));

    // Coming back, the cursor is on the line it moved to.
    press(&mut app, &[DOWN, Command::Back]);
    assert_eq!(selected(&app), 11);
}

#[test]
fn leaving_a_file_whose_diff_is_closed_lands_on_its_name() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("big.rs", long_diff())]);
    press(&mut app, &[Command::NextFile, Command::Open, DOWN, DOWN, Command::Back]);
    assert_eq!(selected(&app), 7);
}

#[test]
fn brackets_move_between_files() {
    let mut app = app_with(vec![
        ("a.rs", parse_diff(DIFF)),
        ("b.rs", parse_diff(DIFF)),
        ("c.rs", parse_diff(DIFF)),
    ]);
    press(&mut app, &[Command::NextFile]);
    assert_eq!(selected(&app), 7);
    // From inside b.rs, back goes to its name first, then to a.rs.
    press(&mut app, &[DOWN, DOWN, Command::PreviousFile]);
    assert_eq!(selected(&app), 7);
    press(&mut app, &[Command::PreviousFile]);
    assert_eq!(selected(&app), 0);
    // There is no file before the first or after the last.
    press(&mut app, &[Command::PreviousFile]);
    assert_eq!(selected(&app), 0);
    press(&mut app, &[Command::NextFile, Command::NextFile, Command::NextFile]);
    assert_eq!(selected(&app), 14);

    // A file that has the screen hands it to its neighbor.
    press(&mut app, &[Command::Open, Command::PreviousFile]);
    assert_eq!(app.focus.as_ref().unwrap().path, "b.rs");
}

#[test]
fn leaving_a_file_finds_the_main_page_scrolled_as_it_was() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("b.rs", parse_diff(DIFF))]);
    // On the name of b.rs, with the page scrolled down by four rows.
    app.cursor = Cursor { selected: 7, offset: 4 };
    press(&mut app, &[Command::Open, DOWN, Command::Back]);
    assert_eq!(app.cursor(), Cursor { selected: 9, offset: 4 });
}

#[test]
fn when_the_file_on_screen_has_no_changes_left_the_cursor_goes_to_the_next_file() {
    let mut app = app_with(vec![
        ("a.rs", parse_diff(DIFF)),
        ("b.rs", parse_diff(DIFF)),
        ("c.rs", parse_diff(DIFF)),
    ]);
    press(&mut app, &[Command::NextFile, Command::Open, DOWN, DOWN]);

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF)), (change("c.rs"), parse_diff(DIFF))]);
    assert!(app.focus.is_none());
    let rows = app.rows();
    let row = &rows[selected(&app)];
    assert!(row.file.path() == "c.rs" && matches!(row.kind, RowKind::File));
}

#[test]
fn the_cursor_follows_its_line_through_a_reload() {
    let mut app = app_with_open_diff();
    // On "SECOND", the fourth row, two rows below the top of the window.
    app.cursor = Cursor { selected: 3, offset: 1 };

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    // "SECOND" is now the sixth row, and still two rows below the top.
    assert_eq!(app.cursor(), Cursor { selected: 5, offset: 3 });
}

#[test]
fn the_main_page_cursor_follows_its_file_through_a_reload() {
    let mut app = app_with(vec![("b.rs", parse_diff(DIFF))]);
    press(&mut app, &[DOWN, DOWN]);

    // A file that sorts first appears, and b.rs gains two lines.
    reread(&mut app, vec![
        (change("a.rs"), parse_diff(DIFF)),
        (change("b.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES)),
    ]);
    let rows = app.rows();
    let row = &rows[selected(&app)];
    assert_eq!(row.file.path(), "b.rs");
    assert!(matches!(&row.kind, RowKind::Line(line) if line.text == "first"));
}

#[test]
fn a_comment_follows_its_line_through_a_reload() {
    let mut app = app_with_open_diff();
    // On "SECOND", then on the comment under it.
    press(&mut app, &[DOWN, DOWN, DOWN]);
    comment(&mut app, "shout?");
    assert_eq!(selected(&app), 4);

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    let moved = Anchor { line: 4, side: Side::New };
    assert_eq!(app.review.get("a.rs", moved).unwrap().text, "shout?");
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hlllllcl", 6));
}

#[test]
fn comments_on_lines_that_move_together_all_follow() {
    let mut app = app_with_open_diff();
    // One on "first" and one on "SECOND", which becomes the line after
    // next of "first" once two lines are added above them.
    app.handle(DOWN);
    comment(&mut app, "one");
    press(&mut app, &[DOWN, DOWN]);
    comment(&mut app, "two");
    assert_eq!(row_kinds(&app), "hlcllcl");

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    assert_eq!(row_kinds(&app), "hlllcllcl");
}

#[test]
fn a_comment_whose_line_was_rewritten_is_shown_first() {
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, DOWN, DOWN]);
    comment(&mut app, "shout?");

    // New line 2 still exists, but no line says "SECOND" any more.
    let rewritten = "@@ -1,3 +1,3 @@\n first\n-second\n+2nd\n third\n";
    reread(&mut app, vec![(change("a.rs"), parse_diff(rewritten))]);
    assert_eq!(row_kinds(&app), "chllll");
    assert!(matches!(&app.rows()[0].kind, RowKind::Comment(row) if row.detached));
}

#[test]
fn a_comment_being_written_survives_a_reload() {
    let mut app = app_with_open_diff();
    // A draft on the removed line, with the cursor on it.
    press(&mut app, &[DOWN, DOWN, Command::Comment]);
    type_text(&mut app, "why");

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllllell", 5));
    assert_eq!(app.draft.as_ref().unwrap().text, "why");
}

#[test]
fn a_draft_whose_line_left_the_diff_moves_to_the_top() {
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, DOWN, Command::Comment]);
    type_text(&mut app, "why");

    reread(&mut app, vec![(change("a.rs"), parse_diff("@@ -9 +9 @@\n-x\n+y\n"))]);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("ehll", 0));
}

#[test]
fn a_file_stays_while_a_comment_is_being_written_on_it() {
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, DOWN, Command::Comment]);
    type_text(&mut app, "why");

    // The file is committed or reverted: it is no longer changed.
    reread(&mut app, Vec::new());
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("hllell", 3));
    app.edit(Edit::Submit);
    assert_eq!(app.review.len(), 1);

    // With the comment written, the next reading lets the file go.
    reread(&mut app, Vec::new());
    assert!(app.focus.is_none() && app.files.is_empty());
    assert!(matches!(app.notice, Some(Notice::Info(_))));
    assert_eq!(app.review.len(), 1);
}

#[test]
fn folds_carry_over_a_reload_and_a_draft_keeps_its_file_open() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("big.rs", long_diff())]);
    press(&mut app, &[Command::ToggleFold]);
    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF)), (change("big.rs"), long_diff())]);
    assert_eq!(row_kinds(&app), "ff");

    // A comment started in a diff that then grows too long to start open.
    press(&mut app, &[Command::ToggleFold, DOWN, DOWN, Command::Comment]);
    app.files[0].fold = None;
    let mut grown = String::from("@@ -1,1 +1,41 @@\n first\n");
    grown.extend((1..=40).map(|number| format!("+more {number}\n")));
    reread(&mut app, vec![(change("a.rs"), parse_diff(&grown)), (change("big.rs"), long_diff())]);
    assert!(!app.files[0].is_open());
    assert!(matches!(&app.rows()[selected(&app)].kind, RowKind::Comment(row) if row.editing));
}

#[test]
fn giving_up_a_comment_in_a_diff_that_closed_lands_on_the_file() {
    let mut app = app_with(vec![("a.rs", long_diff()), ("b.rs", parse_diff(DIFF))]);
    // Open the long diff by hand, start a comment in it, and let the next
    // reading decide again whether it is open.
    press(&mut app, &[Command::ToggleFold, DOWN, DOWN, Command::Comment]);
    app.files[0].fold = None;
    assert!(matches!(&app.rows()[selected(&app)].kind, RowKind::Comment(row) if row.editing));

    app.edit(Edit::Cancel);
    assert_eq!((row_kinds(&app).as_str(), selected(&app)), ("ffhllll", 0));
}

// The tests below run the app on a real repository.

use crate::git::tests::TempRepo;

/// A repository with `a.txt` and `b.txt` committed, then both changed.
fn repo_with_two_changes(name: &str) -> TempRepo {
    let temp = TempRepo::new(name);
    temp.write("a.txt", "a\n");
    temp.write("b.txt", "b\n");
    temp.commit_all("first");
    temp.write("a.txt", "a\nmore a\n");
    temp.write("b.txt", "b\nmore b\n");
    temp
}

fn paths(app: &App) -> Vec<(&str, bool)> {
    app.files.iter().map(|file| (file.path(), file.reviewed)).collect()
}

#[test]
fn what_the_agent_commits_stays_in_view() {
    let temp = repo_with_two_changes("app-commit");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    assert_eq!(app.files.len(), 2);
    assert!(app.base_label.starts_with("since start ("));

    temp.commit_all("the agent's work");
    temp.write("c.txt", "c\n");
    app.reload();
    assert_eq!(paths(&app), [("a.txt", false), ("b.txt", false), ("c.txt", false)]);

    // On main there is no branch's base, so b goes to the last commit.
    app.handle(Command::CycleBase);
    assert_eq!(app.base, Base::LastCommit);
    assert_eq!(paths(&app), [("c.txt", false)]);
    app.handle(Command::CycleBase);
    assert_eq!(app.base, Base::Start);
}

#[test]
fn reviewed_files_close_and_open_again_when_they_change() {
    let temp = repo_with_two_changes("app-reviewed");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    assert_eq!(row_kinds(&app), "fhll fhll");

    // Marking shows what changes from then on, which is nothing yet.
    app.handle(Command::MarkReviewed);
    assert_eq!(app.base, Base::LastReview);
    assert!(app.files.is_empty());

    temp.write("b.txt", "b\nmore b\nand more\n");
    app.reload();
    assert_eq!(paths(&app), [("b.txt", false)]);
    assert_eq!(row_kinds(&app), "fhlll");

    // Since the start, the file reviewed and unchanged since is closed.
    app.handle(Command::CycleBase);
    assert_eq!(app.base, Base::Start);
    assert_eq!(paths(&app), [("a.txt", true), ("b.txt", false)]);
    assert_eq!(row_kinds(&app), "ffhlll");
}

#[test]
fn a_file_closed_by_hand_opens_again_when_it_changes_after_review() {
    let temp = repo_with_two_changes("app-fold");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    press(&mut app, &[Command::MarkReviewed, Command::CycleBase]);
    assert_eq!(paths(&app), [("a.txt", true), ("b.txt", true)]);
    // Opened by hand while reviewed, then closed again.
    press(&mut app, &[Command::ToggleFold, Command::ToggleFold]);
    assert_eq!(app.files[0].fold, Some(false));

    temp.write("a.txt", "changed again\n");
    app.reload();
    assert_eq!(app.files[0].fold, None);
    assert!(app.files[0].is_open());
}

#[test]
fn the_review_is_kept_between_runs() {
    let temp = repo_with_two_changes("app-saved");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    // On the added line of a.txt.
    press(&mut app, &[DOWN, DOWN, DOWN]);
    comment(&mut app, "why more?");
    app.handle(Command::MarkReviewed);
    app.persist();
    drop(app);

    let mut app = App::new(temp.dir.clone(), None, Config::default());
    let anchor = Anchor { line: 2, side: Side::New };
    assert_eq!(app.review.get("a.txt", anchor).unwrap().text, "why more?");
    assert!(matches!(&app.notice, Some(Notice::Info(text)) if text.starts_with("Restored 1 comment")));
    assert_eq!(paths(&app), [("a.txt", true), ("b.txt", true)]);

    // Quitting with saved comments doesn't ask.
    app.handle(Command::Close);
    assert!(app.should_quit);
}

#[test]
fn deleting_every_comment_asks_first() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF))]);
    press(&mut app, &[DOWN, DOWN]);
    comment(&mut app, "one");
    app.handle(Command::DeleteAllComments);
    assert_eq!(app.review.len(), 1);
    // Another key in between cancels the question.
    press(&mut app, &[UP, Command::DeleteAllComments]);
    assert_eq!(app.review.len(), 1);
    app.handle(Command::DeleteAllComments);
    assert!(app.review.is_empty());
}

#[test]
fn a_review_whose_snapshot_git_cleaned_away_falls_back_to_the_start() {
    let temp = repo_with_two_changes("app-pruned");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    app.handle(Command::MarkReviewed);
    assert_eq!(app.base, Base::LastReview);

    // Git cleans the snapshot away, and the work tree changes, so the
    // next snapshot doesn't write the same tree again.
    temp.git(&["gc", "--quiet", "--prune=now"]);
    temp.write("a.txt", "a\nchanged\n");
    app.reload();
    assert!(app.notice.as_ref().is_none_or(|notice| matches!(notice, Notice::Info(_))));
    assert_eq!(app.base, Base::Start);
    assert_eq!(paths(&app), [("a.txt", false), ("b.txt", false)]);
}

#[test]
fn the_cursor_passes_over_the_gap_between_files() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("b.rs", parse_diff(DIFF))]);
    assert_eq!(row_kinds(&app), "fhllll fhllll");
    // From the last line of a.rs, down lands on b.rs's name, and back up.
    app.cursor = Cursor { selected: 5, offset: 0 };
    app.handle(DOWN);
    assert_eq!(selected(&app), 7);
    app.handle(UP);
    assert_eq!(selected(&app), 5);
}

/// A finding on a line of the new file, as a reviewer would report it.
fn finding(path: &str, line: u32, quoted: &str, text: &str) -> Finding {
    let anchor = Anchor { line, side: Side::New };
    Finding { path: path.to_string(), anchor, quoted: quoted.to_string(), text: text.to_string() }
}

/// Gives the app a finished review with these findings.
fn review(app: &mut App, findings: Vec<Finding>) {
    app.reviewed(Ok(Outcome { reviewer: "Tester", findings }));
}

/// An installed agent that can review, which is never run.
fn reviewer(name: &'static str, program: &'static str) -> Reviewer {
    let recipe = Recipe {
        command: |program, _, _, _| Ok(program()),
        models: |_| Vec::new(),
        runs_commands: false,
        activity: |_| None,
        answer: |_, _| bail!("unused"),
    };
    Reviewer { name, program, path: PathBuf::from("/nonexistent").join(program), recipe, dirs: Vec::new() }
}

fn notice(app: &App) -> &str {
    match &app.notice {
        Some(Notice::Info(message) | Notice::Error(message)) => message,
        None => "",
    }
}

#[test]
fn a_review_starts_without_a_summary_when_there_is_no_agent_to_ask() {
    let mut app = app_with_open_diff();
    app.handle(DOWN);
    comment(&mut app, "Why?");
    // Until the installed agents are found, there is none to review with.
    app.handle(Command::Review);
    assert_eq!(app.reviewing, None);
    assert_eq!(notice(&app), "Still finding out which agents are installed. Press R again in a moment.");

    // Even the only one installed is picked, and nothing starts until
    // then.
    app.set_reviewers(vec![reviewer("Tester", "tester")]);
    app.handle(Command::Review);
    assert!(app.is_picking());
    assert_eq!(app.reviewing, None);
    app.pick(Pick::Choose);
    assert!(!app.is_picking());
    assert!(matches!(app.reviewing, Some(Reviewing::Reviewer { name: "Tester", .. })));
    assert_eq!(notice(&app), "Reviewing without a summary of the work: there is no agent pane to ask.");

    // What the reviewer says it is doing is kept for the screen.
    app.reviewer_doing(Activity::Reading("a.rs".to_string()));
    let reading = Some(Activity::Reading("a.rs".to_string()));
    assert!(matches!(&app.reviewing, Some(Reviewing::Reviewer { doing, .. }) if *doing == reading));

    let request = app.take_review_request().unwrap();
    assert_eq!(request.reviewer.program, "tester");
    assert_eq!(request.with, ModelChoice::default());
    let [changes] = request.changes.as_slice() else { panic!("expected the changes to one file") };
    assert_eq!(changes.path, "a.rs");
    assert!(changes.text.starts_with("=== a.rs (modified)\n@@ -1,3 +1,3 @@\n1 1   first\n"));
    assert_eq!(request.summary, None);
    assert_eq!(request.comments, ["a.rs:1: Why?"]);
    // The request is handed over once, and a second review doesn't start
    // while the first is under way.
    assert!(app.take_review_request().is_none());
    app.handle(Command::Review);
    assert_eq!(notice(&app), "A review is already under way.");
    assert!(app.take_review_request().is_none());
}

#[test]
fn there_is_nothing_to_review_without_changes() {
    let mut app = app_with(Vec::new());
    app.handle(Command::Review);
    assert_eq!(app.reviewing, None);
    assert!(app.take_review_request().is_none());
}

#[test]
fn a_review_that_waits_for_the_summary_starts_when_asked_again() {
    let mut app = app_with_open_diff();
    app.reviewer = Some(reviewer("Tester", "tester"));
    app.reviewing = Some(Reviewing::Summary { agent: "claude".to_string(), since: Instant::now() });
    app.handle(Command::Review);
    assert!(matches!(app.reviewing, Some(Reviewing::Reviewer { name: "Tester", .. })));
    assert!(app.take_review_request().is_some());
}

#[test]
fn findings_become_suggestions_under_their_lines() {
    let mut app = app_with_open_diff();
    app.reviewing = Some(Reviewing::Reviewer { name: "Tester", since: Instant::now(), doing: None });
    review(
        &mut app,
        vec![
            // The number is wrong, and the text has space around it.
            finding("a.rs", 40, "  SECOND ", "This shouts."),
            // The text is wrong, and the number is right.
            finding("./a.rs", 3, "3rd", "Third what?"),
            // Neither is a line of the diff.
            finding("a.rs", 90, "gone();", "Where did this go?"),
            finding("other.rs", 1, "x", "Not a changed file."),
        ],
    );
    assert_eq!(app.reviewing, None);
    // The one about no line of the diff comes first, under a row that
    // says which line it is about.
    assert_eq!(row_kinds(&app), "sshlllsls");
    assert!(matches!(&app.rows()[0].kind, RowKind::Suggestion(row) if row.detached && row.first && row.text.is_empty()));
    assert!(matches!(&app.rows()[1].kind, RowKind::Suggestion(row) if row.detached && row.text == "Where did this go?"));
    assert_eq!(app.last_review, Some(Reviewed::Suggested { reviewer: "Tester", count: 3, elsewhere: 1 }));
    // The cursor is on the first of them, as the screen shows them.
    assert_eq!(selected(&app), 0);
    assert!(app.on_suggestion());
    let suggestion = app.suggestions.get("a.rs", Anchor { line: 2, side: Side::New }).unwrap();
    assert_eq!((suggestion.quoted.as_str(), suggestion.text.as_str()), ("SECOND", "This shouts."));
    // Suggestions are no part of the review.
    assert!(app.review.is_empty());

    // The next review's findings take their place.
    review(&mut app, Vec::new());
    assert_eq!(row_kinds(&app), "hllll");
    assert_eq!(app.last_review, Some(Reviewed::Suggested { reviewer: "Tester", count: 0, elsewhere: 0 }));
}

#[test]
fn a_review_that_fails_says_so_and_keeps_the_suggestions() {
    let mut app = app_with_open_diff();
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "This shouts.")]);
    app.reviewing = Some(Reviewing::Reviewer { name: "Antigravity", since: Instant::now(), doing: None });
    app.reviewed(Err(anyhow::anyhow!("Antigravity printed nothing")));
    assert_eq!(app.reviewing, None);
    assert_eq!(app.last_review, Some(Reviewed::Failed("Antigravity printed nothing".to_string())));
    assert_eq!(app.suggestions.len(), 1);

    // Another review starts with a clean slate.
    app.set_reviewers(vec![reviewer("Tester", "tester")]);
    app.handle(Command::Review);
    app.pick(Pick::Choose);
    assert_eq!(app.last_review, None);
}

#[test]
fn a_suggestion_is_accepted_edited_or_dismissed() {
    let mut app = app_with_open_diff();
    let on_second = Anchor { line: 2, side: Side::New };
    let on_third = Anchor { line: 3, side: Side::New };
    let findings = || vec![finding("a.rs", 2, "SECOND", "This shouts."), finding("a.rs", 3, "third", "Third what?")];
    review(&mut app, findings());
    assert_eq!(row_kinds(&app), "hlllsls");
    assert_eq!(selected(&app), 4);

    // Accepted from its line, a suggestion becomes a comment.
    press(&mut app, &[UP, Command::Accept]);
    assert_eq!(row_kinds(&app), "hlllcls");
    assert_eq!(selected(&app), 4);
    assert_eq!(app.review.get("a.rs", on_second).unwrap().text, "This shouts.");
    assert!(app.suggestions.get("a.rs", on_second).is_none());
    app.handle(Command::Accept);
    assert_eq!(notice(&app), "There is no suggestion on this line.");

    // Dismissed, the other one is gone, and the cursor is on its line.
    press(&mut app, &[DOWN, DOWN]);
    assert!(app.on_suggestion());
    app.handle(Command::DeleteComment);
    assert_eq!(row_kinds(&app), "hlllcl");
    assert_eq!(selected(&app), 5);
    assert!(app.suggestions.is_empty());
    assert_eq!(app.review.len(), 1);

    // Edited, a suggestion is a comment once it is saved, and still a
    // suggestion when the edit is cancelled.
    review(&mut app, findings());
    assert_eq!(row_kinds(&app), "hlllcsls");
    assert_eq!(selected(&app), 5);
    press(&mut app, &[DOWN, DOWN, Command::Comment]);
    assert_eq!(row_kinds(&app), "hlllcsle");
    app.edit(Edit::Cancel);
    assert_eq!(row_kinds(&app), "hlllcsls");
    assert_eq!(app.suggestions.len(), 2);
    assert!(app.on_suggestion());
    app.handle(Command::Comment);
    type_text(&mut app, " Say which.");
    app.edit(Edit::Submit);
    assert_eq!(row_kinds(&app), "hlllcslc");
    assert_eq!(app.review.get("a.rs", on_third).unwrap().text, "Third what? Say which.");

    // Accepted onto a line that has a comment, it goes after the comment.
    press(&mut app, &[UP, UP, Command::Accept]);
    assert_eq!(row_kinds(&app), "hlllclc");
    assert_eq!(app.review.get("a.rs", on_second).unwrap().text, "This shouts. This shouts.");
    assert!(app.suggestions.is_empty());
}

#[test]
fn what_a_review_suggested_is_sent_as_the_reviewers() {
    let mut app = app_with_open_diff();
    let on_second = Anchor { line: 2, side: Side::New };
    let on_third = Anchor { line: 3, side: Side::New };
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "This shouts."), finding("a.rs", 3, "third", "Third what?")]);

    // Accepted as it is, or edited first, a suggestion is the reviewer's.
    press(&mut app, &[UP, Command::Accept, DOWN, DOWN, Command::Comment]);
    type_text(&mut app, " Say which.");
    app.edit(Edit::Submit);
    assert!(app.review.get("a.rs", on_second).unwrap().from_review);
    assert!(app.review.get("a.rs", on_third).unwrap().from_review);
    // It still is when the comment it became is edited again.
    app.handle(Command::Comment);
    type_text(&mut app, " And why.");
    app.edit(Edit::Submit);
    let edited = app.review.get("a.rs", on_third).unwrap();
    assert_eq!((edited.text.as_str(), edited.from_review), ("Third what? Say which. And why.", true));

    // A comment that the user wrote is the user's, until a suggestion is
    // accepted onto its line.
    press(&mut app, &[UP, UP, UP, UP, Command::Comment]);
    type_text(&mut app, "Mine.");
    app.edit(Edit::Submit);
    let mine: Vec<_> = app.review.iter().filter(|(_, comment)| !comment.from_review).collect();
    let [(_, mine)] = mine.as_slice() else { panic!("expected one comment of the user's") };
    assert_eq!(mine.text, "Mine.");
    let (on_mine, quoted) = (mine.anchor, mine.quoted.clone());
    let prompt = app.review.to_prompt();
    assert!(prompt.starts_with(&format!("Here are my review comments on your changes:\n\n{}\n", location("a.rs", on_mine))));
    assert!(prompt.contains("Mine.\n\nMore comments follow. They come from an adversarial review"));
    assert!(prompt.ends_with("a.rs:3\n> third\nThird what? Say which. And why."));

    let finding = Finding { path: "a.rs".to_string(), anchor: on_mine, quoted, text: "This too.".to_string() };
    review(&mut app, vec![finding]);
    app.handle(Command::Accept);
    let both = app.review.get("a.rs", on_mine).unwrap();
    assert_eq!((both.text.as_str(), both.from_review), ("Mine. This too.", true));
    assert!(app.review.to_prompt().starts_with("Here are review comments on your changes. They come from"));
}

#[test]
fn a_long_suggestion_takes_as_many_rows_as_it_needs() {
    let mut app = app_with_open_diff();
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "one two three four five six seven eight nine ten")]);
    assert_eq!(row_kinds(&app), "hlllsl");

    // The marker, two line numbers, the sign and the suggestion's mark
    // take nine columns, and leave the text twenty.
    assert!(app.on_suggestion());
    app.set_columns(29);
    assert_eq!(row_kinds(&app), "hlllsssl");
    let texts: Vec<&str> = app.rows().iter().filter_map(|row| match &row.kind {
        RowKind::Suggestion(row) => Some(row.text),
        _ => None,
    }).collect();
    assert_eq!(texts, ["one two three four", "five six seven eight", "nine ten"]);
    // The cursor is still on the suggestion, and any of its rows accepts it.
    assert!(app.on_suggestion());
    press(&mut app, &[DOWN, DOWN, Command::Accept]);
    assert_eq!(row_kinds(&app), "hlllcl");
}

#[test]
fn suggestions_move_with_their_lines() {
    let mut app = app_with_open_diff();
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "This shouts.")]);
    assert!(app.on_suggestion());

    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    assert_eq!(row_kinds(&app), "hlllllsl");
    assert_eq!(selected(&app), 6);
    assert!(app.suggestions.get("a.rs", Anchor { line: 4, side: Side::New }).is_some());
}

#[test]
fn n_goes_from_one_suggestion_to_the_next_and_opens_what_hides_it() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF)), ("b.rs", long_diff()), ("c.rs", parse_diff(DIFF))]);
    assert_eq!(row_kinds(&app), "fhllll ffhllll");
    app.handle(Command::NextSuggestion);
    assert_eq!(notice(&app), "There are no suggestions. Press R to have the changes reviewed.");

    review(
        &mut app,
        vec![
            finding("a.rs", 2, "SECOND", "This shouts."),
            finding("a.rs", 3, "third", "Third what?"),
            finding("b.rs", 7, "line 7", "Seven?"),
        ],
    );
    let on = |app: &App| match place_at(&app.rows(), selected(app)) {
        Some(Place { path, kind: PlaceKind::Suggestion(anchor) }) => (path, anchor.line),
        other => panic!("not on a suggestion: {other:?}"),
    };
    // The cursor is on the first one, and the long diff is still closed.
    assert_eq!(on(&app), ("a.rs".to_string(), 2));
    assert_eq!(row_kinds(&app), "fhlllsls ffhllll");
    app.handle(Command::NextSuggestion);
    assert_eq!(on(&app), ("a.rs".to_string(), 3));
    // The next is in a diff that is closed, which opens.
    app.handle(Command::NextSuggestion);
    assert_eq!(on(&app), ("b.rs".to_string(), 7));
    assert!(app.files[1].is_open());
    // After the last comes the first.
    app.handle(Command::NextSuggestion);
    assert_eq!(on(&app), ("a.rs".to_string(), 2));

    // From a line, the suggestion under it is the next one.
    app.handle(UP);
    app.handle(Command::NextSuggestion);
    assert_eq!(on(&app), ("a.rs".to_string(), 2));

    // A file that has the screen gives it to the next suggestion's file.
    press(&mut app, &[Command::NextSuggestion, Command::Open, Command::NextSuggestion]);
    assert_eq!(app.focus.as_ref().map(|focus| focus.path.as_str()), Some("b.rs"));
    assert_eq!(on(&app), ("b.rs".to_string(), 7));
}

#[test]
fn a_draft_from_a_suggestion_outlives_the_next_review() {
    let mut app = app_with_open_diff();
    let on_second = Anchor { line: 2, side: Side::New };
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "This shouts.")]);
    press(&mut app, &[Command::NextSuggestion, Command::Comment]);
    type_text(&mut app, " Lower it.");

    // Another review ends meanwhile, with a suggestion on the same line.
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "Why capitals?")]);
    assert_eq!(row_kinds(&app), "hlllesl");
    app.edit(Edit::Submit);
    assert_eq!(app.review.get("a.rs", on_second).unwrap().text, "This shouts. Lower it.");
    assert_eq!(app.suggestions.get("a.rs", on_second).unwrap().text, "Why capitals?");
}

#[test]
fn going_to_a_suggestion_shows_all_of_its_rows() {
    let mut app = app_with_open_diff();
    review(&mut app, vec![finding("a.rs", 3, "third", "one two three four five six seven eight nine ten")]);
    app.set_columns(29);
    assert_eq!(row_kinds(&app), "hllllsss");

    // A window of five rows shows the suggestion's first row with a line
    // to spare, and scrolls to show the two after it.
    app.set_window(5, 0);
    app.handle(Command::NextSuggestion);
    assert_eq!(app.cursor(), Cursor { selected: 5, offset: 3 });

    // In a window too short for them all, the first row stays in sight.
    app.set_window(2, 0);
    app.handle(Command::NextSuggestion);
    assert_eq!(app.cursor(), Cursor { selected: 5, offset: 5 });
}

#[test]
fn n_follows_the_order_of_the_screen_and_skips_what_has_no_row() {
    let mut app = app_with(vec![("b.rs", parse_diff(DIFF))]);
    // One on a line of the diff, one on a line that isn't in it, which the
    // screen shows first, and one on a file that is no longer changed.
    review(&mut app, vec![finding("b.rs", 2, "SECOND", "This shouts."), finding("b.rs", 90, "gone();", "Where?")]);
    let anchor = Anchor { line: 1, side: Side::New };
    let text = "On a file that went away.".into();
    app.suggestions.set("a.rs", Comment { anchor, quoted: "x".into(), text, from_review: true });
    assert_eq!(row_kinds(&app), "fsshlllsl");

    assert_eq!(selected(&app), 1);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 7);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 1);

    // The one with no row is counted apart, and when it is the only one
    // left, n says where it is.
    assert_eq!(app.suggestion_counts(), (2, 1));
    press(&mut app, &[Command::DeleteComment, Command::NextSuggestion, Command::DeleteComment]);
    assert_eq!(app.suggestion_counts(), (0, 1));
    app.handle(Command::NextSuggestion);
    assert_eq!(notice(&app), "The suggestions left are on files that aren't among these changes. X dismisses them.");

    // No key reaches it but X, which asks first.
    app.handle(Command::DeleteAllComments);
    assert_eq!(notice(&app), "Press X again to dismiss 1 suggestion.");
    assert_eq!(app.suggestions.len(), 1);
    app.handle(Command::DeleteAllComments);
    assert_eq!(notice(&app), "Dismissed 1 suggestion.");
    assert_eq!(app.suggestion_counts(), (0, 0));
}

#[test]
fn x_deletes_the_comments_before_it_dismisses_the_suggestions() {
    let mut app = app_with_open_diff();
    review(&mut app, vec![finding("a.rs", 2, "SECOND", "This shouts.")]);
    app.handle(DOWN);
    comment(&mut app, "Why?");

    press(&mut app, &[Command::DeleteAllComments, Command::DeleteAllComments]);
    assert_eq!(notice(&app), "Deleted 1 comment.");
    assert_eq!((app.review.len(), app.suggestions.len()), (0, 1));
    press(&mut app, &[Command::DeleteAllComments, Command::DeleteAllComments]);
    assert_eq!((app.review.len(), app.suggestions.len()), (0, 0));
    app.handle(Command::DeleteAllComments);
    assert_eq!(notice(&app), "There are no comments to delete.");
}

#[test]
fn findings_on_files_that_left_the_screen_wait_for_them() {
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF))]);
    app.set_reviewers(vec![reviewer("Tester", "tester")]);
    app.handle(Command::Review);
    app.pick(Pick::Choose);
    assert!(app.take_review_request().is_some());

    // The changes leave the screen while the reviewer works, as they do
    // when the review is sent. What it finds about them is kept, unlike
    // what it finds about a file it wasn't given.
    reread(&mut app, Vec::new());
    review(&mut app, vec![finding("a.rs", 9, "  SECOND", "This shouts."), finding("other.rs", 1, "x", "Unrelated.")]);
    assert_eq!(app.last_review, Some(Reviewed::Suggested { reviewer: "Tester", count: 1, elsewhere: 1 }));
    assert_eq!(app.suggestion_counts(), (0, 1));

    // When the file shows again, the suggestion is on the line it quotes,
    // which the reviewer numbered wrongly.
    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF))]);
    assert_eq!(app.suggestion_counts(), (1, 0));
    let [suggestion] = app.suggestions.in_file("a.rs") else { panic!("expected one suggestion") };
    assert_eq!((suggestion.anchor, suggestion.quoted.as_str()), (Anchor { line: 2, side: Side::New }, "SECOND"));

    // It is placed once: from then on it follows its line as any other.
    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    assert_eq!(app.suggestions.in_file("a.rs")[0].anchor, Anchor { line: 4, side: Side::New });
}

#[test]
fn a_suggestion_that_quotes_nothing_stays_above_the_diff() {
    // The diff has a blank line, which a blank quote must not be taken for.
    let diff = "@@ -1,4 +1,4 @@\n first\n-second\n+SECOND\n \n third\n";
    let mut app = app_with(vec![("a.rs", parse_diff(diff))]);
    review(&mut app, vec![finding("a.rs", 90, "", "Nothing calls this.")]);
    let above = Anchor { line: 90, side: Side::New };
    assert_eq!(app.suggestions.in_file("a.rs")[0].anchor, above);

    reread(&mut app, vec![(change("a.rs"), parse_diff(diff))]);
    assert_eq!(app.suggestions.in_file("a.rs")[0].anchor, above);
}

#[test]
fn a_comment_being_written_keeps_the_cursor_when_a_review_ends() {
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, Command::Comment]);
    type_text(&mut app, "wh");
    review(&mut app, vec![finding("a.rs", 3, "third", "Third what?")]);
    assert_eq!(row_kinds(&app), "hlellls");
    assert_eq!(selected(&app), 2);
    type_text(&mut app, "y");
    app.edit(Edit::Submit);
    assert_eq!(app.review.len(), 1);
}

#[test]
fn n_goes_down_the_diff_whatever_the_line_numbers() {
    // The removed line is old line 2, and is below new line 3 on screen.
    let mut app = app_with(vec![("a.rs", parse_diff(DIFF_WITH_TWO_MORE_LINES))]);
    let removed = Anchor { line: 2, side: Side::Old };
    let on_removed = Finding { path: "a.rs".into(), anchor: removed, quoted: "second".into(), text: "Why remove it?".into() };
    review(&mut app, vec![on_removed, finding("a.rs", 3, "first", "First of what?"), finding("a.rs", 5, "third", "Third?")]);
    assert_eq!(row_kinds(&app), "fhlllslslls");

    // A review lands on the first one down the diff, and n goes on down.
    assert_eq!(selected(&app), 5);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 7);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 10);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 5);

    // From a line, it is the next one below that line: from the added
    // line after the removed one, the last.
    press(&mut app, &[DOWN, DOWN, DOWN]);
    assert_eq!(selected(&app), 8);
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 10);
    // And from the hunk's header, the first of the hunk.
    app.cursor = Cursor { selected: 1, offset: 0 };
    app.handle(Command::NextSuggestion);
    assert_eq!(selected(&app), 5);
}

#[test]
fn a_reviewer_is_picked_when_several_are_installed() {
    let mut app = app_with_open_diff();
    app.set_reviewers(vec![reviewer("One", "one"), reviewer("Two", "two"), reviewer("Three", "three")]);
    let selected = |app: &App| app.picker().map(|(offered, selected)| offered[selected].reviewer.program);

    // With nothing to go by, the first is offered. Nothing starts yet.
    app.handle(Command::Review);
    assert_eq!(selected(&app), Some("one"));
    assert_eq!(app.reviewing, None);

    // The selection stops at either end, and escape gives up.
    app.pick(Pick::Up);
    assert_eq!(selected(&app), Some("one"));
    press_picks(&mut app, &[Pick::Down, Pick::Down, Pick::Down]);
    assert_eq!(selected(&app), Some("three"));
    app.pick(Pick::Cancel);
    assert!(app.picker().is_none());
    assert_eq!(app.reviewing, None);
    assert!(app.take_review_request().is_none());

    // Enter takes the selected one.
    app.handle(Command::Review);
    press_picks(&mut app, &[Pick::Down, Pick::Choose]);
    assert!(app.picker().is_none());
    assert!(matches!(app.reviewing, Some(Reviewing::Reviewer { name: "Two", .. })));
    assert_eq!(app.take_review_request().unwrap().reviewer.program, "two");

    // The one picked last is offered the next time, and a number takes
    // another. A number that no reviewer has does nothing.
    review(&mut app, Vec::new());
    app.handle(Command::Review);
    assert_eq!(selected(&app), Some("two"));
    app.pick(Pick::Number(7));
    assert_eq!(selected(&app), Some("two"));
    app.pick(Pick::Number(3));
    assert!(matches!(app.reviewing, Some(Reviewing::Reviewer { name: "Three", .. })));
    assert_eq!(app.last_reviewer.as_deref(), Some("three"));
}

/// A model with this id, named by the id in capitals.
fn model(id: &str, efforts: &[&str]) -> Model {
    let efforts = efforts.iter().map(|effort| effort.to_string()).collect();
    Model { id: id.to_string(), name: id.to_uppercase(), efforts }
}

/// What the picker shows each reviewer would review with: its model and
/// its effort, each a dash when it is left to the agent.
fn offered_with(app: &App) -> Vec<String> {
    let (offered, _) = app.picker().expect("a reviewer is being picked");
    let with = |offered: &Offered| format!("{} {}", offered.model.unwrap_or("-"), offered.effort.unwrap_or("-"));
    offered.iter().map(with).collect()
}

#[test]
fn a_reviewer_is_picked_with_its_model_and_effort() {
    let mut app = app_with_open_diff();
    app.set_reviewers(vec![reviewer("One", "one"), reviewer("Two", "two")]);
    app.handle(Command::Review);
    assert_eq!(offered_with(&app), ["- -", "- -"]);

    // Until a reviewer has said which models it has, there is none to go
    // to, and one that couldn't say is left with its own.
    app.pick(Pick::NextModel);
    assert_eq!(notice(&app), "Still asking One which models it has. Press m again in a moment.");
    app.pick(Pick::NextEffort);
    assert_eq!(notice(&app), "Still asking One which models it has. Press e again in a moment.");
    app.set_models("one", vec![model("large", &["low", "high", "max"]), model("small", &["low", "high"])]);
    app.set_models("two", Vec::new());
    app.pick(Pick::Down);
    app.pick(Pick::NextModel);
    assert_eq!(notice(&app), "Two didn't say which models it has, so it reviews with its own.");
    app.pick(Pick::NextEffort);
    assert_eq!(notice(&app), "Two has no effort to pick apart from its model.");
    assert_eq!(offered_with(&app), ["- -", "- -"]);

    // The keys go round the models and the efforts of the selected one,
    // and another key clears what the last had to say.
    press_picks(&mut app, &[Pick::Up, Pick::NextModel, Pick::NextModel, Pick::PreviousEffort]);
    assert_eq!(notice(&app), "");
    assert_eq!(offered_with(&app), ["SMALL high", "- -"]);
    press_picks(&mut app, &[Pick::PreviousModel, Pick::NextEffort]);
    assert_eq!(offered_with(&app), ["LARGE max", "- -"]);

    // The review is run with what was picked, which is kept for the next.
    app.pick(Pick::Choose);
    let request = app.take_review_request().unwrap();
    assert_eq!(request.reviewer.program, "one");
    assert_eq!(request.with, ModelChoice { model: Some("large".to_string()), effort: Some("max".to_string()) });
    review(&mut app, Vec::new());
    app.handle(Command::Review);
    assert_eq!(offered_with(&app), ["LARGE max", "- -"]);

    // Going round to the agent's own again leaves nothing to keep.
    press_picks(&mut app, &[Pick::NextEffort, Pick::PreviousModel]);
    assert_eq!(offered_with(&app), ["- -", "- -"]);
    assert!(app.choices.is_empty());

    // A model that the reviewer no longer lists is named as it was kept.
    app.choices.insert("two".to_string(), ModelChoice { model: Some("retired".to_string()), effort: None });
    assert_eq!(offered_with(&app), ["- -", "retired -"]);
}

#[test]
fn no_review_starts_when_no_reviewer_is_installed() {
    let mut app = app_with_open_diff();
    app.set_reviewers(Vec::new());
    app.handle(Command::Review);
    assert_eq!(app.reviewing, None);
    assert!(app.picker().is_none());
    assert!(matches!(app.notice, Some(Notice::Error(_))));
}

fn press_picks(app: &mut App, picks: &[Pick]) {
    for pick in picks {
        app.pick(*pick);
    }
}

/// An app with `a.rs` changed, whose user has these settings.
fn app_with_settings(config: Config) -> App {
    let mut app = App::new(PathBuf::from("/nonexistent/orbital-test"), None, config);
    reread(&mut app, vec![(change("a.rs"), parse_diff(DIFF))]);
    app
}

#[test]
fn the_settings_say_who_reviews_and_with_what_until_another_is_picked() {
    let large = ModelChoice { model: Some("large".to_string()), effort: Some("high".to_string()) };
    let mut app = app_with_settings(Config {
        reviewer: Some("two".to_string()),
        models: BTreeMap::from([("two".to_string(), large.clone())]),
        ..Config::default()
    });
    app.set_reviewers(vec![reviewer("One", "one"), reviewer("Two", "two")]);
    app.set_models("two", vec![model("large", &["low", "high"]), model("small", &["low"])]);
    let selected = |app: &App| app.picker().map(|(offered, selected)| offered[selected].reviewer.program);

    // The picker starts on the reviewer that the settings name, with the
    // model and the effort they give it. Neither is a pick to keep.
    app.handle(Command::Review);
    assert_eq!(selected(&app), Some("two"));
    assert_eq!(offered_with(&app), ["- -", "LARGE high"]);
    assert!(app.choices.is_empty());
    app.pick(Pick::Choose);
    assert_eq!(app.take_review_request().unwrap().with, large);
    review(&mut app, Vec::new());

    // What is picked here comes before the settings, and so does leaving
    // the model to the agent, which the settings don't.
    app.handle(Command::Review);
    app.pick(Pick::NextModel);
    assert_eq!(offered_with(&app), ["- -", "SMALL -"]);
    app.pick(Pick::NextModel);
    assert_eq!(offered_with(&app), ["- -", "- -"]);
    assert_eq!(app.choices["two"], ModelChoice::default());
    app.pick(Pick::NextEffort);
    assert_eq!(offered_with(&app), ["- -", "- low"]);
    // Back on what the settings say, there is no pick to keep.
    press_picks(&mut app, &[Pick::NextModel, Pick::NextEffort]);
    assert_eq!(offered_with(&app), ["- -", "LARGE high"]);
    assert!(app.choices.is_empty());

    // The reviewer picked last comes before the one the settings name.
    press_picks(&mut app, &[Pick::Up, Pick::Choose]);
    review(&mut app, Vec::new());
    app.handle(Command::Review);
    assert_eq!(selected(&app), Some("one"));
}

#[test]
fn a_reviewer_is_given_what_the_user_and_the_repository_ask_of_a_review() {
    let temp = repo_with_two_changes("app-instructions");
    let config = Config { instructions: Some("We target Rust 1.85.".to_string()), ..Config::default() };
    let mut app = App::new(temp.dir.clone(), None, config);
    app.set_reviewers(vec![reviewer("Tester", "tester")]);
    /// What a reviewer is given by a review that starts now, and ends.
    fn request(app: &mut App) -> Request {
        app.handle(Command::Review);
        app.pick(Pick::Choose);
        let request = app.take_review_request().unwrap();
        review(app, Vec::new());
        request
    }

    // A repository without a file asks nothing.
    let asked = request(&mut app);
    assert_eq!(asked.instructions.as_deref(), Some("We target Rust 1.85."));
    assert_eq!(asked.repo_instructions, None);

    // Its file is read when the review starts. While the file is among
    // the changes, the reviewer is to know.
    temp.write(".orbital.toml", "[review]\ninstructions = \"Leave gen/ out.\"\n");
    app.reload();
    let asked = request(&mut app).repo_instructions.unwrap();
    assert_eq!(asked, RepoInstructions { text: "Leave gen/ out.".to_string(), changed: true });
    temp.commit_all("ask something of reviews");
    temp.write("a.txt", "a\nyet more a\n");
    app.reload();
    press(&mut app, &[Command::CycleBase]);
    assert!(app.base_label.starts_with("since the last commit"), "{}", app.base_label);
    let asked = request(&mut app).repo_instructions.unwrap();
    assert_eq!(asked, RepoInstructions { text: "Leave gen/ out.".to_string(), changed: false });

    // A file with a mistake in it asks nothing, and the review starts.
    temp.write(".orbital.toml", "[review]\ninstructions = \"Leave gen/ out.\"\nreviewer = \"codex\"\n");
    app.handle(Command::Review);
    app.pick(Pick::Choose);
    assert_eq!(
        notice(&app),
        "Reviewing without the instructions in .orbital.toml: it can set review.instructions, and the rest is for \
         your own config file."
    );
    assert_eq!(app.take_review_request().unwrap().repo_instructions, None);
}

/// What the notice says, when it is no error.
fn info(app: &App) -> Option<&str> {
    match &app.notice {
        Some(Notice::Info(message)) => Some(message),
        _ => None,
    }
}

/// The root of the work tree on screen.
fn shown_root(app: &App) -> Option<&std::path::Path> {
    app.repo.as_ref().map(|repo| repo.root())
}

/// A repository with two changes and a work tree of its own inside it,
/// where an agent keeps the ones it makes. Returns the work tree's root.
fn repo_with_a_work_tree(name: &str) -> (TempRepo, PathBuf) {
    let temp = repo_with_two_changes(name);
    temp.git(&["worktree", "add", "--quiet", ".claude/worktrees/task", "-b", "task"]);
    let task = temp.dir.join(".claude/worktrees/task");
    (temp, task)
}

#[test]
fn the_app_follows_the_agent_into_a_work_tree_and_back() {
    let (temp, task) = repo_with_a_work_tree("app-follow");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    assert_eq!(paths(&app), [("a.txt", false), ("b.txt", false)]);
    press(&mut app, &[DOWN, DOWN, DOWN]);
    comment(&mut app, "why more?");

    // Another directory of the same work tree is no move.
    std::fs::create_dir(temp.dir.join("sub")).unwrap();
    app.follow(temp.dir.join("sub"));
    assert_eq!(shown_root(&app), Some(temp.dir.as_path()));
    assert_eq!(app.review.len(), 1);

    // The agent enters the work tree, and changes a file there.
    temp.write(".claude/worktrees/task/c.txt", "c\n");
    app.follow(task.clone());
    assert_eq!(shown_root(&app), Some(task.as_path()));
    assert_eq!(paths(&app), [("c.txt", false)]);
    assert!(app.review.is_empty());
    assert_eq!(
        info(&app),
        Some("Following the agent to .claude/worktrees/task. 1 comment saved for when it is back.")
    );

    // Back where it was, the comment is there again, and the changes are
    // still compared with the commit that was last at the start.
    temp.git(&["commit", "--quiet", "-am", "the agent's work"]);
    app.follow(temp.dir.clone());
    assert_eq!(shown_root(&app), Some(temp.dir.as_path()));
    assert_eq!(paths(&app), [("a.txt", false), ("b.txt", false)]);
    let anchor = Anchor { line: 2, side: Side::New };
    assert_eq!(app.review.get("a.txt", anchor).unwrap().text, "why more?");
    assert!(info(&app).unwrap().ends_with("Restored 1 comment from last time."));
}

#[test]
fn a_comment_being_written_keeps_its_work_tree_on_screen() {
    let (temp, task) = repo_with_a_work_tree("app-follow-draft");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    press(&mut app, &[DOWN, DOWN, DOWN]);
    app.handle(Command::Comment);
    type_text(&mut app, "why");
    app.follow(task.clone());
    assert_eq!(shown_root(&app), Some(temp.dir.as_path()));

    // Once it is written, the app goes where the agent already is.
    app.edit(Edit::Submit);
    app.follow(task.clone());
    assert_eq!(shown_root(&app), Some(task.as_path()));
}

#[test]
fn comments_that_cannot_be_saved_are_not_left_behind() {
    let (temp, _) = repo_with_a_work_tree("app-follow-unsaved");
    // In no repository, there is nowhere to save a review.
    let mut app = app_with_open_diff();
    press(&mut app, &[DOWN, DOWN]);
    comment(&mut app, "why");
    app.follow(temp.dir.clone());
    assert!(app.repo.is_none());
    assert_eq!(app.review.len(), 1);

    press(&mut app, &[Command::DeleteAllComments, Command::DeleteAllComments]);
    app.follow(temp.dir.clone());
    assert_eq!(shown_root(&app), Some(temp.dir.as_path()));
    assert_eq!(paths(&app), [("a.txt", false), ("b.txt", false)]);
}

#[test]
fn an_agent_in_no_repository_leaves_the_last_one_on_screen() {
    let (temp, _) = repo_with_a_work_tree("app-follow-nowhere");
    let mut app = App::new(temp.dir.clone(), None, Config::default());
    app.follow(PathBuf::from("/nonexistent/orbital-test"));
    assert_eq!(shown_root(&app), Some(temp.dir.as_path()));
    assert_eq!(app.files.len(), 2);
}
