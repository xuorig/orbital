//! The review as it is kept on disk between runs: the comments not sent
//! yet, the comments a reviewing agent suggested, and the snapshot of the
//! work tree that was last reviewed.

use std::collections::BTreeMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::providers::ModelChoice;
use crate::review::{Anchor, Comment, Review, Side};

/// What is kept. Every field may be missing from the file.
#[derive(Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Saved {
    /// The tree of the work tree as it was when it was last reviewed.
    pub reviewed_tree: Option<String>,
    pub comments: Vec<SavedComment>,
    /// The comments a reviewing agent suggested, and that were neither
    /// accepted nor dismissed.
    pub suggestions: Vec<SavedComment>,
    /// The program of the agent that was last picked to review, such as
    /// `agy`.
    pub reviewer: Option<String>,
    /// The model and the effort that each agent reviews with, by the
    /// agent's program, where one was picked.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub models: BTreeMap<String, ModelChoice>,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedComment {
    pub path: String,
    pub line: u32,
    /// `new` for a line of the file as it is, `old` for a removed line.
    pub side: SavedSide,
    pub quoted: String,
    pub text: String,
    /// Whether some of the comment is what a reviewing agent suggested.
    /// A suggestion is, whether the file says so or not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_review: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SavedSide {
    Old,
    New,
}

impl Saved {
    /// What is kept of the comments, the suggestions and the snapshot
    /// that was last reviewed. Which agent reviews, and with what, is for
    /// the caller to add.
    pub fn new(review: &Review, suggestions: &Review, reviewed_tree: Option<&str>) -> Self {
        Self {
            reviewed_tree: reviewed_tree.map(str::to_string),
            comments: saved_comments(review),
            suggestions: saved_comments(suggestions),
            ..Self::default()
        }
    }

    /// The comments as a review.
    pub fn review(&self) -> Review {
        review_of(&self.comments, false)
    }

    /// The suggested comments, held as a review holds its comments.
    pub fn suggestions(&self) -> Review {
        review_of(&self.suggestions, true)
    }

    pub fn to_json(&self) -> String {
        // Nothing in a Saved can fail to serialize.
        serde_json::to_string_pretty(self).unwrap_or_default()
    }
}

/// The comments of `review` as they are kept.
fn saved_comments(review: &Review) -> Vec<SavedComment> {
    let comments = review.iter().map(|(path, comment)| SavedComment {
        path: path.to_string(),
        line: comment.anchor.line,
        side: match comment.anchor.side {
            Side::Old => SavedSide::Old,
            Side::New => SavedSide::New,
        },
        quoted: comment.quoted.clone(),
        text: comment.text.clone(),
        from_review: comment.from_review,
    });
    comments.collect()
}

/// Kept comments as a review. With `suggested`, they are all from a
/// reviewing agent.
fn review_of(comments: &[SavedComment], suggested: bool) -> Review {
    let mut review = Review::default();
    for saved in comments {
        let side = match saved.side {
            SavedSide::Old => Side::Old,
            SavedSide::New => Side::New,
        };
        let anchor = Anchor { line: saved.line, side };
        let from_review = suggested || saved.from_review;
        let comment = Comment { anchor, quoted: saved.quoted.clone(), text: saved.text.clone(), from_review };
        review.set(&saved.path, comment);
    }
    review
}

/// The file a review is kept in, and what it holds as far as this run
/// knows: what was last read from it or written to it.
pub struct Store {
    path: PathBuf,
    written: String,
    /// The last write failed, so the file may not hold the review.
    pub failed: bool,
}

impl Store {
    /// Opens the file at `path`, and reads what it holds. A file that isn't
    /// there yet holds nothing.
    pub fn open(path: PathBuf) -> Result<(Self, Saved)> {
        let (saved, written) = match fs::read_to_string(&path) {
            Ok(json) => {
                let saved = serde_json::from_str(&json)
                    .with_context(|| format!("{} is not a saved review", path.display()))?;
                (saved, json)
            }
            Err(err) if err.kind() == ErrorKind::NotFound => (Saved::default(), Saved::default().to_json()),
            Err(err) => return Err(err).with_context(|| format!("Could not read {}", path.display())),
        };
        Ok((Self { path, written, failed: false }, saved))
    }

    /// Writes `saved` to the file, unless the file already holds it.
    pub fn write(&mut self, saved: &Saved) -> Result<()> {
        let json = saved.to_json();
        if json == self.written {
            return Ok(());
        }
        // Whether or not it works, it isn't tried again until the review
        // changes, so that a failure is reported once.
        self.written = json;
        let result = write_whole(&self.path, &self.written);
        self.failed = result.is_err();
        result.with_context(|| format!("Could not save the review to {}", self.path.display()))
    }
}

