//! What changed in a git work tree, read by running `git`.
//!
//! Nothing here knows about the terminal. This module turns git's output
//! into plain data, and the `ui` module decides how to show it.
//!
//! Changes are read by comparing two trees. The work tree is written to a
//! tree of its own, a snapshot, through an index that is a copy of the real
//! one, so the real index is never touched. Comparing trees, rather than
//! the work tree with a commit, treats untracked files like any other, and
//! lets a snapshot serve later as a base: the state of the work tree when a
//! review was sent.

mod diff;
mod status;

use std::cell::Cell;
use std::collections::HashSet;
use std::fs::{self, File};
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::SystemTime;

use anyhow::{Context, Result, bail};

#[cfg(test)]
pub use diff::parse as parse_diff;
pub use diff::{DiffLine, FileDiff, Hunk, LineKind, Unshown};
pub use status::{FileChange, Status};

/// An untracked file larger than this is left out of snapshots, so that it
/// isn't copied into the repository's objects, and its diff isn't shown.
const LARGEST_UNTRACKED_FILE: u64 = 1024 * 1024;

/// Tells apart the snapshot indexes of the repos one process opens.
static INDEX_COUNT: AtomicUsize = AtomicUsize::new(0);

/// A git work tree.
pub struct Repo {
    root: PathBuf,
    git_dir: PathBuf,
    /// The directory of the repository that the work tree belongs to. It
    /// is `git_dir` itself, except in a work tree added with `git worktree`,
    /// whose own directory holds only what is the work tree's alone.
    common_dir: PathBuf,
    /// The index that snapshots are written through: a copy of the real
    /// one, in the system's temporary directory. Removed on drop.
    snapshot_index: PathBuf,
    /// When the real index was last modified, and its size, as of its
    /// copy. While these stay the same, the copy is used again, and it
    /// remembers the size and time of untracked files too, which spares
    /// git from reading them again.
    copied: Cell<Option<(SystemTime, u64)>>,
}

/// The work tree at one moment, written to a tree.
pub struct Snapshot {
    /// The tree's ID.
    pub tree: String,
    /// The files that git doesn't track. They are in the tree, apart from
    /// those too large to read.
    untracked: HashSet<String>,
    /// Untracked files left out of the tree for their size.
    too_large: Vec<String>,
    /// Files with merge conflicts.
    conflicted: HashSet<String>,
}

