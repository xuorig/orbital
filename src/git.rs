//! What changed in a git work tree, read by running `git`.
//!
//! Nothing here knows about the terminal. This module turns git's output
//! into plain data, and the `ui` module decides how to show it.

mod diff;
mod status;

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

pub use diff::{DiffLine, FileDiff, Hunk, LineKind, Unshown};
#[cfg(test)]
pub use diff::parse as parse_diff;
pub use status::{FileChange, Status};

/// An untracked file larger than this isn't read, since it is read again
/// every time the work tree changes.
const LARGEST_UNTRACKED_FILE: u64 = 1024 * 1024;

/// A git work tree.
pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// Finds the work tree that contains `dir`.
    pub fn discover(dir: &Path) -> Result<Self> {
        let root = git(dir, &["rev-parse", "--show-toplevel"])?;
        Ok(Self {
            root: PathBuf::from(root.trim_end_matches('\n')),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The files that differ from the last commit, sorted by path, each
    /// with its diff. Staged, unstaged and untracked files are all included.
    pub fn changes(&self) -> Result<Vec<(FileChange, FileDiff)>> {
        let output = git(
            &self.root,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
        )?;
        let changes = status::parse(&output);
        let base = self.base()?;
        let mut tracked = self.tracked_diffs(&base)?;

        let with_diffs = changes.into_iter().map(|change| {
            let diff = match (change.status, tracked.remove(&change.path)) {
                (Status::Untracked, _) => self.untracked_diff(&change.path),
                (_, Some(diff)) => diff,
                // A file that the diff of the whole tree left out, or
                // couldn't be matched to, is asked for by name.
                (_, None) => self.diff_of(&change, &base).unwrap_or_default(),
            };
            (change, diff)
        });
        Ok(with_diffs.collect())
    }

    /// The diff of every tracked file that changed, by path. Two runs of git
    /// give the paths and the diffs in the same order. If they don't pair
    /// up, which a change between the two runs can cause, the result is
    /// empty and each file's diff is read on its own instead.
    fn tracked_diffs(&self, base: &str) -> Result<HashMap<String, FileDiff>> {
        let names = git(&self.root, &["diff", "-M", "--name-only", "-z", base])?;
        let patch = self.diff(base, &[])?;

        let names: Vec<&str> = names.split('\0').filter(|name| !name.is_empty()).collect();
        let files = diff::split_files(&patch);
        if names.len() != files.len() {
            return Ok(HashMap::new());
        }
        let diffs = names.into_iter().zip(files);
        Ok(diffs.map(|(name, file)| (name.to_string(), diff::parse(file))).collect())
    }

    /// The diff of one tracked file.
    fn diff_of(&self, change: &FileChange, base: &str) -> Result<FileDiff> {
        let paths: Vec<&str> = change.old_path.iter().chain([&change.path]).map(String::as_str).collect();
        Ok(diff::parse(&self.diff(base, &paths)?))
    }

    /// What `git diff` prints for the work tree compared with `base`: for
    /// `paths`, or for every changed file when there are none.
    fn diff(&self, base: &str, paths: &[&str]) -> Result<String> {
        let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-M", base];
        if !paths.is_empty() {
            args.push("--");
            args.extend(paths);
        }
        git(&self.root, &args)
    }

    /// The diff of an untracked file, which is its whole content, added.
    /// Git leaves untracked files out of its diffs, so the file is read.
    fn untracked_diff(&self, path: &str) -> FileDiff {
        let path = self.root.join(path);
        match fs::metadata(&path) {
            Ok(file) if file.len() > LARGEST_UNTRACKED_FILE => {
                return FileDiff::unshown(Unshown::TooLarge);
            }
            Ok(_) => {}
            Err(_) => return FileDiff::default(),
        }
        // A path that can't be read as a file, such as a directory that
        // holds another repository, has no lines to show.
        let Ok(bytes) = fs::read(&path) else {
            return FileDiff::default();
        };
        // Git's own test for a binary file: a NUL byte near the start.
        if bytes.iter().take(8000).any(|&byte| byte == 0) {
            return FileDiff::unshown(Unshown::Binary);
        }
        FileDiff::added(&String::from_utf8_lossy(&bytes))
    }

    /// The tree to compare the work tree with: HEAD, or the empty tree in a
    /// repository that has no commit yet.
    fn base(&self) -> Result<String> {
        let head = git(&self.root, &["rev-parse", "--verify", "--quiet", "HEAD"]);
        let id = match head {
            Ok(id) => id,
            Err(_) => git(&self.root, &["hash-object", "-t", "tree", "/dev/null"])?,
        };
        Ok(id.trim().to_string())
    }
}

/// Runs git in `dir` and returns what it printed.
fn git(dir: &Path, args: &[&str]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // Ask git not to take the index lock for a read, since the agent may
        // be running git in the same work tree. `git status` honors this.
        // `git diff` can still rewrite the index, when a file's time changed
        // and its content didn't.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .context("Could not run git")?;
    if !output.status.success() {
        let message = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args[0], message.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
