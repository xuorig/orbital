//! What changed in a git work tree, read by running `git`.
//!
//! Nothing here knows about the terminal. This module turns git's output
//! into plain data, and the `ui` module decides how to show it.

mod diff;
mod status;

use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail};

pub use diff::{DiffLine, FileDiff, Hunk, LineKind, Row};
#[cfg(test)]
pub use diff::parse as parse_diff;
pub use status::{FileChange, Status};

/// A git work tree.
pub struct Repo {
    root: PathBuf,
}

impl Repo {
    /// Finds the work tree that contains `dir`.
    pub fn discover(dir: &Path) -> Result<Self> {
        let root = git(dir, &["rev-parse", "--show-toplevel"], &[0])?;
        Ok(Self {
            root: PathBuf::from(root.trim_end_matches('\n')),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The files that differ from the last commit, sorted by path. Staged,
    /// unstaged and untracked files are all included.
    pub fn changes(&self) -> Result<Vec<FileChange>> {
        let output = git(
            &self.root,
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            &[0],
        )?;
        Ok(status::parse(&output))
    }

    /// The difference between the last commit and the work tree for one file.
    pub fn diff(&self, change: &FileChange) -> Result<FileDiff> {
        let text = if change.status == Status::Untracked {
            // Git leaves untracked files out of a normal diff, so compare the
            // file with nothing. This form exits with 1 when the two differ.
            git(
                &self.root,
                &["diff", "--no-color", "--no-ext-diff", "--no-index", "--", "/dev/null", &change.path],
                &[0, 1],
            )?
        } else {
            let base = self.base()?;
            let mut args = vec!["diff", "--no-color", "--no-ext-diff", "-M", &base, "--"];
            args.extend(change.old_path.as_deref());
            args.push(&change.path);
            git(&self.root, &args, &[0])?
        };
        Ok(diff::parse(&text))
    }

    /// The tree to compare the work tree with: HEAD, or the empty tree in a
    /// repository that has no commit yet.
    fn base(&self) -> Result<String> {
        let head = git(&self.root, &["rev-parse", "--verify", "--quiet", "HEAD"], &[0]);
        let id = match head {
            Ok(id) => id,
            Err(_) => git(&self.root, &["hash-object", "-t", "tree", "/dev/null"], &[0])?,
        };
        Ok(id.trim().to_string())
    }
}

/// Runs git in `dir` and returns what it printed. `success` lists the exit
/// codes that count as success.
fn git(dir: &Path, args: &[&str], success: &[i32]) -> Result<String> {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        // Don't take the index lock for a read: the agent may be running
        // git in the same work tree.
        .env("GIT_OPTIONAL_LOCKS", "0")
        .output()
        .context("Could not run git")?;
    if !output.status.code().is_some_and(|code| success.contains(&code)) {
        let message = String::from_utf8_lossy(&output.stderr);
        bail!("git {} failed: {}", args[0], message.trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}