impl Repo {
    /// Finds the work tree that contains `dir`.
    pub fn discover(dir: &Path) -> Result<Self> {
        let output = git(dir, &["rev-parse", "--show-toplevel", "--absolute-git-dir", "--git-common-dir"])?;
        let mut lines = output.lines();
        let (Some(root), Some(git_dir), Some(common_dir)) = (lines.next(), lines.next(), lines.next()) else {
            bail!("git rev-parse printed less than it should");
        };
        // Git may print this one as a path from `dir`, with links in it.
        let common_dir = dir.join(common_dir);
        let common_dir = common_dir.canonicalize().unwrap_or(common_dir);
        let id = INDEX_COUNT.fetch_add(1, Ordering::Relaxed);
        let index = format!("orbital-{}-{id}.index", std::process::id());
        Ok(Self {
            root: PathBuf::from(root),
            git_dir: PathBuf::from(git_dir),
            common_dir,
            snapshot_index: std::env::temp_dir().join(index),
            copied: Cell::new(None),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The work tree's own git directory, usually `.git` under the root.
    /// It holds the work tree's HEAD and its index.
    pub fn git_dir(&self) -> &Path {
        &self.git_dir
    }

    /// The directory of the repository, which holds its branches. A work
    /// tree added with `git worktree` shares it with the others.
    pub fn common_dir(&self) -> &Path {
        &self.common_dir
    }

    /// Where git keeps the file `name` for this work tree, such as
    /// `orbital/review.json` under the `.git` directory.
    pub fn git_path(&self, name: &str) -> Result<PathBuf> {
        let path = git(&self.root, &["rev-parse", "--git-path", name])?;
        Ok(self.root.join(path.trim_end_matches('\n')))
    }

    /// The last commit, or the empty tree in a repository that has none.
    pub fn head(&self) -> Result<String> {
        let id = match git(&self.root, &["rev-parse", "--verify", "--quiet", "HEAD"]) {
            Ok(id) => id,
            // The empty tree's ID depends on the repository's hash.
            Err(_) => git(&self.root, &["hash-object", "-t", "tree", "/dev/null"])?,
        };
        Ok(id.trim().to_string())
    }

    /// Where the current branch left the repository's main branch: the
    /// main branch's name and the commit the two share last. Nothing when
    /// no main branch is found, or when the branch has no commits of its
    /// own, as on the main branch itself.
    pub fn branch_base(&self) -> Option<(String, String)> {
        let head = self.head().ok()?;
        let remote_head = git(
            &self.root,
            &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"],
        );
        let candidates = remote_head
            .ok()
            .map(|name| name.trim().to_string())
            .into_iter()
            .chain(["main", "master"].map(String::from));
        candidates.into_iter().find_map(|branch| {
            let base = git(&self.root, &["merge-base", "HEAD", &branch]).ok()?;
            Some((branch, base.trim().to_string()))
        })
        .filter(|(_, base)| *base != head)
    }

    /// Whether `id` names a tree, or a commit, that the repository has.
    pub fn has_tree(&self, id: &str) -> bool {
        git(&self.root, &["cat-file", "-e", &format!("{id}^{{tree}}")]).is_ok()
    }

    /// Writes the work tree as it is now to a tree: tracked files, and
    /// untracked ones that aren't ignored.
    pub fn snapshot(&self) -> Result<Snapshot> {
        let untracked = git(&self.root, &["ls-files", "--others", "--exclude-standard", "-z"])?;
        let untracked: HashSet<String> = nul_separated(&untracked).collect();
        let mut too_large: Vec<String> = untracked
            .iter()
            .filter(|path| {
                // A link is stored as a link, however large what it leads to.
                let file = fs::symlink_metadata(self.root.join(path));
                file.is_ok_and(|file| file.is_file() && file.len() > LARGEST_UNTRACKED_FILE)
            })
            .cloned()
            .collect();
        too_large.sort();
        let left_out: Vec<String> = too_large.iter().cloned().chain(self.nested_work_trees()).collect();

        // The snapshot index is used again from one snapshot to the next,
        // and git may since have cleaned away the contents it records for
        // untracked files. Then a fresh copy of the real index is tried.
        let tree = match self.write_tree(&left_out) {
            Ok(tree) => tree,
            Err(_) => {
                self.copied.set(None);
                self.write_tree(&left_out)?
            }
        };

        // Each unmerged entry is "mode id stage\tpath", once per stage.
        let unmerged = git(&self.root, &["ls-files", "--unmerged", "-z"])?;
        let conflicted = nul_separated(&unmerged)
            .filter_map(|entry| Some(entry.split_once('\t')?.1.to_string()))
            .collect();

        Ok(Snapshot { tree, untracked, too_large, conflicted })
    }

    /// The files that differ between `base` and the snapshot `now`, sorted
    /// by path, each with its diff.
    pub fn changes(&self, base: &str, now: &Snapshot) -> Result<Vec<(FileChange, FileDiff)>> {
        let names = git(&self.root, &["diff", "-M", "--name-status", "-z", base, &now.tree])?;
        let changes = status::parse(&names);
        let patch = self.diff(base, &now.tree, &[])?;
        let files = diff::split_files(&patch);

        // The two lists are in the same order, one entry for each file,
        // except where git splits a file's diff in two, as it does when a
        // file becomes a link. Then each file's diff is read on its own.
        let mut with_diffs: Vec<(FileChange, FileDiff)> = if changes.len() == files.len() {
            changes.into_iter().zip(files.into_iter().map(diff::parse)).collect()
        } else {
            let each = changes.into_iter().map(|change| {
                let diff = self.diff_of(&change, base, &now.tree);
                (change, diff.unwrap_or_default())
            });
            each.collect()
        };

        for (change, _) in &mut with_diffs {
            if now.conflicted.contains(&change.path) {
                change.status = Status::Conflicted;
            } else if change.status == Status::Added && now.untracked.contains(&change.path) {
                change.status = Status::Untracked;
            }
        }
        // A file too large for the snapshot is listed once, as too large,
        // even where the base has it and the snapshot seems to have lost it.
        with_diffs.retain(|(change, _)| !now.too_large.contains(&change.path));
        with_diffs.extend(now.too_large.iter().map(|path| {
            let change = FileChange { path: path.clone(), old_path: None, status: Status::Untracked };
            (change, FileDiff::unshown(Unshown::TooLarge))
        }));
        with_diffs.sort_by(|(a, _), (b, _)| a.path.cmp(&b.path));
        Ok(with_diffs)
    }

    /// The paths that differ between the tree `from` and the snapshot `now`.
    /// A file that moved counts as changed at both of its paths.
    pub fn changed_paths(&self, from: &str, now: &Snapshot) -> Result<HashSet<String>> {
        let names = git(&self.root, &["diff", "--no-renames", "--name-only", "-z", from, &now.tree])?;
        let mut paths: HashSet<String> = nul_separated(&names).collect();
        // Files too large to be in a snapshot can't be compared, so they
        // count as changed.
        paths.extend(now.too_large.iter().cloned());
        Ok(paths)
    }

    /// The repository's other work trees that are inside this one, as paths
    /// from the root. An agent may keep the ones it makes there, as Claude
    /// Code does under `.claude/worktrees`. Git would add each to a snapshot
    /// as a repository of its own, a change that is none of this work
    /// tree's.
    fn nested_work_trees(&self) -> Vec<String> {
        // Each work tree is listed as "worktree " and its path.
        let list = git(&self.root, &["worktree", "list", "--porcelain"]).unwrap_or_default();
        let paths = list.lines().filter_map(|line| line.strip_prefix("worktree "));
        let inside = paths.filter_map(|path| Path::new(path).strip_prefix(&self.root).ok()?.to_str());
        inside.filter(|path| !path.is_empty()).map(str::to_string).collect()
    }

    /// Adds the work tree to the snapshot index, apart from `left_out`,
    /// and writes the index to a tree.
    fn write_tree(&self, left_out: &[String]) -> Result<String> {
        self.copy_index()?;
        let excluded = left_out.iter().map(|path| format!(":(exclude,literal){path}"));
        let mut add: Vec<String> = ["add", "--all", "--ignore-errors", "--", "."].map(String::from).into();
        add.extend(excluded);
        let add: Vec<&str> = add.iter().map(String::as_str).collect();
        // A file that can't be read, or that goes away while git reads the
        // tree, makes git fail after adding the others. The tree is still
        // worth having, so the failure is let go.
        let _ = self.git_with_index(&add);
        // A file that was added while it was small, and has grown since, is
        // taken out again, and so is a work tree that was added before git
        // listed it as one.
        if !left_out.is_empty() {
            let mut remove: Vec<String> =
                ["rm", "--cached", "--force", "--quiet", "--ignore-unmatch", "--"].map(String::from).into();
            remove.extend(left_out.iter().map(|path| format!(":(literal){path}")));
            let remove: Vec<&str> = remove.iter().map(String::as_str).collect();
            self.git_with_index(&remove)?;
        }
        Ok(self.git_with_index(&["write-tree"])?.trim().to_string())
    }

    /// Brings the snapshot index up to date with the real one, by copying
    /// the real one when it has changed since the last copy. The copy keeps
    /// the real one's time, which git compares with each file's to tell
    /// whether a file changed in the same second the index was written.
    fn copy_index(&self) -> Result<()> {
        let index = self.git_path("index")?;
        let stamp = match fs::metadata(&index) {
            Ok(file) => (file.modified()?, file.len()),
            // A repository that has never staged anything has no index.
            Err(err) if err.kind() == ErrorKind::NotFound => {
                self.copied.set(None);
                let _ = fs::remove_file(&self.snapshot_index);
                return Ok(());
            }
            Err(err) => return Err(err).context("Could not read the git index"),
        };
        if self.copied.get() == Some(stamp) && self.snapshot_index.exists() {
            return Ok(());
        }
        fs::copy(&index, &self.snapshot_index).context("Could not copy the git index")?;
        File::options().write(true).open(&self.snapshot_index)?.set_modified(stamp.0)?;
        self.copied.set(Some(stamp));
        Ok(())
    }

    /// The diff of one file between the trees `base` and `now`.
    fn diff_of(&self, change: &FileChange, base: &str, now: &str) -> Result<FileDiff> {
        let paths: Vec<&str> = change.old_path.iter().chain([&change.path]).map(String::as_str).collect();
        Ok(diff::parse(&self.diff(base, now, &paths)?))
    }

    /// What `git diff` prints for the trees `base` and `now`: for `paths`,
    /// or for every changed file when there are none.
    fn diff(&self, base: &str, now: &str, paths: &[&str]) -> Result<String> {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-M", base, now];
        if !paths.is_empty() {
            args.push("--");
            args.extend(paths);
        }
        git(&self.root, &args)
    }

    /// Runs git at the root with the snapshot index in place of the real one.
    fn git_with_index(&self, args: &[&str]) -> Result<String> {
        run(&self.root, args, Some(&self.snapshot_index))
    }
}

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.snapshot_index);
    }
}

