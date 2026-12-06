use super::*;
use crate::git::{Status, parse_diff};
use crate::review::{Anchor, Side};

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
    let mut app = App::new(PathBuf::from("/nonexistent/orbital-test"), None);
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
    app.review.set("a.rs", Comment { anchor, quoted: String::new(), text: "stale".into() });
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
    let mut app = App::new(temp.dir.clone(), None);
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
    let mut app = App::new(temp.dir.clone(), None);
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
    let mut app = App::new(temp.dir.clone(), None);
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
    let mut app = App::new(temp.dir.clone(), None);
    // On the added line of a.txt.
    press(&mut app, &[DOWN, DOWN, DOWN]);
    comment(&mut app, "why more?");
    app.handle(Command::MarkReviewed);
    app.persist();
    drop(app);

    let mut app = App::new(temp.dir.clone(), None);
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
    let mut app = App::new(temp.dir.clone(), None);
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