/// Writes `text` to `path` in a way that leaves either the old file or the
/// new one, never part of either.
fn write_whole(path: &Path, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("json.partial");
    fs::write(&partial, text)?;
    fs::rename(&partial, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_review_comes_back_as_it_was_saved() {
        let mut review = Review::default();
        let anchor = Anchor { line: 4, side: Side::Old };
        review.set("a.rs", Comment { anchor, quoted: "use old;".into(), text: "Why?".into(), from_review: false });
        let anchor = Anchor { line: 9, side: Side::New };
        review.set("b.rs", Comment { anchor, quoted: "x".into(), text: "Name this.".into(), from_review: true });

        let mut suggestions = Review::default();
        let anchor = Anchor { line: 9, side: Side::New };
        let text = "This can overflow.".into();
        suggestions.set("b.rs", Comment { anchor, quoted: "x".into(), text, from_review: true });

        let mut saved = Saved::new(&review, &suggestions, Some("abc"));
        saved.reviewer = Some("agy".to_string());
        let large = ModelChoice { model: Some("large".to_string()), effort: None };
        let hard = ModelChoice { model: None, effort: Some("high".to_string()) };
        saved.models = BTreeMap::from([("agy".to_string(), large), ("codex".to_string(), hard)]);
        let json = saved.to_json();
        // What wasn't picked isn't written.
        assert!(!json.contains("null"), "{json}");
        let read: Saved = serde_json::from_str(&json).unwrap();
        assert_eq!(read, saved);
        assert_eq!(read.reviewed_tree.as_deref(), Some("abc"));
        assert_eq!(read.reviewer.as_deref(), Some("agy"));
        assert_eq!(read.models["agy"].model.as_deref(), Some("large"));
        assert_eq!(read.models["codex"].effort.as_deref(), Some("high"));
        let back = read.review();
        assert_eq!(back.iter().collect::<Vec<_>>(), review.iter().collect::<Vec<_>>());
        let back = read.suggestions();
        assert_eq!(back.iter().collect::<Vec<_>>(), suggestions.iter().collect::<Vec<_>>());
    }

    #[test]
    fn a_suggestion_is_from_a_review_whether_or_not_the_file_says_so() {
        // As an Orbital that didn't keep where a comment was from wrote it.
        let kept = |text: &str| format!(r#"{{"path":"a.rs","line":1,"side":"new","quoted":"","text":"{text}"}}"#);
        let json = format!(r#"{{"comments":[{}],"suggestions":[{}]}}"#, kept("Mine."), kept("Suggested."));
        let saved: Saved = serde_json::from_str(&json).unwrap();
        let from_review = |review: Review| review.iter().map(|(_, comment)| comment.from_review).collect::<Vec<_>>();
        assert_eq!(from_review(saved.review()), [false]);
        assert_eq!(from_review(saved.suggestions()), [true]);

        // A comment of the user's is kept as it was before.
        let again = Saved::new(&saved.review(), &Review::default(), None).to_json();
        assert!(!again.contains("from_review") && !again.contains("models"));
        let accepted = Saved::new(&saved.suggestions(), &Review::default(), None);
        assert!(accepted.to_json().contains(r#""from_review": true"#));
        assert_eq!(from_review(accepted.review()), [true]);
    }

    #[test]
    fn missing_fields_are_empty() {
        let saved: Saved = serde_json::from_str("{}").unwrap();
        assert_eq!(saved, Saved::default());
    }

    #[test]
    fn writes_only_what_changed() {
        let dir = std::env::temp_dir().join(format!("orbital-saved-test-{}", std::process::id()));
        let path = dir.join("orbital").join("review.json");
        let _ = fs::remove_dir_all(&dir);

        let (mut store, saved) = Store::open(path.clone()).unwrap();
        assert_eq!(saved, Saved::default());
        // An empty review isn't written where there was no file.
        store.write(&Saved::default()).unwrap();
        assert!(!path.exists());

        let tree = Saved { reviewed_tree: Some("abc".into()), ..Saved::default() };
        store.write(&tree).unwrap();
        let (_, read) = Store::open(path.clone()).unwrap();
        assert_eq!(read, tree);

        fs::write(&path, "not json").unwrap();
        assert!(Store::open(path).is_err());
        fs::remove_dir_all(&dir).unwrap();
    }
}