/// The entries of git output that `-z` ended with NULs.
fn nul_separated(output: &str) -> impl Iterator<Item = String> + '_ {
    output.split('\0').filter(|entry| !entry.is_empty()).map(str::to_string)
}

/// Runs git in `dir` and returns what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    run(dir, args, None)
}

/// Runs git in `dir`, with `index` in place of the real index if given.
fn run(dir: &Path, args: &[&str], index: Option<&Path>) -> Result<String> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(dir)
        .args(args)
        // Ask git not to take the index lock for a read, since the agent may
        // be running git in the same work tree.
        .env("GIT_OPTIONAL_LOCKS", "0");
    if let Some(index) = index {
        command.env("GIT_INDEX_FILE", index);
    }
    let output = command.output().context("Could not run git")?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args[0], message.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A repository in a directory of its own, removed on drop.
    pub struct TempRepo {
        pub dir: PathBuf,
    }

    impl TempRepo {
        pub fn new(name: &str) -> Self {
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let id = COUNT.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!("orbital-{name}-{}-{id}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            let repo = Self { dir: dir.canonicalize().unwrap() };
            repo.git(&["init", "--quiet", "--initial-branch=main"]);
            repo
        }

        pub fn write(&self, path: &str, text: &str) {
            let path = self.dir.join(path);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        pub fn commit_all(&self, message: &str) {
            self.git(&["add", "--all"]);
            self.git(&["commit", "--quiet", "-m", message]);
        }

        pub fn git(&self, args: &[&str]) -> String {
            let output = Command::new("git")
                .arg("-C")
                .arg(&self.dir)
                .args(["-c", "user.name=Test", "-c", "user.email=test@example.com"])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap();
            assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
            String::from_utf8_lossy(&output.stdout).into_owned()
        }

        pub fn repo(&self) -> Repo {
            Repo::discover(&self.dir).unwrap()
        }
    }

    impl Drop for TempRepo {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn summary(changes: &[(FileChange, FileDiff)]) -> Vec<(&str, Status, (usize, usize))> {
        changes
            .iter()
            .map(|(change, diff)| (change.path.as_str(), change.status, diff.line_counts()))
            .collect()
    }

    #[test]
    fn reads_tracked_and_untracked_changes_without_touching_the_index() {
        let temp = TempRepo::new("changes");
        temp.write("a.txt", "one\ntwo\n");
        temp.write("gone.txt", "bye\n");
        temp.commit_all("first");
        temp.write("a.txt", "one\nTWO\n");
        fs::remove_file(temp.dir.join("gone.txt")).unwrap();
        temp.write("dir/new.txt", "new\n");
        temp.write("staged.txt", "staged\n");
        temp.git(&["add", "staged.txt"]);
        let status_before = temp.git(&["status", "--porcelain"]);

        let repo = temp.repo();
        let now = repo.snapshot().unwrap();
        let changes = repo.changes(&repo.head().unwrap(), &now).unwrap();
        assert_eq!(
            summary(&changes),
            [
                ("a.txt", Status::Modified, (1, 1)),
                ("dir/new.txt", Status::Untracked, (1, 0)),
                ("gone.txt", Status::Deleted, (0, 1)),
                ("staged.txt", Status::Added, (1, 0)),
            ]
        );
        assert_eq!(temp.git(&["status", "--porcelain"]), status_before);
    }

    #[test]
    fn a_commit_keeps_its_changes_against_an_earlier_base() {
        let temp = TempRepo::new("committed");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        let repo = temp.repo();
        let start = repo.head().unwrap();

        temp.write("a.txt", "one\ntwo\n");
        temp.commit_all("second");
        let now = repo.snapshot().unwrap();
        assert!(repo.changes(&repo.head().unwrap(), &now).unwrap().is_empty());
        assert_eq!(summary(&repo.changes(&start, &now).unwrap()), [("a.txt", Status::Modified, (1, 0))]);
    }

    #[test]
    fn a_snapshot_can_be_the_base_of_a_later_reading() {
        let temp = TempRepo::new("snapshot-base");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        temp.write("a.txt", "one\ntwo\n");
        temp.write("notes.txt", "draft\n");
        let repo = temp.repo();
        let reviewed = repo.snapshot().unwrap();

        temp.write("notes.txt", "draft\nmore\n");
        let now = repo.snapshot().unwrap();
        // Only the untracked file changed after the review.
        assert_eq!(summary(&repo.changes(&reviewed.tree, &now).unwrap()), [("notes.txt", Status::Modified, (1, 0))]);
        let changed = repo.changed_paths(&reviewed.tree, &now).unwrap();
        assert_eq!(changed, HashSet::from(["notes.txt".to_string()]));
        assert!(repo.has_tree(&reviewed.tree));
        assert!(!repo.has_tree("0123456789012345678901234567890123456789"));
    }

    #[test]
    fn a_large_untracked_file_is_listed_but_not_read() {
        let temp = TempRepo::new("large");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        temp.write("big file.bin", &"x".repeat(LARGEST_UNTRACKED_FILE as usize + 1));
        let repo = temp.repo();
        let now = repo.snapshot().unwrap();
        let changes = repo.changes(&repo.head().unwrap(), &now).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0.path, "big file.bin");
        assert_eq!(changes[0].1.unshown, Some(Unshown::TooLarge));
        // It isn't in the snapshot's tree.
        assert!(temp.git(&["ls-tree", "-r", "--name-only", &now.tree]).lines().all(|path| path == "a.txt"));
    }

    #[test]
    fn a_file_that_grows_too_large_after_a_review_is_listed_once() {
        let temp = TempRepo::new("grown");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        temp.write("notes.log", "small\n");
        let repo = temp.repo();
        let reviewed = repo.snapshot().unwrap();

        temp.write("notes.log", &"x".repeat(LARGEST_UNTRACKED_FILE as usize + 1));
        let now = repo.snapshot().unwrap();
        let changes = repo.changes(&reviewed.tree, &now).unwrap();
        assert_eq!(changes.len(), 1);
        assert_eq!(changes[0].0.status, Status::Untracked);
        assert_eq!(changes[0].1.unshown, Some(Unshown::TooLarge));
        // The small version that the reused index had is gone from the tree.
        assert!(!temp.git(&["ls-tree", "-r", "--name-only", &now.tree]).contains("notes.log"));
    }

    #[test]
    fn a_file_deleted_after_a_review_counts_as_changed_though_it_seems_renamed() {
        let temp = TempRepo::new("renamed");
        temp.write("a.txt", "one\ntwo\nthree\nfour\n");
        temp.commit_all("first");
        let repo = temp.repo();
        let reviewed = repo.snapshot().unwrap();

        fs::remove_file(temp.dir.join("a.txt")).unwrap();
        temp.write("c.txt", "one\ntwo\nthree\nfour\n");
        let now = repo.snapshot().unwrap();
        let changed = repo.changed_paths(&reviewed.tree, &now).unwrap();
        assert_eq!(changed, HashSet::from(["a.txt".to_string(), "c.txt".to_string()]));
    }

    #[test]
    fn staging_is_seen_by_the_next_snapshot() {
        let temp = TempRepo::new("restage");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        let repo = temp.repo();
        let start = repo.head().unwrap();
        temp.write("a.txt", "two\n");
        let first = repo.snapshot().unwrap();
        // The agent stages the file, then rewrites it.
        temp.git(&["add", "a.txt"]);
        temp.write("a.txt", "three\n");
        let second = repo.snapshot().unwrap();
        assert_ne!(first.tree, second.tree);
        let changes = repo.changes(&start, &second).unwrap();
        assert_eq!(changes[0].1.lines().map(|line| line.text.as_str()).collect::<Vec<_>>(), ["one", "three"]);
    }

    #[test]
    fn a_snapshot_survives_git_cleaning_away_what_the_last_one_wrote() {
        let temp = TempRepo::new("pruned");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        temp.write("notes.txt", "draft\n");
        let repo = temp.repo();
        repo.snapshot().unwrap();

        // The blob of the untracked file is only in the snapshot index,
        // which git doesn't know about, so this removes it. The snapshot
        // index is dated later than the file, so that git trusts what the
        // index records of the file without reading it again.
        temp.git(&["gc", "--quiet", "--prune=now"]);
        let later = SystemTime::now() + std::time::Duration::from_secs(5);
        File::options().write(true).open(&repo.snapshot_index).unwrap().set_modified(later).unwrap();

        let now = repo.snapshot().unwrap();
        let changes = repo.changes(&repo.head().unwrap(), &now).unwrap();
        assert_eq!(summary(&changes), [("notes.txt", Status::Untracked, (1, 0))]);
    }

    #[test]
    fn another_work_tree_inside_this_one_is_none_of_its_changes() {
        let temp = TempRepo::new("nested");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        temp.git(&["worktree", "add", "--quiet", ".claude/worktrees/task", "-b", "task"]);
        temp.write(".claude/worktrees/task/a.txt", "one\ntwo\n");
        temp.write("notes.txt", "draft\n");

        let repo = temp.repo();
        let now = repo.snapshot().unwrap();
        let changes = repo.changes(&repo.head().unwrap(), &now).unwrap();
        assert_eq!(summary(&changes), [("notes.txt", Status::Untracked, (1, 0))]);

        // The work tree itself shows what changed in it, and keeps its
        // HEAD and index apart from the repository's branches.
        let inside = Repo::discover(&temp.dir.join(".claude/worktrees/task")).unwrap();
        let now = inside.snapshot().unwrap();
        let changes = inside.changes(&inside.head().unwrap(), &now).unwrap();
        assert_eq!(summary(&changes), [("a.txt", Status::Modified, (1, 0))]);
        assert_eq!(inside.git_dir(), temp.dir.join(".git/worktrees/task"));
        assert_eq!(inside.common_dir(), temp.dir.join(".git"));
        assert_eq!(repo.common_dir(), repo.git_dir());
    }

    #[test]
    fn finds_where_a_branch_left_main() {
        let temp = TempRepo::new("branch");
        temp.write("a.txt", "one\n");
        temp.commit_all("first");
        let fork = temp.repo().head().unwrap();
        temp.git(&["checkout", "--quiet", "-b", "feature"]);
        temp.write("a.txt", "two\n");
        temp.commit_all("second");
        assert_eq!(temp.repo().branch_base(), Some(("main".to_string(), fork)));
        temp.git(&["checkout", "--quiet", "main"]);
        assert_eq!(temp.repo().branch_base(), None);
    }

    #[test]
    fn a_repository_without_commits_compares_with_the_empty_tree() {
        let temp = TempRepo::new("empty");
        temp.write("a.txt", "one\n");
        let repo = temp.repo();
        let empty = repo.head().unwrap();
        assert_eq!(temp.git(&["ls-tree", &empty]), "");
        let now = repo.snapshot().unwrap();
        assert_eq!(summary(&repo.changes(&empty, &now).unwrap()), [("a.txt", Status::Untracked, (1, 0))]);
    }
}
