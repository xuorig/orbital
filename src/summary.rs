//! The agent's summary of its work, which a reviewer is given to know what
//! the changes are for.
//!
//! Orbital asks for it by pasting a request into the agent's prompt. The
//! agent answers by running `orbital summary`, which leaves the summary in
//! a file of the repository's git directory. The pane that asked reads it
//! from there.

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};

use crate::git::Repo;

/// The summary's file, as [`Repo::git_path`] takes it.
const FILE: &str = "orbital/summary.md";

/// Where the summary of the work in `repo` is left.
pub fn path(repo: &Repo) -> Result<PathBuf> {
    repo.git_path(FILE)
}

/// The message that asks the agent for a summary. `program` is the orbital
/// to answer with, which is the one that asks: it may not be on the
/// agent's `PATH`, and one that is may be another version.
pub fn request(program: &Path) -> String {
    format!(
        "\
Another agent is about to review the changes in this repository, and Orbital will tell it what they are for. \
Write a short summary for that reviewer: what you were asked to do, the requirements and decisions I gave you, \
and what the changes are meant to achieve. Say what the goal is. Don't describe or defend how the code reaches it.

Then give the summary to Orbital by running this command, with the summary in place of the line between the two EOF lines:

{} summary <<'EOF'
(the summary)
EOF",
        quoted(&program.display().to_string())
    )
}

/// `text` as one word of a shell command.
fn quoted(text: &str) -> String {
    let plain = |character: char| character.is_ascii_alphanumeric() || "/._-".contains(character);
    if !text.is_empty() && text.chars().all(plain) {
        return text.to_string();
    }
    format!("'{}'", text.replace('\'', r"'\''"))
}

/// Leaves the summary on standard input for the Orbital pane of the
/// repository that holds `dir`. This is what `orbital summary` does.
pub fn give(dir: &Path) -> Result<()> {
    let mut summary = String::new();
    std::io::stdin().read_to_string(&mut summary).context("Could not read the summary")?;
    ensure!(!summary.trim().is_empty(), "Give the summary on standard input.");
    let repo = Repo::discover(dir).context("The summary is for a git repository, and this directory is in none")?;
    leave(&path(&repo)?, summary.trim())?;
    println!("Orbital has the summary.");
    Ok(())
}

/// Writes the summary to `path` whole, so that the pane never reads part.
fn leave(path: &Path, summary: &str) -> Result<()> {
    let write = || {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        let partial = path.with_extension("md.partial");
        fs::write(&partial, summary)?;
        fs::rename(&partial, path)
    };
    write().with_context(|| format!("Could not write the summary to {}", path.display()))
}

/// Forgets a summary left at `path`, so that the next one found there is
/// the answer to the next request.
pub fn forget(path: &Path) {
    let _ = fs::remove_file(path);
}

/// The summary left at `path`, if one was, which is then forgotten.
pub fn take(path: &Path) -> Option<String> {
    let summary = fs::read_to_string(path).ok()?;
    forget(path);
    Some(summary)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_summary_is_taken_once() {
        let dir = std::env::temp_dir().join(format!("orbital-summary-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("orbital").join("summary.md");

        assert_eq!(take(&path), None);
        leave(&path, "Add a detector.").unwrap();
        assert_eq!(take(&path).as_deref(), Some("Add a detector."));
        assert_eq!(take(&path), None);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_request_names_the_program_to_answer_with() {
        let request = request(Path::new("/opt/my tools/orbital"));
        assert!(request.contains("\n'/opt/my tools/orbital' summary <<'EOF'\n"));
        assert_eq!(quoted("/usr/local/bin/orbital"), "/usr/local/bin/orbital");
        assert_eq!(quoted("it's"), r"'it'\''s'");
    }
}
